use craft::ui::{runtime::env::Env, style::rgba_color};
use egui::{Response, Role, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetInfo, WidgetText, pos2, vec2};

pub(super) fn tab_frame(ui: &Ui) -> egui::Frame {
    let colors = Env::of(ui).tokens.color;
    egui::Frame::new().fill(rgba_color(colors.state.hover)).corner_radius(9).inner_margin(3)
}

pub(super) fn tab(ui: &mut Ui, label: &str, selected: bool, width: Option<f32>) -> Response {
    let env = Env::of(ui);
    let colors = &env.tokens.color;
    let ink = if selected { colors.text.normal } else { colors.text.muted };
    let mut button = egui::Button::selectable(selected, egui::RichText::new(label).color(rgba_color(ink))).corner_radius(7).min_size(vec2(0.0, 25.0));
    if selected {
        button = button.fill(rgba_color(colors.surface.raised)).stroke(Stroke::new(1.0, rgba_color(colors.line.border)));
    }
    let response = match width {
        Some(width) => ui.add_sized([width, 25.0], button.truncate()).on_hover_text(label),
        None => ui.add(button),
    };
    if response.has_focus() {
        ui.painter().rect_stroke(response.rect, 7, Stroke::new(env.tokens.stroke.focus, rgba_color(colors.line.focus)), StrokeKind::Inside);
    }
    response
}

pub(super) fn model(ui: &mut Ui, name: &str, selected: bool) -> Response {
    row(ui, name, Kind::Model(selected), TextWrapMode::Wrap)
}

pub(super) fn checkbox(ui: &mut Ui, checked: &mut bool, label: &str) -> Response {
    let mut response = row(ui, label, Kind::Check(*checked), TextWrapMode::Wrap);
    if response.clicked() && !ui.is_sizing_pass() {
        *checked = !*checked;
        response.mark_changed();
    }
    response
}

/// Width of an unwrapped checkbox in a toolbar with other controls.
pub(super) fn checkbox_width(ui: &Ui, label: &str) -> f32 {
    let tokens = &Env::of(ui).tokens;
    let galley = WidgetText::from(label).into_galley(ui, Some(TextWrapMode::Extend), f32::INFINITY, TextStyle::Body);
    galley.size().x + 2.0 * tokens.space.pad.regular + tokens.size.icon.sm + tokens.space.gap.inline
}

/// Catalogs with many entries use a fixed row height so scrolling can skip off-screen models.
pub(super) fn model_single_line(ui: &mut Ui, name: &str, selected: bool) -> Response {
    row(ui, name, Kind::Model(selected), TextWrapMode::Truncate)
}

pub(super) fn single_line_height(ui: &Ui) -> f32 {
    let env = Env::of(ui);
    (ui.text_style_height(&TextStyle::Body) + 2.0 * env.tokens.space.pad.control).max(env.tokens.size.control.md)
}

pub(super) fn catalog_scroll(ui: &Ui, salt: &'static str) -> egui::ScrollArea {
    let row_height = single_line_height(ui) + ui.spacing().item_spacing.y;
    let height = (row_height * 6.5).min(ui.ctx().content_rect().height() * 0.5);
    // An anchored popup sized while loading can offer almost no height when the catalog arrives.
    // Give the scroll view its own viewport. Auto-shrink still fits a short or filtered list.
    egui::ScrollArea::vertical().id_salt(salt).min_scrolled_height(height).max_height(height)
}

pub(super) fn catalog(ui: &mut Ui, salt: &'static str, names: &[impl AsRef<str>], selected: Option<&str>) -> Option<String> {
    let scroll = catalog_scroll(ui, salt);
    let mut picked = None;
    if names.len() <= 32 {
        scroll.show(ui, |ui| {
            for name in names {
                let name = name.as_ref();
                if model(ui, name, selected == Some(name)).clicked() {
                    picked = Some(name.to_owned());
                }
            }
        });
    } else {
        // Long catalogs render only the visible rows. Short and filtered lists can wrap long names.
        let height = single_line_height(ui);
        scroll.show_rows(ui, height, names.len(), |ui, range| {
            for name in &names[range] {
                let name = name.as_ref();
                if model_single_line(ui, name, selected == Some(name)).clicked() {
                    picked = Some(name.to_owned());
                }
            }
        });
    }
    picked
}

/// A menu whose contents can grow after an asynchronous model lookup finishes.
pub(super) fn settings_dropdown(ui: &mut Ui, label: &str, text: String, options: impl FnOnce(&mut Ui)) -> Response {
    let width = ui.available_width();
    let tokens = &Env::of(ui).tokens;
    let button = egui::Button::new(text.as_str())
        .right_text("⌄")
        .corner_radius(tokens.shape.radius.control)
        .stroke(Stroke::new(1.0, rgba_color(tokens.color.line.border)))
        .truncate();
    let response = ui
        .scope(|ui| {
            ui.visuals_mut().widgets.inactive.weak_bg_fill = rgba_color(tokens.color.surface.raised);
            ui.add_sized([width, single_line_height(ui)], button)
        })
        .inner
        .accessible_name(label);
    let open = egui::Popup::menu(&response)
        .width(width)
        .accessible_name(label)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(options)
        .is_some();
    if open && ui.input(|input| input.key_pressed(egui::Key::Escape)) {
        response.request_focus();
    }
    ui.ctx().accesskit_node_builder(response.id, |node| {
        node.set_has_popup(egui::accesskit::HasPopup::Menu);
        node.set_expanded(open);
        node.set_value(text.as_str());
    });
    response
}

