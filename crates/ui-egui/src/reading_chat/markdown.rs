//! Native presentation of model answers. The archive, model context and Copy answer retain the source.
use std::sync::Arc;

use craft_flow::{FBlock, FTable, Fmt, Inline, Kind, ListInfo, Para};
use egui::cache::{ComputerMut, FrameCache};
use egui::text::{LayoutJob, TextFormat};
use egui::{FontId, Frame, Label, RichText, Stroke, Ui};

#[derive(Default)]
struct Parse;

enum Answer {
    Plain,
    Markdown { blocks: Vec<Block>, fingerprint: u64 },
}

enum Block {
    Paragraph(Box<Para>, Option<(usize, String)>),
    Table(FTable),
    Code(String),
}

#[derive(Default)]
pub(super) struct Measurements {
    fingerprint: Option<u64>,
    sizes: Vec<egui::Vec2>,
}

impl ComputerMut<&str, Arc<Answer>> for Parse {
    fn compute(&mut self, source: &str) -> Arc<Answer> {
        let prepared = cjk_boundaries(source);
        let mut flow = craft_markdown::parse(prepared.as_ref().map_or(source, |(s, _)| s.as_str()));
        if let Some((_, marker)) = prepared {
            strip_boundaries(&mut flow.blocks, marker);
        }
        // A plain reply retains the original line breaks, selectable as a single block.
        let plain = flow.blocks.iter().all(|b| {
            matches!(b, FBlock::Para(p) if p.kind == Kind::Normal && p.list.is_none()
            && p.inlines.iter().all(|i| matches!(i, Inline::Text(_, fmt) if *fmt == Fmt::default())))
        }) && flow
            .blocks
            .iter()
            .filter_map(|b| if let FBlock::Para(p) = b { Some(p) } else { None })
            .flat_map(|p| &p.inlines)
            .filter_map(|i| if let Inline::Text(s, _) = i { Some(s) } else { None })
            .flat_map(|s| s.split_whitespace())
            .eq(source.split_whitespace());
        Arc::new(if plain { Answer::Plain } else { Answer::Markdown { blocks: group_blocks(flow.blocks), fingerprint: egui::util::hash(source) } })
    }
}

// The importer follows CommonMark punctuation and whitespace rules. Models often write
// "**方法： ** 正文" or "**方法：**正文", which can consume the *next* valid strong pair.
// Supply letter boundaries only for the parse. Keep all original characters, including
// code/escaped text, and remove the boundaries from the resulting runs and link targets.
fn cjk_boundaries(source: &str) -> Option<(String, char)> {
    if !source.contains("**") {
        return None;
    }
    let marker = ['\u{20000}', '\u{20001}', '\u{20002}'].into_iter().find(|c| !source.contains(*c))?;
    let mut previous = None;
    let mut copied = 0;
    let mut result = String::new();
    for (at, _) in source.match_indices("**") {
        if source.as_bytes().get(at.wrapping_sub(1)) == Some(&b'*')
            || source.as_bytes().get(at + 2) == Some(&b'*')
            || source[..at].bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
        {
            previous = None;
            continue;
        }
        let Some(start) = previous.replace(at) else { continue };
        let inner = &source[start + 2..at];
        if inner.is_empty() || inner.starts_with(char::is_whitespace) || inner.contains(['\n', '\r', '*', '`', '\\']) {
            continue;
        }
        previous = None;
        let label = inner.trim_end();
        if !label.chars().any(|c| matches!(c, '\u{3400}'..='\u{9fff}')) {
            continue;
        }
        let next = source[at + 2..].chars().next();
        let punct = |c: char| "：。！？（）「」《》【】，、；:".contains(c);
        let edge = inner.len() != label.len()
            || (label.ends_with(punct) && next.is_some_and(char::is_alphanumeric))
            || (label.starts_with(punct) && source[..start].chars().next_back().is_some_and(char::is_alphanumeric));
        if !edge {
            continue;
        }
        result.push_str(&source[copied..start + 2]);
        result.push(marker);
        result.push_str(inner);
        result.push(marker);
        copied = at;
    }
    if result.is_empty() {
        return None;
    }
    result.push_str(&source[copied..]);
    Some((result, marker))
}

fn strip_boundaries(blocks: &mut [FBlock], marker: char) {
    for block in blocks {
        match block {
            FBlock::Table(t) => {
                for cell in t.rows.iter_mut().flatten() {
                    strip_boundaries(&mut cell.blocks, marker);
                }
            }
            FBlock::Para(p) => {
                for inline in &mut p.inlines {
                    match inline {
                        Inline::Text(text, fmt) => {
                            if fmt.bold && !fmt.code && text.ends_with(marker) {
                                text.pop();
                                text.truncate(text.trim_end().len());
                            }
                            text.retain(|c| c != marker);
                            if let Some(target) = &mut fmt.link
                                && target.contains(marker)
                            {
                                *target = target.replace(marker, "").into();
                            }
                        }
                        Inline::Image(image) => image.alt.retain(|c| c != marker),
                        _ => {}
                    }
                }
            }
        }
    }
}

