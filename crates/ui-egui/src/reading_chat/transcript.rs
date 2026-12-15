//! The reading pane keeps each question distinct from its answer and original page reference.
use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Props as _, Show as _};
use egui::text::{LayoutJob, TextFormat};
use egui::{Align, Button, Frame, Label, Layout, Margin, RichText, Ui};

use super::{Conversation, Source, Turn};

impl Conversation {
    pub(super) fn transcript(&mut self, ui: &mut Ui, generation: u64, has_selection: bool, focus_requested: &mut bool) -> Option<Source> {
        let height = ui.available_rect_before_wrap().intersect(ui.clip_rect()).height().max(0.0);
        let mut jump = None;
        egui::ScrollArea::vertical()
            .id_salt("reading-chat-history")
            .max_height(height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .stick_to_bottom(!self.turns.is_empty())
            .show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.turns.is_empty() && self.draft.trim().is_empty() {
                        // In a tall pane, put the shortcuts near the upper middle. Leave all
                        // of a small viewport to the buttons and let them scroll if necessary.
                        ui.add_space(((height - 98.0) * 0.38).max(0.0));
                        let choices = if has_selection {
                            [
                                (tl!("Summarize selection"), tl!("Summarize the main points.")),
                                (tl!("Explain selected text"), tl!("Explain the selected passage.")),
                            ]
                        } else {
                            [
                                (tl!("Summarize page"), tl!("Summarize the main points.")),
                                (tl!("Explain terms"), tl!("Explain the key terms on this page.")),
                            ]
                        };
                        ui.vertical_centered(|ui| {
                            let width = ui.available_width().min(192.0);
                            for (label, prompt) in choices {
                                if suggestion(ui, label, width) && !ui.is_sizing_pass() {
                                    self.draft = prompt.to_owned();
                                    *focus_requested = true;
                                    ui.ctx().request_repaint();
                                }
                            }
                        });
                    }
                    for (i, turn) in self.turns.iter().enumerate() {
                        if i > 0 {
                            ui.add_space(12.0);
                        }
                        ui.push_id(i, |ui| {
                            if let Some(source) = exchange(ui, turn, generation) {
                                jump = Some(source);
                            }
                        });
                    }
                });
            });
        jump
    }
}

