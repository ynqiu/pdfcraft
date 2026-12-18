//! Read bounded excerpts from files and folders explicitly selected for a question.
use std::collections::HashSet;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cap_primitives::fs as cap;
use pdfcraft_engine::Session;
use pdfcraft_render::PageRenderer;

use super::Reply;

pub(super) const MAX_ROOTS: usize = 8;
pub(super) const EXTENSIONS: &[&str] = &[
    "pdf", "txt", "md", "markdown", "rst", "tex", "bib", "csv", "tsv", "json", "jsonl", "yaml", "yml", "toml", "xml", "html", "log", "py", "rs",
    "js", "ts", "go", "java", "c", "h", "cpp", "hpp", "swift", "r", "jl",
];
const MAX_ENTRIES: usize = 2048;
const MAX_FILES: usize = 80;
const MAX_PDF_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TEXT_BYTES: u64 = 512 * 1024;
const MAX_TOTAL_BYTES: u64 = 96 * 1024 * 1024;
const MAX_PAGES: usize = 240;
const PASSAGE_BYTES: usize = 1600;

struct Candidate {
    /// The selected file itself, or the selected directory used for relative lookups.
    handle: Arc<File>,
    relative: PathBuf,
    label: String,
    direct: bool,
    name_score: usize,
}

#[derive(Default)]
struct Discovery {
    files: Vec<Candidate>,
    seen: HashSet<PathBuf>,
    entries: usize,
    partial: bool,
}

fn supported(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|ext| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

fn score(text: &str, terms: &[String]) -> usize {
    let text = text.to_lowercase();
    terms.iter().filter(|term| text.contains(term.as_str())).count()
}

fn terms(query: &str) -> Vec<String> {
    let mut words = Vec::new();
    for part in query.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()) {
        // A Chinese question usually has no whitespace between a keyword and the surrounding sentence.
        let word = part.to_lowercase();
        if word.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{3040}'..='\u{30ff}')) {
            let mut chars = word.chars().peekable();
            while let (Some(a), Some(b)) = (chars.next(), chars.peek()) {
                words.push(format!("{a}{b}"));
                if words.len() >= 64 {
                    break;
                }
            }
        }
        if !matches!(
            word.as_str(),
            "a" | "an" | "the" | "of" | "to" | "in" | "and" | "is" | "for" | "please" | "find" | "search" | "pdf" | "md" | "txt"
        ) {
            words.push(word);
        }
        if words.len() >= 64 {
            break;
        }
    }
    words.sort_unstable();
    words.dedup();
    words
}

impl Discovery {
    fn add(&mut self, handle: &Arc<File>, relative: PathBuf, base: &Path, display: &Path, direct: bool, terms: &[String]) {
        if supported(&relative) && self.seen.insert(base.join(&relative)) {
            let label: String = display.to_string_lossy().chars().filter(|c| !c.is_control()).take(384).collect();
            self.files.push(Candidate { handle: handle.clone(), relative, name_score: score(&label, terms), label, direct });
        }
    }

    fn walk(&mut self, directory: &Arc<File>, base: &Path, display: &Path, terms: &[String]) -> std::io::Result<()> {
        let mut pending = vec![PathBuf::new()];
        while let Some(relative) = pending.pop() {
            let children = match cap::read_dir(directory, &relative.join(".")) {
                Ok(children) => children,
                Err(err) if relative.as_os_str().is_empty() => return Err(err),
                Err(_) => {
                    self.partial = true;
                    continue;
                }
            };
            for entry in children {
                if self.entries >= MAX_ENTRIES {
                    self.partial = true;
                    return Ok(());
                }
                self.entries += 1;
                let Ok(entry) = entry else {
                    self.partial = true;
                    continue;
                };
                let name = entry.file_name();
                if name.to_string_lossy().starts_with('.') {
                    continue;
                }
                let Ok(kind) = entry.file_type() else {
                    self.partial = true;
                    continue;
                };
                let path = relative.join(name);
                if kind.is_dir() {
                    if path.components().count() < 16 {
                        pending.push(path);
                    } else {
                        self.partial = true;
                    }
                } else if kind.is_file() {
                    self.add(directory, path.clone(), base, &display.join(&path), false, terms);
                }
            }
        }
        Ok(())
    }

