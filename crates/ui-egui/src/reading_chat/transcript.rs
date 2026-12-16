//! The reading pane keeps each question distinct from its answer and original page reference.
use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Props as _, Show as _};
use egui::{Align, Frame, Label, Layout, Margin, RichText, Ui};

use super::{Conversation, Source, Turn};

/// Offscreen rows must occupy exactly the space their widgets used at this width.
#[derive(Clone, Copy)]
pub(super) struct MeasuredRow {
    size: egui::Vec2,
    focus: Option<egui::Id>,
}

#[derive(PartialEq)]
pub(super) struct TranscriptLayout {
    width: f32,
    pixels_per_point: f32,
    fonts: egui::epaint::text::FontCacheRevision,
    style: std::sync::Arc<egui::Style>,
    tokens: std::sync::Arc<craft::ui::style::UiTokens>,
    language: crate::i18n::Lang,
    generation: u64,
}

impl Conversation {
    pub(super) fn transcript(&mut self, ui: &mut Ui, generation: u64) -> Option<Source> {
        if self.turns.is_empty() && self.restored.is_empty() {
            return None;
        }
        let height = ui.available_rect_before_wrap().intersect(ui.clip_rect()).height().max(0.0);
        // The non-shrinking scroll area reserves the viewport regardless of the messages.
        // Dock measurement only needs that extent, never the text or controls inside it.
        if ui.is_sizing_pass() {
            ui.allocate_space(egui::vec2(ui.available_width(), height));
            return None;
        }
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
                    let layout = TranscriptLayout {
                        width: ui.available_width(),
                        pixels_per_point: ui.pixels_per_point(),
                        fonts: ui.fonts_mut(|fonts| fonts.cache_revision_and_mark_used()),
                        style: ui.style().clone(),
                        tokens: craft::ui::runtime::env::Env::of(ui).tokens.clone(),
                        language: crate::i18n::current(),
                        generation,
                    };
                    if self.transcript_layout.as_ref() != Some(&layout) {
                        self.transcript_layout = Some(layout);
                        for turn in self.restored.iter().chain(&self.turns) {
                            turn.measured_row.set(None);
                        }
                    }
                    let viewport = ui.clip_rect();
                    let visible = viewport.expand2(egui::vec2(0.0, ui.spacing().interact_size.y));
                    let focused = ui.memory(|m| m.focused());
                    // Selection and keyboard traversal may span widgets outside the current view.
                    let (keyboard_access, press_origin) = ui.input(|i| {
                        (
                            i.key_pressed(egui::Key::Tab) || i.events.contains(&egui::Event::Copy),
                            i.pointer.press_origin().filter(|_| i.pointer.primary_down()),
                        )
                    });
                    let selecting_text = press_origin.is_some_and(|p| viewport.contains(p) && ui.ctx().layer_id_at(p) == Some(ui.layer_id()));
                    // egui clears a label selection if either endpoint disappears from the widget tree.
                    let keep_selection = selecting_text || ui.ctx().plugin::<egui::text_selection::LabelSelectionState>().lock().has_selection();
                    for (i, turn) in self.chronological().into_iter().enumerate() {
                        if i > 0 {
                            ui.add_space(12.0);
                        }
                        if let Some(row) = turn.measured_row.get() {
                            let top = ui.next_widget_position().y;
                            let offscreen = top > visible.bottom() || top + row.size.y < visible.top();
                            let has_focus = focused.is_some() && focused == row.focus;
                            if offscreen && !has_focus && !keyboard_access && !keep_selection {
                                ui.allocate_space(row.size);
                                continue;
                            }
                        }
                        let row = ui.push_id(i, |ui| exchange(ui, turn, generation));
                        if let Some(source) = row.inner {
                            jump = Some(source);
                        }
                        // A pending reply changes height when its result arrives. Completed turns
                        // retain immutable content, and restored records get fresh measurements.
                        if turn.result.is_some() {
                            let rect = row.response.rect;
                            let focus = ui
                                .memory(|m| m.focused())
                                .filter(|id| ui.ctx().read_response(*id).is_some_and(|r| r.layer_id == ui.layer_id() && rect.intersects(r.rect)));
                            turn.measured_row.set(Some(MeasuredRow { size: rect.size(), focus }));
                        }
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
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    use craft::ui::testing::Fixture;

    use super::*;

    #[test]
    fn scrolling_restores_offscreen_controls_after_a_resize_and_a_completed_reply() {
        let turns: Vec<_> = (0..18)
            .map(|page| Turn {
                measured_row: Default::default(),
                saved_id: None,
                created_ms: page as i64,
                context_allowed: true,
                question: format!("Question {}", page + 1),
                previews: vec![],
                source: Source {
                    page,
                    label: (page + 1).to_string(),
                    generation: 1,
                    document: false,
                    selection: None,
                    archived_selection: false,
                    passage_start: None,
                    page_text: true,
                    image: false,
                },
                result: (page != 17).then(|| Ok("A sentence with several words that can wrap. ".repeat(2 + page % 3))),
            })
            .collect();
        let first_link = turns[0].source.label();
        let last_link = turns[17].source.label();
        let chat = Rc::new(RefCell::new(Conversation { turns, ..Default::default() }));
        let history = chat.clone();
        let mut fixture = Fixture::new(move |ui| {
            history.borrow_mut().transcript(ui, 1);
        });
        fixture.room(egui::vec2(380.0, 260.0)).idle(5);
        assert!(fixture.by_label(&last_link).is_some());
        assert!(fixture.by_label(&first_link).is_none(), "offscreen links should not require a widget every frame");
        let wide = chat.borrow().turns[0].measured_row.get().unwrap().size.y;

        fixture.room(egui::vec2(165.0, 260.0)).idle(5);
        assert!(chat.borrow().turns[0].measured_row.get().unwrap().size.y > wide, "a width change must remeasure unseen replies");
        chat.borrow_mut().turns.last_mut().unwrap().result = Some(Ok("The final answer.".repeat(150)));
        fixture.idle(4);
        assert!(fixture.by_label(&last_link).is_some(), "following the bottom must survive the pending answer growing");

        // A wheel gesture at the top of the scroll view can reveal the original source link.
        let events = vec![
            egui::Event::PointerMoved(egui::pos2(80.0, 130.0)),
            egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, 20000.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
                source: egui::MouseWheelSource::Wheel,
            },
        ];
        fixture.frame_through(events).idle(30);
        assert!(fixture.by_label(&first_link).is_some(), "scrolling back instantiates the source link");
        assert!(fixture.by_label(&last_link).is_none());
    }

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
            measured_row: Default::default(),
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
        let mut chat = Conversation { turns: vec![turn], ..Default::default() };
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
