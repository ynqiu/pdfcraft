//! Persistent message editor at the bottom of the reading assistant.
use egui::{Align, Button, Color32, Frame, Label, Layout, Margin, RichText, Stroke, Ui, vec2};

use super::{Conversation, DocId, Service, Source, question_field};

pub(super) struct Composer<'a> {
    pub doc: DocId,
    pub service: Service,
    pub epoch: u64,
    pub source: &'a Source,
    pub forced_image: bool,
    pub has_layer: bool,
    pub configured: bool,
    pub host: Option<&'a str>,
    pub note: Option<&'a str>,
}

impl Composer<'_> {
    pub(super) fn show(&self, ui: &mut Ui, chat: &mut Conversation, focus: &mut bool) -> bool {
        ui.vertical(|ui| Frame::new().inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| self.body(ui, chat, focus)).inner).inner
    }

    fn body(&self, ui: &mut Ui, chat: &mut Conversation, focus: &mut bool) -> bool {
        ui.set_width(ui.available_width());
        let muted = ui.visuals().text_color().lerp_to_gamma(ui.visuals().panel_fill, 0.22);
        let scope = self.source.label();
        ui.add(Label::new(RichText::new(&scope).size(12.0).color(muted)).truncate()).on_hover_text(scope);
        if let Some(note) = self.note {
            ui.add(Label::new(RichText::new(note).size(12.0)).wrap());
        }
        ui.add_space(2.0);
        let edge = ui.visuals().text_color().lerp_to_gamma(ui.visuals().panel_fill, 0.70);
        let mut card =
            Frame::new().fill(ui.visuals().panel_fill).stroke((1.0, edge)).corner_radius(13).inner_margin(Margin::symmetric(7, 6)).begin(ui);
        let editor = &mut card.content_ui;
        editor.set_width(editor.available_width());
        let edit = question_field(editor, &mut chat.draft, self.doc, self.service, self.epoch, focus);
        let submit = editor
            .horizontal(|ui| {
                self.attachment(ui, chat);
                let ready = self.configured
                    && (self.has_layer || self.forced_image || chat.include_image)
                    && chat.pending.is_none()
                    && !chat.draft.trim().is_empty();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = send_button(ui, ready);
                    !ui.is_sizing_pass() && ready && (clicked || edit.submit)
                })
                .inner
            })
            .inner;
        if edit.focused {
            card.frame.stroke.color = ui.visuals().hyperlink_color;
        }
        card.end(ui);
        if self.service == Service::Compatible
            && let Some(host) = self.host
        {
            let caption = crate::i18n::fmt(tl!("Send to {host}"), &[("host", host)]);
            ui.add(Label::new(RichText::new(&caption).size(11.5).color(muted)).truncate()).on_hover_text(caption);
        }
        submit
    }

    fn attachment(&self, ui: &mut Ui, chat: &mut Conversation) {
        let attached = self.forced_image || chat.include_image;
        let mark = if attached { "✓" } else { "+" };
        let label = tl!("Attach image");
        let button = Button::selectable(attached, RichText::new(format!("{mark}  {label}")).size(13.0))
            .min_size(vec2(0.0, 26.0))
            .stroke(Stroke::NONE)
            .corner_radius(8);
        let response = ui.add_enabled(!self.forced_image, button).accessible_name(label).on_hover_text(tl!("Include page image"));
        if response.clicked() && !ui.is_sizing_pass() {
            chat.include_image = !attached;
        }
    }
}

/// Keep the send control square even when the platform gives text buttons a larger intrinsic width.
fn send_button(ui: &mut Ui, ready: bool) -> bool {
    let fill = if ready { ui.visuals().hyperlink_color } else { ui.visuals().widgets.inactive.bg_fill };
    let button = Button::new(()).min_size(vec2(30.0, 30.0)).fill(fill).stroke(Stroke::NONE).corner_radius(15);
    let response = ui.add_enabled(ready, button).accessible_name(tl!("Send"));
    let center = response.rect.center();
    let color = if ready { if fill.intensity() > 0.62 { Color32::BLACK } else { Color32::WHITE } } else { ui.visuals().weak_text_color() };
    let stroke = Stroke::new(1.8, color);
    let tip = center - vec2(0.0, 5.5);
    ui.painter().line_segment([center + vec2(0.0, 5.5), tip], stroke);
    ui.painter().line_segment([tip + vec2(-4.6, 4.6), tip], stroke);
    ui.painter().line_segment([tip, tip + vec2(4.6, 4.6)], stroke);
    let tooltip = if cfg!(target_os = "macos") { tl!("Send (⌘Return)") } else { tl!("Send (Ctrl+Enter)") };
    response.on_hover_text(tooltip).clicked()
}