    fn root(&mut self, path: &Path, terms: &[String]) -> Reply<()> {
        let inaccessible = || tl!("The source could not be opened for reading.").to_owned();
        let meta = path.symlink_metadata().map_err(|_| inaccessible())?;
        if !meta.is_dir() && !meta.is_file() {
            return Err(tl!("Select a regular file or folder.").into());
        }
        let parent = path.parent().unwrap_or(path);
        let name = path.file_name().map_or(Path::new("."), Path::new);
        let display = Path::new(path.file_name().unwrap_or_default());
        if meta.is_dir() {
            let directory = cap::open_ambient_dir(parent, cap_primitives::ambient_authority()).map_err(|_| inaccessible())?;
            let root = cap::open_dir_nofollow(&directory, name).map_err(|_| inaccessible())?;
            self.walk(&Arc::new(root), path, display, terms).map_err(|_| inaccessible())
        } else if supported(path) {
            // Hold the exact file. A later rename or link replacement must not grant access to a sibling.
            let mut options = std::fs::OpenOptions::new();
            options.read(true);
            #[cfg(unix)]
            {
                use rustix::fs::OFlags;
                use std::os::unix::fs::OpenOptionsExt;
                options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
            }
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
            }
            let file = options.open(path).map_err(|_| inaccessible())?;
            self.add(&Arc::new(file), name.to_owned(), parent, display, true, terms);
            Ok(())
        } else {
            Err(tl!("Select a PDF or a supported text file.").into())
        }
    }
}

struct Passage {
    score: usize,
    location: String,
    text: String,
}

struct Excerpts<'a> {
    candidate: &'a Candidate,
    terms: &'a [String],
    passages: Vec<Passage>,
    partial: bool,
    readable: bool,
}

impl Excerpts<'_> {
    fn collect(&mut self, mut text: &str, page: Option<usize>) {
        let mut line = 1;
        while !text.is_empty() {
            let limit = text.floor_char_boundary(PASSAGE_BYTES.min(text.len()));
            let end = if limit == text.len() { limit } else { text[..limit].rfind('\n').filter(|n| *n >= limit / 2).map_or(limit, |n| n + 1) };
            let (chunk, rest) = text.split_at(end);
            let passage = chunk.trim();
            if !passage.is_empty() {
                self.readable = true;
                let rank = score(passage, self.terms) + self.candidate.name_score;
                if (rank > 0 || self.candidate.direct) && (self.passages.len() < 4 || self.passages.last().is_some_and(|p| rank > p.score)) {
                    let location = match page {
                        Some(page) => format!("PDF page {page}"),
                        None if chunk.lines().count() > 1 => format!("lines {line}–{}", line + chunk.lines().count() - 1),
                        None => format!("line {line}"),
                    };
                    let pos = self.passages.partition_point(|p| p.score >= rank);
                    self.passages.insert(pos, Passage { score: rank, location, text: passage.to_owned() });
                    self.passages.truncate(4);
                }
            }
            line += chunk.bytes().filter(|b| *b == b'\n').count();
            text = rest;
        }
    }

    fn pdf(&mut self, bytes: Vec<u8>, remaining_pages: &mut usize) -> Reply<()> {
        let mut session = Session::new();
        session.set_javascript(false);
        let id = session
            .open(&self.candidate.label, None, Arc::new(bytes), None)
            .map_err(|_| tl!("The PDF could not be opened. It may require a password.").to_owned())?;
        let doc = session.get(id).ok_or_else(|| tl!("The PDF could not be opened.").to_owned())?;
        if !doc.allows_copying() {
            return Err(crate::copy_refused().to_owned());
        }
        let source = doc.export_source();
        let mut renderer = PageRenderer::new(source.bytes, source.config);
        let count = source.pages.min(120).min(*remaining_pages);
        *remaining_pages -= count;
        self.partial |= count < source.pages;
        for page in 0..count {
            let Ok(layer) = renderer.filtered_text(page, Default::default()) else {
                self.partial = true;
                continue;
            };
            self.partial |= layer.truncated || layer.is_empty();
            self.collect(&layer.plain_text(), Some(page + 1));
        }
        if !self.readable {
            return Err(tl!("No readable PDF page text was available. A scanned PDF may need OCR.").into());
        }
        Ok(())
    }

    fn read(&mut self, remaining_bytes: &mut u64, remaining_pages: &mut usize) -> Reply<()> {
        let candidate = self.candidate;
        let pdf = candidate.relative.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
        let mut options = cap::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use cap::OpenOptionsExt;
            use rustix::fs::OFlags;
            options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits() as i32);
        }
        #[cfg(windows)]
        {
            use cap::OpenOptionsExt;
            options.custom_flags(0x00200000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        let problem = || tl!("The file could not be read.").to_owned();
        let file = if candidate.direct { candidate.handle.try_clone() } else { cap::open(&candidate.handle, &candidate.relative, &options) }
            .map_err(|_| problem())?;
        let metadata = file.metadata().map_err(|_| problem())?;
        if !metadata.is_file() {
            return Err(problem());
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            if metadata.file_attributes() & 0x400 != 0 {
                return Err(problem());
            }
        }
        let limit = (*remaining_bytes).min(if pdf { MAX_PDF_BYTES } else { MAX_TEXT_BYTES });
        if pdf && (metadata.len() > limit || *remaining_pages == 0) {
            return Err(tl!("The PDF exceeds the local search budget. Select a smaller PDF or fewer sources.").into());
        }
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes).map_err(|_| problem())?;
        *remaining_bytes = remaining_bytes.saturating_sub(bytes.len() as u64);
        if bytes.len() as u64 > limit {
            if pdf {
                return Err(tl!("The PDF is too large for local search.").into());
            }
            self.partial = true;
            bytes.truncate(limit as usize);
        }
        if pdf {
            return self.pdf(bytes, remaining_pages);
        }
        let prefix = &bytes[..bytes.len().min(1024)];
        if prefix
            .windows(9)
            .any(|w| w.starts_with(b"%PDF-") && w[5].is_ascii_digit() && w[6] == b'.' && w[7].is_ascii_digit() && matches!(w[8], b'\n' | b'\r'))
        {
            if self.partial {
                return Err(tl!("Select this file with a .pdf extension to read it as a PDF.").into());
            }
            return self.pdf(bytes, remaining_pages);
        }
        let text = match std::str::from_utf8(&bytes) {
            Ok(text) if !text.contains('\0') => text,
            Err(error) if self.partial && error.error_len().is_none() && !bytes[..error.valid_up_to()].contains(&0) => {
                std::str::from_utf8(&bytes[..error.valid_up_to()]).map_err(|_| problem())?
            }
            _ => return Err(tl!("The file has no readable UTF-8 text.").into()),
        };
        self.collect(text.trim_start_matches('\u{feff}'), None);
        if !self.readable {
            return Err(tl!("The file contains no readable text.").into());
        }
        Ok(())
    }
}

