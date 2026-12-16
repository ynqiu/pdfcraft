//! Native presentation of model answers. The archive, model context and Copy answer retain the source.
mod equation;
mod math_source;
mod plain;
mod table;

use super::transcript::{HistoryViewport, selectable_label};

use std::sync::Arc;

use craft_flow::{FBlock, FTable, Fmt, Inline, Kind, ListInfo, Para};
use egui::cache::{ComputerMut, FrameCache};
use egui::text::{LayoutJob, TextFormat};
use egui::{FontId, Frame, Label, RichText, Stroke, Ui};

#[derive(Default)]
struct Parse;

enum Answer {
    Plain(plain::PlainAnswer),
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
    tables: std::collections::HashMap<usize, table::Measurements>,
}

impl ComputerMut<&str, Arc<Answer>> for Parse {
    fn compute(&mut self, source: &str) -> Arc<Answer> {
        let math = math_source::prepare(source);
        let markdown = math.as_ref().map_or(source, |m| m.markdown.as_str());
        let prepared = cjk_boundaries(markdown);
        let mut flow = craft_markdown::parse(prepared.as_ref().map_or(markdown, |(s, _)| s.as_str()));
        if let Some((_, marker)) = prepared {
            strip_boundaries(&mut flow.blocks, marker);
        }
        if let Some(math) = math {
            math.restore(&mut flow.blocks);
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
        Arc::new(if plain {
            Answer::Plain(Default::default())
        } else {
            Answer::Markdown { blocks: group_blocks(flow.blocks), fingerprint: egui::util::hash(source) }
        })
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

pub(super) fn show(ui: &mut Ui, source: &str, measured: &mut Measurements, visible: Option<HistoryViewport<'_>>) {
    let scale = super::text_zoom::scale(ui);
    let answer = ui.memory_mut(|memory| Arc::clone(memory.caches.cache::<FrameCache<Arc<Answer>, Parse>>().get(source)));
    match answer.as_ref() {
        Answer::Plain(plain) => {
            let response = plain.show(ui, source, scale);
            if let Some(v) = visible {
                v.item(1, 1).record(response.rect, ui.clip_rect());
            }
        }
        Answer::Markdown { blocks, fingerprint } => {
            if measured.fingerprint != Some(*fingerprint) {
                measured.sizes.clear();
                measured.tables.clear();
                measured.fingerprint = Some(*fingerprint);
            }
            for (index, block) in blocks.iter().enumerate() {
                let visible = visible.map(|v| v.item(1, index + 1));
                if let Some(size) = measured.sizes.get(index)
                    && let Some(visible) = visible
                {
                    let top = ui.next_widget_position().y;
                    if !visible.keeps_row(top, size.y) {
                        ui.allocate_space(*size);
                        continue;
                    }
                }
                let rect = ui.push_id(index, |ui| show_block(ui, block, measured, index, visible, scale)).response.rect;
                if let Some(v) = visible
                    && !matches!(block, Block::Table(_))
                {
                    v.record(rect, ui.clip_rect());
                }
                let size = rect.size();
                if let Some(old) = measured.sizes.get_mut(index) {
                    *old = size;
                } else {
                    measured.sizes.push(size);
                }
            }
        }
    }
}

fn show_block(ui: &mut Ui, block: &Block, measured: &mut Measurements, index: usize, visible: Option<HistoryViewport<'_>>, scale: f32) {
    match block {
        Block::Table(table) => table::show(ui, table, measured.tables.entry(index).or_default(), visible, scale),
        Block::Code(code) => {
            Frame::new().inner_margin(7).corner_radius(4).fill(ui.visuals().code_bg_color).show(ui, |ui| {
                selectable_label(ui, Label::new(RichText::new(code).monospace()).wrap());
            });
        }
        Block::Paragraph(p, marker) => {
            if p.kind == Kind::Rule {
                ui.separator();
            } else if let Some((indent, marker)) = marker {
                ui.horizontal_top(|ui| {
                    ui.add_space((*indent as f32 * 12.).min(ui.available_width() * 0.25));
                    selectable_label(ui, Label::new(marker));
                    ui.vertical(|ui| inlines(ui, p, false, scale));
                });
            } else if p.kind == Kind::Quote {
                let r = Frame::new().inner_margin(7).show(ui, |ui| inlines(ui, p, false, scale)).response.rect;
                ui.painter().vline(r.left(), r.y_range(), Stroke::new(2.0, ui.visuals().weak_text_color()));
            } else {
                inlines(ui, p, false, scale);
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

fn inlines(ui: &mut Ui, paragraph: &Para, header: bool, scale: f32) {
    #[cfg(test)]
    super::selection_tests::PARAGRAPH_LAYOUTS.with(|count| count.set(count.get() + 1));
    let heading = match paragraph.kind {
        Kind::Heading(n) => Some(n),
        Kind::Title => Some(1),
        _ => None,
    };
    let size = scale
        * match heading {
            Some(1) => 21.0,
            Some(2) => 19.0,
            Some(_) => 17.0,
            None => 15.0,
        };
    let mixed_widgets = paragraph.inlines.iter().any(|i| match i {
        Inline::Text(_, fmt) => fmt.link.is_some(),
        Inline::Equation { .. } => true,
        _ => false,
    });
    let draw = |ui: &mut Ui| {
        let mut job = LayoutJob::default();
        for (index, i) in paragraph.inlines.iter().enumerate() {
            let default_fmt = Fmt::default();
            let (text, fmt) = match i {
                Inline::Text(text, fmt) => (text, fmt),
                Inline::Image(img) => (&img.alt, &default_fmt),
                Inline::Equation { linear, display } => {
                    if !job.is_empty() {
                        selectable_label(ui, Label::new(std::mem::take(&mut job)).wrap());
                    }
                    if *display && index > 0 {
                        ui.end_row();
                    }
                    equation::show(ui, linear, *display, size);
                    if *display && index + 1 < paragraph.inlines.len() {
                        ui.end_row();
                    }
                    continue;
                }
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
                line_height: Some(size + 7.0 * scale),
                color: ink,
                italics: fmt.italic,
                underline: if url.is_some() { Stroke::new(1.0, ink) } else { Stroke::NONE },
                strikethrough: if fmt.strike { Stroke::new(1.0, ink) } else { Stroke::NONE },
                background: if fmt.code { ui.visuals().code_bg_color } else { egui::Color32::TRANSPARENT },
                ..Default::default()
            };
            if let Some(url) = url {
                if !job.is_empty() {
                    selectable_label(ui, Label::new(std::mem::take(&mut job)).wrap());
                }
                ui.hyperlink_to(LayoutJob::single_section(text.clone(), style), url);
            } else {
                job.append(text, 0., style);
            }
        }
        if !job.is_empty() {
            selectable_label(ui, Label::new(job).wrap());
        }
    };
    if mixed_widgets {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            draw(ui);
        });
    } else {
        draw(ui);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_text_zoom_resizes_headings_links_equations_tables_and_code_together() {
        use crate::reading_chat::text_zoom;
        use craft::ui::testing::Fixture;
        use std::{cell::RefCell, rc::Rc};

        let source = "## Result\n\nSee [evidence](https://example.org).\n\n$$x^2$$\n\n| Case |\n| --- |\n| Alpha |\n\n```text\ntrace\n```";
        let target = Rc::new(RefCell::new(text_zoom::Target::default()));
        let panel = target.clone();
        let mut measured = Measurements::default();
        let mut fixture = Fixture::new(move |ui| {
            panel.borrow_mut().body(ui);
            text_zoom::scope(ui, |ui| show(ui, source, &mut measured, None));
        });
        fixture.settle();
        let sizes = |fixture: &mut Fixture| {
            let shapes = fixture.frame_shapes();
            ["Result", "evidence", "x", "2", "Alpha", "trace"].map(|label| {
                shapes
                    .iter()
                    .find_map(|s| match s {
                        egui::Shape::Text(text) if text.galley.text() == label => Some(text.galley.job.sections[0].format.font_id.size),
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("missing rendered text: {label}"))
            })
        };
        let before = sizes(&mut fixture);
        fixture.frame(vec![egui::Event::PointerMoved(fixture.shown().center())]);
        assert!(target.borrow().take_command(fixture.ctx(), true));
        fixture.settle();
        let after = sizes(&mut fixture);
        assert!(after.into_iter().zip(before).all(|(new, old)| new > old));
    }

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
