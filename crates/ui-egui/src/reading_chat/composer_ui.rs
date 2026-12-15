//! Persistent message editor at the bottom of the reading assistant.
use craft::ui::runtime::env::Env;
use craft::ui::style::rgba_color;
use egui::{Align, Button, Frame, Label, Layout, Margin, RichText, Stroke, Ui, vec2};

use super::{Conversation, DocId, Service, Source, question_field, slash};

pub(super) struct Composer<'a> {
    pub doc: DocId,
    pub service: Service,
    pub epoch: u64,
    pub source: &'a Source,
    pub forced_image: bool,
    pub has_layer: bool,
    pub configured: bool,
    pub restoring: bool,
    pub host: Option<&'a str>,
    pub note: Option<&'a str>,
}

impl Composer<'_> {
    pub(super) fn show(&self, ui: &mut Ui, chat: &mut Conversation, focus: &mut bool) -> bool {
        ui.vertical(|ui| Frame::new().inner_margin(Margin::symmetric(10, 7)).show(ui, |ui| self.body(ui, chat, focus)).inner).inner
    }

    fn body(&self, ui: &mut Ui, chat: &mut Conversation, focus: &mut bool) -> bool {
        ui.set_width(ui.available_width());
        let env = Env::of(ui);
        let colors = &env.tokens.color;
        let muted = rgba_color(colors.text.muted);
        let scope = self.source.label();
        ui.add(Label::new(RichText::new(&scope).size(12.0).color(muted)).truncate()).on_hover_text(scope);
        if let Some(note) = self.note {
            ui.add(Label::new(RichText::new(note).size(12.0)).wrap());
        }
        // Keep the command list next to the field and out of the empty transcript.
        let mut completion = None;
        for cmd in slash::completions(&chat.draft) {
            let label = format!("{}   {}", cmd.name(), cmd.description(self.source.selection.is_some()));
            if ui.add(Button::new(label).frame_when_inactive(false).wrap()).clicked() {
                completion = Some(cmd);
            }
        }
        let completed = completion.filter(|_| !ui.is_sizing_pass());
        if let Some(cmd) = completed {
            chat.draft = format!("{} ", cmd.name());
            *focus = true;
        }
        if !self.configured && slash::is_command(&chat.draft) {
            ui.add(Label::new(tl!("Choose a model in Model settings to run this command.")).wrap());
        }
        ui.add_space(2.0);
        let edge = rgba_color(colors.line.control_edge);
        let mut card = Frame::new()
            .fill(rgba_color(colors.surface.sunken))
            .stroke((1.0, edge))
            .corner_radius(13)
            .inner_margin(Margin::symmetric(7, 6))
            .begin(ui);
        let editor = &mut card.content_ui;
        editor.set_width(editor.available_width());
        let edit = question_field(editor, &mut chat.draft, self.doc, self.service, self.epoch, focus, completed.is_some());
        let submit = editor
            .horizontal(|ui| {
                self.attachment(ui, chat);
                let ready = slash::completions(&chat.draft).next().is_none()
                    && !self.restoring
                    && self.configured
                    && (self.has_layer || self.forced_image || chat.include_image)
                    && chat.pending.is_none()
                    && !chat.draft.trim().is_empty();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let clicked = send_button(ui, ready, slash::is_command(&chat.draft));
                    !ui.is_sizing_pass() && ready && (clicked || edit.submit)
                })
                .inner
            })
            .inner;
        if edit.focused {
            card.frame.stroke.color = rgba_color(colors.line.focus);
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
fn send_button(ui: &mut Ui, ready: bool, command: bool) -> bool {
    let env = Env::of(ui);
    let colors = &env.tokens.color;
    let fill = rgba_color(if ready { colors.accent.strong } else { colors.state.disabled_fill });
    let button = Button::new(()).min_size(vec2(30.0, 30.0)).fill(fill).stroke(Stroke::NONE).corner_radius(15);
    let response = ui.add_enabled(ready, button).accessible_name(tl!("Send"));
    let center = response.rect.center();
    let color = rgba_color(if ready { colors.text.on_strong } else { colors.text.disabled });
    let stroke = Stroke::new(1.8, color);
    let tip = center - vec2(0.0, 5.5);
    ui.painter().line_segment([center + vec2(0.0, 5.5), tip], stroke);
    ui.painter().line_segment([tip + vec2(-4.6, 4.6), tip], stroke);
    ui.painter().line_segment([tip, tip + vec2(4.6, 4.6)], stroke);
    let tooltip = if command {
        tl!("Run command (Enter)")
    } else if cfg!(target_os = "macos") {
        tl!("Send (⌘Return)")
    } else {
        tl!("Send (Ctrl+Enter)")
    };
    response.on_hover_text(tooltip).clicked()
}