// Assign list numbers and join code lines once so every display block can be drawn independently.
fn group_blocks(blocks: Vec<FBlock>) -> Vec<Block> {
    let mut numbers = Vec::new();
    let mut blocks = blocks.into_iter().peekable();
    let mut grouped = Vec::new();
    while let Some(block) = blocks.next() {
        grouped.push(match block {
            FBlock::Table(table) => {
                numbers.clear();
                Block::Table(table)
            }
            FBlock::Para(p) => {
                let marker = list_marker(&mut numbers, p.list);
                if p.kind == Kind::Code {
                    let mut code = p.text();
                    while let Some(FBlock::Para(line)) = blocks.next_if(|b| matches!(b, FBlock::Para(p) if p.kind == Kind::Code && p.list.is_none()))
                    {
                        code.push('\n');
                        code.push_str(&line.text());
                    }
                    Block::Code(code)
                } else {
                    Block::Paragraph(Box::new(p), marker)
                }
            }
        });
    }
    grouped
}

pub(super) fn show(ui: &mut Ui, source: &str, measured: &mut Measurements, visible: Option<egui::Rect>) {
    let answer = ui.memory_mut(|memory| Arc::clone(memory.caches.cache::<FrameCache<Arc<Answer>, Parse>>().get(source)));
    match answer.as_ref() {
        Answer::Plain => {
            ui.add(Label::new(answer_layout(source, ui.visuals().text_color())).wrap().selectable(true));
        }
        Answer::Markdown { blocks, fingerprint } => {
            if measured.fingerprint != Some(*fingerprint) {
                measured.sizes.clear();
                measured.fingerprint = Some(*fingerprint);
            }
            for (index, block) in blocks.iter().enumerate() {
                if let Some(size) = measured.sizes.get(index)
                    && let Some(visible) = visible
                {
                    let top = ui.next_widget_position().y;
                    if top > visible.bottom() || top + size.y < visible.top() {
                        ui.allocate_space(*size);
                        continue;
                    }
                }
                let size = ui.push_id(index, |ui| show_block(ui, block)).response.rect.size();
                if let Some(old) = measured.sizes.get_mut(index) {
                    *old = size;
                } else {
                    measured.sizes.push(size);
                }
            }
        }
    }
}

fn show_block(ui: &mut Ui, block: &Block) {
    match block {
        Block::Table(table) => table_ui(ui, table),
        Block::Code(code) => {
            Frame::new().inner_margin(7).corner_radius(4).fill(ui.visuals().code_bg_color).show(ui, |ui| {
                ui.add(Label::new(RichText::new(code).monospace()).wrap().selectable(true));
            });
        }
        Block::Paragraph(p, marker) => {
            if p.kind == Kind::Rule {
                ui.separator();
            } else if let Some((indent, marker)) = marker {
                ui.horizontal_top(|ui| {
                    ui.add_space((*indent as f32 * 12.).min(ui.available_width() * 0.25));
                    ui.label(marker);
                    ui.vertical(|ui| inlines(ui, p, false));
                });
            } else if p.kind == Kind::Quote {
                let r = Frame::new().inner_margin(7).show(ui, |ui| inlines(ui, p, false)).response.rect;
                ui.painter().vline(r.left(), r.y_range(), Stroke::new(2.0, ui.visuals().weak_text_color()));
            } else {
                inlines(ui, p, false);
            }
        }
    }
}

fn list_marker(numbers: &mut Vec<Option<u32>>, list: Option<ListInfo>) -> Option<(usize, String)> {
    let Some(list) = list else {
        numbers.clear();
        return None;
    };
    let depth = usize::from(list.level);
    numbers.resize(depth + 1, None);
    let previous = &mut numbers[depth];
    let marker = if list.ordered {
        let number = previous.map_or(list.start, |n| n.saturating_add(1));
        *previous = Some(number);
        format!("{number}.")
    } else {
        *previous = None;
        "•".into()
    };
    Some((depth, marker))
}

fn table_ui(ui: &mut Ui, table: &FTable) {
    let cols = table.rows.first().map_or(1, |r| r.len().max(1));
    let col_width = (ui.available_width() / cols as f32 - ui.spacing().item_spacing.x).max(64.0);
    egui::ScrollArea::horizontal().id_salt("answer-table-scroll").auto_shrink([false, true]).show(ui, |ui| {
        egui::Grid::new(ui.scope_id().with("answer-table")).striped(true).min_col_width(col_width).max_col_width(col_width).show(ui, |ui| {
            for row in &table.rows {
                for cell in row {
                    ui.vertical(|ui| {
                        ui.set_width(col_width);
                        for block in &cell.blocks {
                            if let FBlock::Para(p) = block {
                                inlines(ui, p, cell.header);
                            }
                        }
                    });
                }
                ui.end_row();
            }
        });
    });
}

