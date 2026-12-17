//! Page appearance in the document title bar.
use craft::behavior::IconId;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Outcome as _, Show as _};
use craft::ui::runtime::access::{Politeness, announce};
use egui::{Event, MouseWheelSource, MouseWheelUnit, Response, Ui};

use crate::{MAX_READING_WARMTH, PdfCraftApp, ReadingAppearance};

pub(super) enum Action {
    Select(ReadingAppearance),
    Adjust(i32),
}

impl Action {
    pub(super) fn apply(self, app: &mut PdfCraftApp) {
        match self {
            Self::Select(mode) => app.set_reading_palette(mode, Default::default()),
            Self::Adjust(steps) => {
                app.adjust_reading_warmth(steps);
            }
        }
    }
}

pub(super) fn button(mode: ReadingAppearance, warmth: u8, ui: &mut Ui) -> (Response, Option<Action>) {
    let icon = if mode == ReadingAppearance::Dark { "moon" } else { "sun" };
    let hint = tl!("Scroll up for warmer paper, down for cooler paper.");
    let name = tl!("Paper colour");
    // An IconButton label doubles as an automatic tooltip; the popup owns that space while open.
    let response = IconButton::new(IconId::new(icon)).show(ui).response().clone();
    let steps = wheel_steps(&response);
    let next = i32::from(warmth).saturating_add(steps).clamp(0, i32::from(MAX_READING_WARMTH)) as u8;
    let level = format!("{}  {}/{}", tl!("Temperature"), next, MAX_READING_WARMTH);
    let mut action = None;
    if next != warmth {
        action = Some(Action::Adjust(steps));
        announce(ui.ctx(), level.clone(), Politeness::Polite);
        ui.ctx().request_repaint();
    }
    let popup = egui::Popup::menu(&response).accessible_name(name).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let popup_open = popup
        .show(|ui| {
            ui.set_min_width(150.0);
            let mut warmth = next;
            if ui.add(egui::Slider::new(&mut warmth, 0..=MAX_READING_WARMTH).text(tl!("Temperature"))).changed() {
                action = Some(Action::Adjust(i32::from(warmth) - i32::from(next)));
            }
            ui.separator();
            for (choice, label) in [
                (ReadingAppearance::Original, tl!("Original paper")),
                (ReadingAppearance::Warm, tl!("Warm paper")),
                (ReadingAppearance::Dark, tl!("Dark paper")),
            ] {
                if ui.selectable_label(choice == mode, label).clicked() {
                    action = Some(Action::Select(choice));
                    ui.close();
                }
            }
        })
        .is_some();
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_label(name);
        node.set_has_popup(egui::accesskit::HasPopup::Menu);
        node.set_expanded(popup_open);
        node.set_description(hint);
        node.set_value(level.clone());
    });
    if response.hovered() && !popup_open {
        if ui.input(|i| i.time_since_last_scroll() < 0.7) {
            egui::Tooltip::for_widget(&response).show(|ui| {
                ui.label(&level);
            });
        } else {
            response.clone().on_hover_text(hint);
        }
    }
    (response, action)
}

/// Accumulate fine trackpad deltas only during the current hover. One mouse notch changes one level.
fn wheel_steps(response: &Response) -> i32 {
    let ctx = &response.ctx;
    let id = response.id.with("paper-wheel");
    if !response.hovered() {
        ctx.data_mut(|d| d.remove::<f32>(id));
        return 0;
    }
    let mut remainder = ctx.data(|d| d.get_temp::<f32>(id)).unwrap_or_default();
    let mut steps = 0_i32;
    ctx.input_mut(|input| {
        input.events.retain(|event| {
            let Event::MouseWheel { unit, delta, modifiers, source, .. } = event else { return true };
            if modifiers.any() || !delta.is_finite() || delta.y == 0.0 || delta.y.abs() < delta.x.abs() {
                return true;
            }
            if *source != MouseWheelSource::Momentum {
                let units = match unit {
                    MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
                    MouseWheelUnit::Point if *source == MouseWheelSource::Wheel => delta.y.signum(),
                    MouseWheelUnit::Point => delta.y / 36.0,
                };
                if units * remainder < 0.0 {
                    remainder = 0.0;
                }
                remainder += units;
                let whole = remainder.trunc();
                steps = steps.saturating_add(whole as i32);
                remainder -= whole;
            }
            false
        });
    });
    ctx.data_mut(|d| d.insert_temp(id, remainder));
    steps
}
