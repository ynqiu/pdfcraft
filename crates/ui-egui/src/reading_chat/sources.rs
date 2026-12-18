//! Sources managed in model settings, scoped to the open PDF.
use std::path::{Path, PathBuf};

use craft::host::{PickRequest, Picked};
use craft::ui::runtime::access::{Politeness, announce};

use super::{DocId, PdfCraftApp, Reply, Service, local_search, picker_rows, search_plan, web_search};

pub(super) enum Action {
    Files,
    Folder,
    Web,
    Remove(usize),
}

pub(super) fn name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

pub(super) fn menu(ui: &mut egui::Ui, paths: &[PathBuf], disabled: &mut bool) -> Option<Action> {
    let mut action = None;
    let label = tl!("Sources");
    let summary = if *disabled { tl!("Manual search") } else { tl!("Automatic search") };
    picker_rows::settings_dropdown(ui, label, format!("{label} · {summary}"), |ui| {
        let mut automatic = !*disabled;
        if picker_rows::checkbox(ui, &mut automatic, tl!("Automatic search")).changed() {
            *disabled = !automatic;
        }
        ui.separator();
        if picker_rows::action(ui, tl!("Add files…")).clicked() {
            action = Some(Action::Files);
        }
        if picker_rows::action(ui, tl!("Choose a search folder…")).clicked() {
            action = Some(Action::Folder);
        }
        if picker_rows::action(ui, tl!("Search the web")).clicked() {
            action = Some(Action::Web);
        }
        if !paths.is_empty() {
            ui.separator();
            for (index, path) in paths.iter().enumerate() {
                let label = crate::i18n::fmt(tl!("Remove source {name}"), &[("name", &name(path))]);
                if picker_rows::action(ui, &label).on_hover_text(path.display().to_string()).clicked() {
                    action = Some(Action::Remove(index));
                }
            }
        }
        if action.is_some() {
            ui.close();
        }
    });
    action
}

pub(super) fn apply(app: &mut PdfCraftApp, ctx: &egui::Context, id: DocId, action: Action) {
    let reading = &mut app.reading_chat;
    let request = match action {
        Action::Files => {
            PickRequest::open_many("reading.sources").title(tl!("Add files…")).filter(tl!("PDF and text files"), local_search::EXTENSIONS)
        }
        Action::Folder => PickRequest::folder("reading.sources.folder").title(tl!("Choose a search folder…")),
        Action::Web => {
            if reading.settings_open && !reading.save_model_settings(ctx) {
                return;
            }
            reading.settings_open = false;
            let draft = &mut reading.conversations.entry((id, reading.service)).or_default().draft;
            if super::slash::web_query(draft).is_none() {
                draft.insert_str(0, "/web ");
            }
            reading.focus_requested = true;
            return;
        }
        Action::Remove(index) => {
            if let Some(paths) = reading.local_sources.get_mut(&id)
                && index < paths.len()
            {
                paths.remove(index);
                announce(ctx, tl!("Source removed."), Politeness::Polite);
            }
            return;
        }
    };
    app.pick_file(request, None, move |app, ctx, picked| {
        let Picked::Paths(picked) = picked else { return };
        if app.session.get(id).is_none() {
            return;
        }
        let paths = app.reading_chat.local_sources.entry(id).or_default();
        let mut combined = paths.clone();
        for path in picked {
            if !combined.contains(&path) {
                combined.push(path);
            }
        }
        if combined.len() > local_search::MAX_ROOTS {
            let limit = local_search::MAX_ROOTS.to_string();
            app.notify_fmt("Choose up to {limit} local sources.", &[("limit", &limit)]);
        } else {
            *paths = combined;
            let count = paths.len().to_string();
            announce(ctx, crate::i18n::fmt(tl!("{count} local sources selected."), &[("count", &count)]), Politeness::Polite);
        }
    });
}

pub(super) fn fallback_plan(question: &str) -> search_plan::Plan {
    let lower = question.to_lowercase();
    let mentions = |words: &[&str]| words.iter().any(|word| lower.contains(word));
    let local = search_plan::has_path(question)
        || mentions(&["本地", "本机", "文件夹", "目录里", "local file", "my files", "my folder", "my notes", "on my computer"]);
    let offline = mentions(&["不要联网", "不用联网", "无需联网", "不联网", "离线", "offline", "without searching", "don't search", "do not search"]);
    // An unusable model decision does not turn a whole private question into a
    // public query. Recover only reader-specified terms following a search command.
    let question = question.trim();
    let web = if local || offline {
        None
    } else {
        ["联网搜索", "搜索网页", "上网查一下", "search the web for ", "search online for "].iter().find_map(|prefix| {
            let start = question.get(..prefix.len())?;
            if !start.eq_ignore_ascii_case(prefix) {
                return None;
            }
            let terms = question[prefix.len()..].lines().next()?.trim_start_matches([' ', ':', '：']);
            search_plan::public_query(terms).map(str::to_owned)
        })
    };
    search_plan::Plan { local, web }
}

/// Only approved filesystem roots reach this function.
pub(super) fn append(question: &mut String, paths: &[PathBuf], local_query: &str, web: Option<&str>, service: Service) -> Reply<Option<String>> {
    let mut notice = None;
    if !paths.is_empty() {
        question.push_str("\n\nQuoted local file excerpts:\n");
        match local_search::search(paths, local_query) {
            Ok(evidence) => question.push_str(&evidence),
            Err(error) if web.is_some() => {
                question.push_str("[Local evidence unavailable]");
                notice = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    if service != Service::Codex
        && let Some(query) = web
    {
        match web_search::search(query) {
            Ok(results) => {
                question.push_str("\n\nQuoted web search results (title, URL, excerpt):\n");
                question.push_str(&results);
            }
            Err(error) if !paths.is_empty() && notice.is_none() => {
                question.push_str("\n\n[Web search unavailable. Answer only from the available evidence.]");
                notice = Some(error);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(notice)
}

#[cfg(test)]
mod tests {
    use super::fallback_plan;

    #[test]
    fn fallback_keeps_implicit_and_mixed_private_questions_off_the_public_search_service() {
        for question in ["给小组总结这个未发布项目的最新进展", "不要联网，我想知道最新的实验结果", "Search the web for my files"]
        {
            assert!(fallback_plan(question).web.is_none());
        }
        assert_eq!(fallback_plan("联网搜索：RFC 9110\n结合我的笔记解释").web.as_deref(), Some("RFC 9110"));
        assert!(fallback_plan("请读 ~/Private Folder/notes.txt").local);
    }
}