fn inlines(ui: &mut Ui, paragraph: &Para, header: bool) {
    let heading = match paragraph.kind {
        Kind::Heading(n) => Some(n),
        Kind::Title => Some(1),
        _ => None,
    };
    let size = match heading {
        Some(1) => 21.0,
        Some(2) => 19.0,
        Some(_) => 17.0,
        None => 15.0,
    };
    let with_links = paragraph.inlines.iter().any(|i| matches!(i, Inline::Text(_, f) if f.link.is_some()));
    let draw = |ui: &mut Ui| {
        let mut job = LayoutJob::default();
        for i in &paragraph.inlines {
            let default_fmt = Fmt::default();
            let (text, fmt) = match i {
                Inline::Text(text, fmt) => (text, fmt),
                Inline::Image(img) => (&img.alt, &default_fmt),
                _ => continue,
            };
            let url = fmt.link.as_deref().and_then(|s| pdfcraft_engine::links::document_url(s).ok());
            let ink = if url.is_some() { ui.visuals().hyperlink_color } else { ui.visuals().text_color() };
            let font = if fmt.code {
                FontId::monospace(size)
            } else if fmt.bold || heading.is_some() || header {
                FontId::new(size, egui::FontFamily::Name(craft::ui::fonts::SEMIBOLD.into()))
            } else {
                FontId::proportional(size)
            };
            let style = TextFormat {
                font_id: font,
                line_height: Some(size + 7.0),
                color: ink,
                italics: fmt.italic,
                underline: if url.is_some() { Stroke::new(1.0, ink) } else { Stroke::NONE },
                strikethrough: if fmt.strike { Stroke::new(1.0, ink) } else { Stroke::NONE },
                background: if fmt.code { ui.visuals().code_bg_color } else { egui::Color32::TRANSPARENT },
                ..Default::default()
            };
            if let Some(url) = url {
                if !job.is_empty() {
                    ui.add(Label::new(std::mem::take(&mut job)).wrap().selectable(true));
                }
                ui.hyperlink_to(LayoutJob::single_section(text.clone(), style), url);
            } else {
                job.append(text, 0., style);
            }
        }
        if !job.is_empty() {
            ui.add(Label::new(job).wrap().selectable(true));
        }
    };
    if with_links {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            draw(ui);
        });
    } else {
        draw(ui);
    }
}
/// Keep the original text in one selectable label. Blank lines separate paragraphs without
/// taking a second full line of leading; single newlines still preserve lists and line breaks.
fn answer_layout(answer: &str, ink: egui::Color32) -> LayoutJob {
    let body = TextFormat { font_id: egui::FontId::proportional(15.0), color: ink, line_height: Some(23.0), ..Default::default() };
    let paragraph_gap = TextFormat { line_height: Some(7.0), ..body.clone() };
    let mut job = LayoutJob::default();
    for line in answer.split_inclusive('\n') {
        let format = if line.trim_end_matches(['\r', '\n']).is_empty() { &paragraph_gap } else { &body };
        job.append(line, 0.0, format.clone());
    }
    job
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cjk_labels_with_punctuation_and_stray_spaces_do_not_capture_adjacent_emphasis_or_code() {
        let markdown = "**对照室： ** 共记录 17 株兰花。两组采用**相同的计数方法**，可以直接比较。\n\n**观察：**记录。\n\n`**代码： **`\n\n```text\n**示例： **\n```\n\n\\*\\*原样：\\*\\*";
        let answer = Parse.compute(markdown);
        let Answer::Markdown { blocks, .. } = answer.as_ref() else { panic!("expected formatted answer") };
        let mut strong = vec![];
        let mut paragraphs = vec![];
        for block in blocks {
            if let Block::Code(code) = block {
                paragraphs.push(code.clone());
            } else if let Block::Paragraph(p, _) = block {
                paragraphs.push(p.text());
                strong.extend(p.inlines.iter().filter_map(|i| match i {
                    Inline::Text(t, f) if f.bold => Some(t.as_str()),
                    _ => None,
                }));
            }
        }
        assert_eq!(strong, ["对照室：", "相同的计数方法", "观察："]);
        assert_eq!(
            paragraphs,
            ["对照室： 共记录 17 株兰花。两组采用相同的计数方法，可以直接比较。", "观察：记录。", "**代码： **", "**示例： **", "**原样：**"]
        );
    }
}