fn suggestion(ui: &mut Ui, label: &str, width: f32) -> bool {
    let button = Button::new(RichText::new(label).font(egui::FontId::proportional(13.0)).color(ui.visuals().text_color()))
        .min_size(egui::vec2(width, 32.0))
        .stroke((1.0, ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(8)
        .wrap();
    ui.add(button).clicked()
}

fn exchange(ui: &mut Ui, turn: &Turn, generation: u64) -> Option<Source> {
    // The question is shorter and set in from the reply column. The answer uses the full measure.
    let max_width = ui.available_width() * 0.89;
    let rtl = ui.style().right_to_left;
    let trailing = if rtl { Align::Min } else { Align::Max };
    let leading = if rtl { Align::Max } else { Align::Min };
    ui.with_layout(Layout::top_down(trailing), |ui| {
        Frame::new().fill(ui.visuals().widgets.inactive.bg_fill).corner_radius(10).inner_margin(Margin::symmetric(9, 6)).show(ui, |ui| {
            ui.set_max_width((max_width - 18.0).max(1.0));
            let question =
                RichText::new(&turn.question).font(egui::FontId::proportional(14.0)).line_height(Some(20.0)).color(ui.visuals().text_color());
            ui.add(Label::new(question).wrap().halign(leading).selectable(true));
        });
    });
    ui.add_space(3.0);
    match &turn.result {
        None => {
            ui.label(RichText::new(tl!("Reading the page…")).color(ui.visuals().weak_text_color()));
        }
        Some(Ok(answer)) => {
            ui.add(Label::new(answer_layout(answer, ui.visuals().text_color())).wrap().selectable(true));
        }
        Some(Err(error)) => {
            ui.add(Label::new(RichText::new(error).color(ui.visuals().error_fg_color)).wrap().selectable(true));
        }
    }
    let mut jump = None;
    ui.horizontal_wrapped(|ui| {
        let reference = turn.source.label();
        if turn.source.generation == generation {
            if ui.link(RichText::new(reference).font(egui::FontId::proportional(12.0))).clicked() {
                jump = Some(turn.source.clone());
            }
        } else {
            ui.label(
                RichText::new(format!("{reference} · {}", tl!("Earlier document revision")))
                    .font(egui::FontId::proportional(12.0))
                    .color(ui.visuals().weak_text_color()),
            );
        }
        if let Some(Ok(answer)) = &turn.result
            && IconButton::new(IconId::new("copy")).label(tl!("Copy answer")).show(ui).clicked()
        {
            ui.ctx().copy_text(answer.clone());
        }
    });
    jump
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
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft::ui::testing::Fixture;

    use super::*;
    use crate::reading_chat::{Service, question_field};
    use pdfcraft_engine::DocId;

    #[test]
    fn selection_shortcut_fills_and_focuses_the_draft_without_sending() {
        let chat = Rc::new(RefCell::new(Conversation::default()));
        let active = Rc::clone(&chat);
        let has_selection = Rc::new(Cell::new(false));
        let selection = Rc::clone(&has_selection);
        let mut wants_focus = false;
        let mut fixture = Fixture::new(move |ui| {
            let mut chat = active.borrow_mut();
            assert!(!question_field(ui, &mut chat.draft, DocId(1), Service::Local, 0, &mut wants_focus).submit);
            chat.transcript(ui, 1, selection.get(), &mut wants_focus);
        });
        fixture.settle();
        assert!(fixture.by_label(tl!("Summarize page")).is_some());
        assert!(fixture.by_label(tl!("Explain terms")).is_some());
        assert!(fixture.by_label(tl!("Explain selected text")).is_none());
        has_selection.set(true);
        fixture.idle(2);
        let explain = fixture.by_label(tl!("Explain selected text")).unwrap();
        fixture.click(&explain).idle(2);
        assert_eq!(chat.borrow().draft, tl!("Explain the selected passage."));
        fixture.type_text("?");
        assert!(chat.borrow().draft.contains('?'), "typing reaches the question field after choosing the shortcut");
        assert!(chat.borrow().turns.is_empty());
    }

    #[test]
    fn copying_a_reply_keeps_its_paragraphs_and_its_earlier_source_is_inactive() {
        let answer = "第一段。\n\nSecond paragraph.\nAnother line.";
        let source = Source { page: 3, label: "iv".into(), generation: 1, selection: None, passage_start: None, page_text: true, image: false };
        let page_link = source.label();
        let turn = Turn { question: "Why?".into(), source, result: Some(Ok(answer.into())) };
        let generation = Rc::new(Cell::new(1));
        let revision = Rc::clone(&generation);
        let jumped = Rc::new(Cell::new(None));
        let target = Rc::clone(&jumped);
        let mut chat = Conversation { turns: vec![turn], ..Default::default() };
        let mut fixture = Fixture::new(move |ui| {
            if let Some(source) = chat.transcript(ui, revision.get(), false, &mut false) {
                target.set(Some(source.page));
            }
        });
        fixture.settle();
        let (pos, reply) = fixture
            .frame_shapes()
            .into_iter()
            .find_map(|shape| match shape {
                egui::Shape::Text(text) if text.galley.text() == answer => Some((text.pos, text.galley)),
                _ => None,
            })
            .unwrap();
        assert!(reply.rows[1].height() < reply.rows[0].height(), "the paragraph gap has its own smaller leading");
        let point = |index| pos + reply.pos_from_cursor(egui::text::CCursor::new(index)).center().to_vec2();
        let (start, end) = (point(6), point(12));
        fixture.drag_at(start, end - start).frame(vec![egui::Event::Copy]);
        assert!(fixture.copied().iter().any(|s| s == "Second"), "a selection inside one paragraph can be copied");
        let copy = fixture.by_label(tl!("Copy answer")).unwrap();
        fixture.press(&copy).release(&copy);
        assert!(fixture.copied().iter().any(|text| text == answer));
        let link = fixture.by_label(&page_link).unwrap();
        fixture.click(&link);
        assert_eq!(jumped.get(), Some(3));
        generation.set(2);
        fixture.idle(2);
        assert!(fixture.by_label(&page_link).is_none());
        let earlier = format!("{page_link} · {}", tl!("Earlier document revision"));
        let earlier_text = fixture.texts().iter().find(|run| run.text == earlier).unwrap();
        let center = earlier_text.rect.center();
        jumped.set(None);
        fixture.click_at(center);
        assert_eq!(jumped.get(), None, "an earlier revision is visible without navigating");
    }
}
