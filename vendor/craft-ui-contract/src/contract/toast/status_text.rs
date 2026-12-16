//! A brief status at the top of the document. Keep the text legible even over a photograph.

use super::CardOutcome;
use crate::runtime::env::{Env, Label, Word};
use crate::runtime::toast::{Toast, ToastEnd};
use crate::style::{TypeRole, rgba_color};
use egui::{RichText, Stroke, Ui, WidgetInfo, accesskit::Role, text_selection::LabelSelectionState, vec2};

pub(super) fn message(toast: &Toast) -> Option<&Label> {
    if toast.timeout.is_none() || toast.progress.is_some() || !toast.actions.is_empty() || !toast.lines.is_empty() {
        return None;
    }
    match &toast.title {
        None => Some(&toast.message),
        Some(title) if toast.message.as_str().is_empty() => Some(title),
        _ => None,
    }
}

pub(super) fn show(ui: &mut Ui, env: &Env, label: &Label) -> CardOutcome {
    let text = env.view().resolve(label);
    let dismiss = env.view().resolve(&Word::keyed("notice.dismiss", "Dismiss").into());
    let tokens = &env.tokens;
    let ink = rgba_color(tokens.color.text.normal);
    let paper = rgba_color(tokens.color.surface.panel);
    let font = tokens.font(crate::fonts::stack_facts(ui.ctx()), TypeRole::Body, false);
    let button_size = tokens.size.hit.target;
    let row = ui.horizontal(|ui| {
        let max_width = (ui.available_width() - button_size - ui.spacing().item_spacing.x).max(1.0);
        let label = egui::Label::new(RichText::new(text.as_str()).font(font).color(ink)).selectable(true).wrap();
        ui.scope(|ui| {
            ui.set_max_width(max_width);
            let (pos, galley, response) = label.layout_in_ui(ui);
            response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text.as_str()));
            let edge = tokens.stroke.thin;
            for offset in [vec2(-edge, 0.0), vec2(edge, 0.0), vec2(0.0, -edge), vec2(0.0, edge)] {
                ui.painter().galley_with_override_text_color(pos + offset, galley.clone(), paper);
            }
            LabelSelectionState::label_text_selection(ui, &response, pos, galley, ink, Stroke::NONE);
        });
        let close = ui.add(egui::Button::new("×").frame(false).min_size(vec2(button_size, button_size)));
        close.widget_info(|| WidgetInfo::labeled(Role::Button, true, dismiss.as_str()));
        close.on_hover_text(dismiss.as_str())
    });
    CardOutcome::new(row.response.contains_pointer() || row.inner.has_focus(), row.inner.clicked().then_some(ToastEnd::Dismissed))
}