/// Return evidence only from selected sources. Directory contents must match the question;
/// a file attached directly can be read even for an open-ended request such as “summarise this”.
pub(super) fn search(roots: &[PathBuf], query: &str) -> Reply<String> {
    if roots.is_empty() || roots.len() > MAX_ROOTS {
        return Err(tl!("Choose between one and eight local files or folders.").into());
    }
    let terms = terms(query.trim());
    let mut discovery = Discovery::default();
    let mut notices = Vec::new();
    // Explicitly attached files take priority over a folder that also contains them.
    let mut ordered: Vec<_> = roots.iter().collect();
    ordered.sort_by_key(|root| root.symlink_metadata().is_ok_and(|metadata| metadata.is_dir()));
    for root in ordered {
        if let Err(e) = discovery.root(root, &terms) {
            notices.push(format!("{}: {e}", root.file_name().unwrap_or_default().to_string_lossy()));
        }
    }
    discovery.files.sort_by(|a, b| b.direct.cmp(&a.direct).then_with(|| b.name_score.cmp(&a.name_score)).then_with(|| a.label.cmp(&b.label)));
    let mut partial = discovery.partial || discovery.files.len() > MAX_FILES;
    let mut remaining_bytes = MAX_TOTAL_BYTES;
    let mut remaining_pages = MAX_PAGES;
    let mut matches = Vec::new();
    for candidate in discovery.files.iter().take(MAX_FILES) {
        if remaining_bytes == 0 {
            partial = true;
            break;
        }
        let mut excerpts = Excerpts { candidate, terms: &terms, passages: Vec::new(), partial: false, readable: false };
        if let Err(e) = excerpts.read(&mut remaining_bytes, &mut remaining_pages) {
            if candidate.direct {
                notices.push(format!("{}: {e}", candidate.label));
            }
            partial = true;
            continue;
        }
        partial |= excerpts.partial;
        if let Some(best) = excerpts.passages.first() {
            matches.push((candidate, best.score, excerpts.passages));
        }
    }
    matches.sort_by(|(a, rank_a, _), (b, rank_b, _)| b.direct.cmp(&a.direct).then_with(|| rank_b.cmp(rank_a)).then_with(|| a.label.cmp(&b.label)));
    let mut blocks = Vec::new();
    for (file, _, passages) in matches.iter().take(MAX_ROOTS) {
        for p in passages {
            blocks.push(format!("[{} · {}]\n{}", file.label, p.location, p.text));
        }
    }
    let found = !blocks.is_empty();
    if !found {
        blocks.push(tl!("No matching readable excerpts were found. Try a filename or keywords, or attach a specific file.").to_owned());
        let names: Vec<_> = discovery.files.iter().filter(|file| !file.direct).take(12).map(|file| file.label.as_str()).collect();
        if !names.is_empty() {
            blocks.push(format!("{}\n{}", tl!("Files in the selected folders include:"), names.join("\n")));
        }
    }
    blocks.extend(notices);
    if partial {
        blocks.push(tl!("Some local sources or pages could not be searched in full.").to_owned());
    }
    let output = blocks.join("\n\n");
    if found { Ok(output) } else { Err(output) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn searches_nested_passages_and_keeps_citations_relative_to_the_selected_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("reports");
        let chapter = folder.join("chapter");
        fs::create_dir_all(&chapter).unwrap();
        let lines = "unrelated reading material\n".repeat(100);
        fs::write(chapter.join("notes.md"), format!("{lines}早期观测发现潮汐效应。")).unwrap();
        fs::write(folder.join("other.md"), "unrelated confidential passage").unwrap();
        let answer = search(std::slice::from_ref(&folder), "文件中关于潮汐的结论是什么？").unwrap();
        assert!(answer.contains("潮汐效应") && answer.contains("notes.md · line"));
        assert!(!answer.contains("unrelated confidential passage") && !answer.contains(&*dir.path().to_string_lossy()));
        let by_name = search(std::slice::from_ref(&folder), "notes.md").unwrap();
        assert!(by_name.contains("notes.md"));
        assert!(search(&[folder], "meteorite").is_err());
    }

    #[test]
    fn attached_files_answer_open_ended_questions_while_folder_links_never_import_neighbors() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("scope");
        fs::create_dir(&folder).unwrap();
        let note = folder.join("memo.MD");
        fs::write(&note, "reading the attached notes").unwrap();
        assert!(search(std::slice::from_ref(&note), "概括一下").unwrap().contains("reading the attached notes"));
        fs::write(folder.join(".hidden.md"), "outsidekeyword hidden").unwrap();
        #[cfg(unix)]
        {
            let sibling = dir.path().join("other");
            fs::create_dir(&sibling).unwrap();
            fs::write(sibling.join("private.md"), "outsidekeyword sibling").unwrap();
            std::os::unix::fs::symlink(&sibling, folder.join("alias")).unwrap();
            std::os::unix::fs::symlink(sibling.join("private.md"), folder.join("neighbor.md")).unwrap();
        }
        let no_match = search(&[folder], "outsidekeyword").unwrap_err();
        assert!(no_match.contains("memo.MD") && !no_match.contains("private.md") && !no_match.contains(".hidden.md"));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_a_selected_file_after_discovery_cannot_substitute_its_neighbor() {
        let dir = tempfile::tempdir().unwrap();
        let note = dir.path().join("chosen.txt");
        let other = dir.path().join("neighbor.txt");
        fs::write(&note, "chosen passage").unwrap();
        fs::write(&other, "another passage").unwrap();
        let mut discovery = Discovery::default();
        discovery.root(&note, &[]).unwrap();
        fs::remove_file(&note).unwrap();
        std::os::unix::fs::symlink(&other, &note).unwrap();
        let mut result = Excerpts { candidate: &discovery.files[0], terms: &[], passages: Vec::new(), partial: false, readable: false };
        result.read(&mut 1024, &mut 1).unwrap();
        assert_eq!(result.passages[0].text, "chosen passage");
    }

    #[test]
    fn external_pdf_pages_are_cited_and_copy_restrictions_are_enforced() {
        let dir = tempfile::tempdir().unwrap();
        let pdf = Session::new().create_from_text("Study", "First study\u{c}Evidence on tides").unwrap();
        let path = dir.path().join("study.pdf");
        fs::write(&path, pdf.as_slice()).unwrap();
        let answer = search(&[dir.path().to_owned()], "tides").unwrap();
        assert!(answer.contains("study.pdf · PDF page 2") && answer.contains("Evidence on tides"));
        let mut doc = pdfcraft_cos::Document::open(pdf).unwrap();
        doc.set_encryption_legacy(&pdfcraft_cos::NewEncryption {
            algorithm: pdfcraft_cos::Algorithm::Aes256,
            user_password: "",
            owner_password: "sample",
            permissions: -1 ^ 0b1_0000,
            encrypt_metadata: true,
            seed: [8; 32],
        })
        .unwrap();
        fs::write(&path, pdfcraft_cos::write_full(&doc, &Default::default()).unwrap()).unwrap();
        let renamed = dir.path().join("renamed.txt");
        fs::copy(&path, &renamed).unwrap();
        for protected in [path, renamed] {
            let refusal = search(&[protected], "tides").unwrap_err();
            assert!(refusal.contains(crate::copy_refused()) && !refusal.contains("Evidence on tides"));
        }
    }

    #[test]
    fn oversize_utf8_text_stops_at_a_character_boundary_and_reports_partial_searches() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sample.txt");
        let text = format!("{}private tail", "川".repeat(MAX_TEXT_BYTES as usize / 3 + 1));
        fs::write(&path, text).unwrap();
        let result = search(&[path], "summarize").unwrap();
        assert!(result.contains("川川") && !result.contains("private tail") && result.contains("could not be searched in full"));
    }
}
