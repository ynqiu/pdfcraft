//! Compose selectable prose, links and measured equations on a common text baseline.
use super::{equation, run_style, selectable_label};
use craft_flow::{Fmt, Inline, Para};
use egui::text::{Galley, LayoutJob, TextFormat};
use egui::{Align, Label, Layout, Rect, Sense, Ui, UiBuilder, Vec2, pos2, vec2};
use std::sync::Arc;

enum Content {
    Text(Arc<Galley>, Option<Arc<str>>),
    Formula(Arc<equation::Layout>),
}

struct Fragment {
    content: Content,
    size: Vec2,
    ascent: f32,
}

#[derive(Default)]
struct Line {
    items: Vec<Fragment>,
    width: f32,
    ascent: f32,
    descent: f32,
}

impl Line {
    fn push(&mut self, item: Fragment) {
        self.width += item.size.x;
        self.ascent = self.ascent.max(item.ascent);
        self.descent = self.descent.max(item.size.y - item.ascent);
        self.items.push(item);
    }

    fn finish(&mut self, ui: &mut Ui) {
        if self.items.is_empty() {
            return;
        }
        let line = std::mem::take(self);
        let (rect, _) = ui.allocate_exact_size(vec2(line.width, line.ascent + line.descent), Sense::hover());
        let baseline = rect.top() + line.ascent;
        let mut x = rect.left();
        for part in line.items {
            let at = Rect::from_min_size(pos2(x, baseline - part.ascent), part.size);
            let mut child = ui.new_child(UiBuilder::new().max_rect(at).layout(Layout::top_down(Align::Min)));
            match part.content {
                Content::Text(galley, Some(url)) => {
                    child.hyperlink_to(galley, url);
                }
                Content::Text(galley, None) => {
                    selectable_label(&mut child, Label::new(galley));
                }
                Content::Formula(layout) => {
                    layout.show(&mut child, false, part.size.x);
                }
            }
            x += part.size.x;
        }
    }

    fn text(&mut self, ui: &mut Ui, text: &str, format: TextFormat, url: Option<String>, width: f32) {
        if text.is_empty() {
            return;
        }
        let mut wrapping = LayoutJob::single_section(text.to_owned(), format.clone());
        wrapping.keep_trailing_whitespace = true;
        wrapping.language = ui.language();
        wrapping.wrap.max_width = width;
        wrapping.sections[0].leading_space = self.width;
        // The indentation is the prefix already laid out on the first visual line. This
        // lets the native line breaker use the rest of that line, including for CJK.
        let wrapped = ui.painter().layout_job(wrapping);
        let url = url.map(Arc::<str>::from);
        for (index, row) in wrapped.rows.iter().enumerate() {
            if index != 0 {
                self.finish(ui);
            }
            if row.glyphs.is_empty() {
                if row.ends_with_newline && self.items.is_empty() {
                    ui.add_space(row.height());
                }
                continue;
            }
            let galley = if wrapped.rows.len() == 1 && self.width == 0. {
                Arc::clone(&wrapped)
            } else {
                let mut part = LayoutJob::single_section(row.text(), format.clone());
                part.keep_trailing_whitespace = true;
                part.language = wrapped.job.language.clone();
                ui.painter().layout_job(part)
            };
            let first = &galley.rows[0];
            let ascent = first.pos.y + first.glyphs[0].pos.y;
            self.push(Fragment { size: galley.size(), ascent, content: Content::Text(galley, url.clone()) });
            if row.ends_with_newline {
                self.finish(ui);
            }
        }
    }
}

pub(super) fn show(ui: &mut Ui, paragraph: &Para, size: f32, leading: f32, strong: bool) {
    ui.scope_builder(UiBuilder::new().layout(Layout::top_down(Align::Min)), |ui| {
        ui.spacing_mut().item_spacing.y = 0.;
        let width = ui.available_width().max(1.);
        let mut line = Line::default();
        for inline in &paragraph.inlines {
            let default = Fmt::default();
            let (text, fmt) = match inline {
                Inline::Text(text, fmt) => (text, fmt),
                Inline::Image(img) => (&img.alt, &default),
                Inline::Equation { linear, display: true } => {
                    line.finish(ui);
                    equation::show(ui, linear, true, size);
                    continue;
                }
                Inline::Equation { linear, display: false } => {
                    if let Some(layout) = equation::measure(ui, linear, false, size, width) {
                        if let Some((size, ascent)) = layout.inline_metrics()
                            && size.x <= width
                        {
                            if line.width + size.x > width {
                                line.finish(ui);
                            }
                            line.push(Fragment { size, ascent, content: Content::Formula(layout) });
                        } else {
                            line.finish(ui);
                            equation::show_measured(ui, &layout, false, width);
                        }
                        continue;
                    }
                    (linear, &default)
                }
                _ => continue,
            };
            let (format, url) = run_style(ui, fmt, size, leading, strong);
            line.text(ui, text, format, url, width);
        }
        line.finish(ui);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading_chat::markdown;

    #[test]
    fn text_and_equations_can_be_selected_together_and_neighboring_link_stays_clickable() {
        let mut measured = markdown::Measurements::default();
        let mut f = craft::ui::testing::Fixture::new(move |ui| {
            markdown::show(ui, "First $x^2$ then [read more](https://example.org/).", &mut measured, None);
        });
        f.room(vec2(700., 300.)).settle();
        let shapes = f.frame_shapes();
        let text_rect = |needle: &str| {
            shapes
                .iter()
                .find_map(|s| match s {
                    egui::Shape::Text(t) if t.galley.text().trim() == needle => Some(t.galley.rect.translate(t.pos.to_vec2())),
                    _ => None,
                })
                .unwrap()
        };
        let start = text_rect("First").left_center() + vec2(0.1, 0.);
        let end = text_rect("then").right_center() - vec2(0.1, 0.);
        f.drag_at(start, end - start);
        f.frame(vec![egui::Event::Copy]);
        let copied = f.copied().last().expect("drag crossed the formula");
        assert!(copied.starts_with("First") && copied.contains('x') && copied.contains('2') && copied.trim_end().ends_with("then"), "{copied:?}");
        f.click_at(text_rect("read more").center());
        assert!(f.opened().iter().any(|(url, _)| url == "https://example.org/"));
    }
}
