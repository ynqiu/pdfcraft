//! The reading pane keeps each question distinct from its answer and original page reference.
use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Props as _, Show as _};
use egui::{Align, Frame, Label, Layout, Margin, RichText, Ui};

use super::{Conversation, Source, Turn};

impl Conversation {
    pub(super) fn transcript(&self, ui: &mut Ui, generation: u64) -> Option<Source> {
        if self.turns.is_empty() && self.restored.is_empty() {
            return None;
        }
        let height = ui.available_rect_before_wrap().intersect(ui.clip_rect()).height().max(0.0);
        let mut jump = None;
        egui::ScrollArea::vertical()
            .id_salt("reading-chat-history")
            .max_height(height)
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .stick_to_bottom(true)
            .show(ui, |ui| {
                Frame::new().inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    for (i, turn) in self.chronological().into_iter().enumerate() {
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

fn exchange(ui: &mut Ui, turn: &Turn, generation: u64) -> Option<Source> {
    // The question is shorter and set in from the reply column. The answer uses the full measure.
    let max_width = ui.available_width() * 0.89;
    let rtl = ui.style().right_to_left;
    let trailing = if rtl { Align::Min } else { Align::Max };
    let leading = if rtl { Align::Max } else { Align::Min };
    ui.with_layout(Layout::top_down(trailing), |ui| {
        Frame::new().fill(ui.visuals().widgets.inactive.bg_fill).corner_radius(10).inner_margin(Margin::symmetric(9, 6)).show(ui, |ui| {
            ui.set_max_width((max_width - 18.0).max(1.0));
            if !turn.previews.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for texture in &turn.previews {
                        ui.add(egui::Image::new(texture).max_size(egui::vec2(88.0, 48.0)).alt_text(tl!("Pasted screenshot")));
                    }
                });
            }
            let question =
                RichText::new(&turn.question).font(egui::FontId::proportional(14.0)).line_height(Some(20.0)).color(ui.visuals().text_color());
            ui.add(Label::new(question).wrap().halign(leading).selectable(true));
        });
    });
    ui.add_space(3.0);
    let search = super::slash::search_query(&turn.question).is_some();
    match &turn.result {
        None => {
            let status = if search {
                tl!("Searching Crossref…")
            } else if turn.source.document {
                tl!("Reading the document…")
            } else {
                tl!("Reading the page…")
            };
            ui.label(RichText::new(status).color(ui.visuals().weak_text_color()));
        }
        Some(Ok(answer)) => {
            super::markdown::show(ui, answer);
        }
        Some(Err(error)) => {
            ui.add(Label::new(RichText::new(error).color(ui.visuals().error_fg_color)).wrap().selectable(true));
        }
    }
    let mut jump = None;
    ui.horizontal_wrapped(|ui| {
        let reference = turn.source.label();
        if search {
            ui.weak("Crossref");
        } else if turn.source.generation == generation && turn.source.document {
            ui.weak(reference);
        } else if turn.source.generation == generation {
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use craft::ui::testing::Fixture;

    use super::*;

    #[test]
    fn copying_a_reply_keeps_its_paragraphs_and_its_earlier_source_is_inactive() {
        let answer = "第一段。\n\nSecond paragraph.\nAnother line.";
        let source = Source {
            page: 3,
            label: "iv".into(),
            generation: 1,
            document: false,
            selection: None,
            archived_selection: false,
            passage_start: None,
            page_text: true,
            image: false,
        };
        let page_link = source.label();
        let turn = Turn {
            saved_id: None,
            created_ms: 0,
            context_allowed: true,
            question: "Why?".into(),
            previews: vec![],
            source,
            result: Some(Ok(answer.into())),
        };
        let generation = Rc::new(Cell::new(1));
        let revision = Rc::clone(&generation);
        let jumped = Rc::new(Cell::new(None));
        let target = Rc::clone(&jumped);
        let chat = Conversation { turns: vec![turn], ..Default::default() };
        let mut fixture = Fixture::new(move |ui| {
            if let Some(source) = chat.transcript(ui, revision.get()) {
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