pub(super) fn action(ui: &mut Ui, label: &str) -> Response {
    row(ui, label, Kind::Action, TextWrapMode::Wrap)
}

pub(super) fn submenu(ui: &mut Ui, label: &str) -> Response {
    row(ui, label, Kind::Submenu, TextWrapMode::Wrap)
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Model(bool),
    Check(bool),
    Submenu,
    Action,
}

fn row(ui: &mut Ui, label: &str, kind: Kind, wrap: TextWrapMode) -> Response {
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let width = ui.available_width();
    let inset = tokens.space.pad.regular;
    let mark_size = tokens.size.icon.sm;
    let mark_space = if kind != Kind::Action { mark_size + tokens.space.gap.inline } else { 0.0 };
    let text_width = (width - 2.0 * inset - mark_space).max(1.0);
    let galley = WidgetText::from(label).into_galley(ui, Some(wrap), text_width, TextStyle::Body);
    let inline_check = matches!(kind, Kind::Check(_)) && ui.layout().main_dir.is_horizontal();
    let width = if inline_check { width.min(galley.size().x + 2.0 * inset + mark_space) } else { width };
    let height = single_line_height(ui);
    let height = if wrap == TextWrapMode::Wrap { height.max(galley.size().y + 2.0 * tokens.space.pad.control) } else { height };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if matches!(kind, Kind::Model(_)) && response.gained_focus() {
        response.scroll_to_me(None);
    }
    let kind = match kind {
        Kind::Check(checked) if response.clicked() && !ui.is_sizing_pass() => Kind::Check(!checked),
        _ => kind,
    };
    response.widget_info(|| match kind {
        Kind::Model(selected) => WidgetInfo::selected(Role::MenuItemRadio, ui.is_enabled(), selected, label),
        Kind::Check(checked) => WidgetInfo::selected(Role::CheckBox, ui.is_enabled(), checked, label),
        Kind::Submenu | Kind::Action => WidgetInfo::labeled(Role::MenuItem, ui.is_enabled(), label),
    });
    if kind == Kind::Submenu {
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_has_popup(egui::accesskit::HasPopup::Menu));
    }
    let elided = galley.elided;
    if ui.is_rect_visible(rect) {
        let selected = matches!(kind, Kind::Model(true) | Kind::Check(true));
        let colors = &tokens.color;
        let radius = tokens.shape.radius.control;
        let fill = if response.is_pointer_button_down_on() {
            Some(colors.state.pressed)
        } else if response.hovered() {
            Some(colors.state.hover)
        } else if selected {
            Some(colors.state.stripe)
        } else {
            None
        };
        let painter = ui.painter().with_clip_rect(rect);
        if let Some(fill) = fill {
            painter.rect_filled(rect, radius, rgba_color(fill));
        }
        if response.has_focus() {
            painter.rect_stroke(rect, radius, Stroke::new(tokens.stroke.focus, rgba_color(colors.line.focus)), StrokeKind::Inside);
        }
        let ink = if !ui.is_enabled() {
            colors.text.disabled
        } else if kind == Kind::Action {
            colors.text.muted
        } else {
            colors.text.normal
        };
        let ink = rgba_color(ink);
        let rtl = ui.style().right_to_left;
        let x = if rtl { rect.right() - inset - galley.size().x } else { rect.left() + inset };
        let y = rect.center().y - galley.size().y * 0.5;
        painter.galley_with_override_text_color(pos2(x, y), galley, ink);
        if selected || matches!(kind, Kind::Check(false) | Kind::Submenu) {
            let x = if rtl { rect.left() + inset } else { rect.right() - inset - mark_size };
            let point = |u: f32, v: f32| pos2(x + u * mark_size, rect.center().y + v * mark_size);
            if kind == Kind::Check(false) {
                let square = egui::Rect::from_center_size(point(0.5, 0.0), vec2(mark_size, mark_size));
                painter.rect_stroke(square, 2, Stroke::new(tokens.stroke.thin, rgba_color(colors.text.muted)), StrokeKind::Inside);
            } else {
                let points = if selected {
                    [point(0.12, 0.0), point(0.38, 0.25), point(0.88, -0.28)]
                } else {
                    let (start, end) = if rtl { (0.64, 0.36) } else { (0.36, 0.64) };
                    [point(start, -0.28), point(end, 0.0), point(start, 0.28)]
                };
                painter.line(points.to_vec(), Stroke::new(tokens.stroke.medium, ink));
            }
        }
    }
    if elided { response.on_hover_text(label) } else { response }
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::ui::testing::Fixture;

    #[test]
    fn long_names_wrap_in_small_lists_and_keep_a_fixed_height_in_the_catalog() {
        let wrapped = "example-provider/long-model-name-with-a-release-and-context-size";
        let compact = "example-provider/another-long-model-name-with-a-release-and-context-size";
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(160.0);
            model(ui, wrapped, true);
            model_single_line(ui, compact, false);
            model_single_line(ui, "short", true);
        });
        fixture.settle();
        let wrapped = fixture.by_label(wrapped).unwrap().rect;
        let compact = fixture.by_label(compact).unwrap().rect;
        let short = fixture.by_label("short").unwrap().rect;
        assert!(wrapped.height() > compact.height());
        assert_eq!(compact.size(), short.size());
        assert_eq!(wrapped.width(), compact.width());
    }
}
