use craft::ui::{runtime::env::Env, style::rgba_color};
use egui::{Response, Role, Sense, Stroke, StrokeKind, TextStyle, TextWrapMode, Ui, WidgetInfo, WidgetText, pos2, vec2};

pub(super) fn model(ui: &mut Ui, name: &str, selected: bool) -> Response {
    row(ui, name, Some(selected), TextWrapMode::Wrap)
}

/// Catalogs with many entries use a fixed row height so scrolling can skip off-screen models.
pub(super) fn model_single_line(ui: &mut Ui, name: &str, selected: bool) -> Response {
    row(ui, name, Some(selected), TextWrapMode::Truncate)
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

pub(super) fn action(ui: &mut Ui, label: &str) -> Response {
    row(ui, label, None, TextWrapMode::Wrap)
}

fn row(ui: &mut Ui, label: &str, selection: Option<bool>, wrap: TextWrapMode) -> Response {
    let env = Env::of(ui);
    let tokens = &env.tokens;
    let width = ui.available_width();
    let inset = tokens.space.pad.regular;
    let mark_size = tokens.size.icon.sm;
    let mark_space = if selection.is_some() { mark_size + tokens.space.gap.inline } else { 0.0 };
    let text_width = (width - 2.0 * inset - mark_space).max(1.0);
    let galley = WidgetText::from(label).into_galley(ui, Some(wrap), text_width, TextStyle::Body);
    let height = single_line_height(ui);
    let height = if wrap == TextWrapMode::Wrap { height.max(galley.size().y + 2.0 * tokens.space.pad.control) } else { height };
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    response.widget_info(|| match selection {
        Some(selected) => WidgetInfo::selected(Role::MenuItemRadio, ui.is_enabled(), selected, label),
        None => WidgetInfo::labeled(Role::MenuItem, ui.is_enabled(), label),
    });
    let elided = galley.elided;
    if ui.is_rect_visible(rect) {
        let selected = selection == Some(true);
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
        } else if selection.is_none() {
            colors.text.muted
        } else {
            colors.text.normal
        };
        let ink = rgba_color(ink);
        let rtl = ui.style().right_to_left;
        let x = if rtl { rect.right() - inset - galley.size().x } else { rect.left() + inset };
        let y = rect.center().y - galley.size().y * 0.5;
        painter.galley_with_override_text_color(pos2(x, y), galley, ink);
        if selected {
            let x = if rtl { rect.left() + inset } else { rect.right() - inset - mark_size };
            let point = |u: f32, v: f32| pos2(x + u * mark_size, rect.center().y + v * mark_size);
            painter.line(vec![point(0.12, 0.0), point(0.38, 0.25), point(0.88, -0.28)], Stroke::new(tokens.stroke.medium, ink));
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
