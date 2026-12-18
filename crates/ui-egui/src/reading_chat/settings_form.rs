//! Labels move above their controls when the sidebar cannot fit two readable columns.
use craft::ui::{runtime::env::Env, style::rgba_color};
use egui::{Align, Label, Layout, RichText, Ui, UiBuilder, vec2};

/// Keep the same widget hierarchy on either side of the breakpoint so a resize preserves focus.
fn row<R>(ui: &mut Ui, label: Option<&str>, contents: impl FnOnce(&mut Ui) -> R) -> R {
    let tokens = &Env::of(ui).tokens;
    let lengths = &tokens.size.length;
    let width = ui.available_width();
    let gap = tokens.space.gap.section;
    let caption = lengths.short;
    let wide = width >= caption + gap + lengths.field.md;
    let layout = if wide { Layout::left_to_right(Align::Min) } else { Layout::top_down(Align::Min) };
    ui.scope_builder(UiBuilder::new().layout(layout), |ui| {
        ui.spacing_mut().item_spacing.x = gap;
        ui.spacing_mut().item_spacing.y = tokens.space.gap.row;
        if let Some(label) = label {
            let size = if wide { vec2(caption, tokens.size.control.md) } else { vec2(width, 0.0) };
            ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
                ui.set_width(size.x);
                ui.add(Label::new(RichText::new(label).strong()).wrap());
            });
        } else if wide {
            ui.add_space(caption + gap);
        }
        let control_width = if wide { width - caption - gap } else { width };
        ui.allocate_ui_with_layout(vec2(control_width, 0.0), Layout::top_down(Align::Min), |ui| {
            ui.set_width(control_width);
            contents(ui)
        })
        .inner
    })
    .inner
}

pub(super) fn field<R>(ui: &mut Ui, label: &str, contents: impl FnOnce(&mut Ui) -> R) -> R {
    row(ui, Some(label), contents)
}

/// Supporting text and secondary actions align with the associated control.
pub(super) fn detail(ui: &mut Ui, contents: impl FnOnce(&mut Ui)) {
    row(ui, None, contents);
}

pub(super) fn hint(ui: &mut Ui, text: &str) {
    let color = rgba_color(Env::of(ui).tokens.color.text.muted);
    ui.add(Label::new(RichText::new(text).color(color)).wrap());
}

pub(super) fn section_gap(ui: &mut Ui) {
    ui.add_space(Env::of(ui).tokens.space.gap.section);
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, rc::Rc};

    use super::*;
    use craft::ui::testing::Fixture;

    #[test]
    fn narrowing_the_settings_stacks_labels_without_losing_the_active_editor() {
        let width = Rc::new(Cell::new(480.0));
        let available = width.clone();
        let mut model = String::new();
        let mut fixture = Fixture::new(move |ui| {
            ui.set_width(available.get());
            field(ui, "Model service", |ui| {
                let _ = ui.button("Choose a service");
            });
            field(ui, "Model", |ui| {
                ui.text_edit_singleline(&mut model).accessible_name("Model ID");
            });
        });
        fixture.settle();
        let caption = |ui: &Fixture| {
            let tree = ui.tree();
            let key = tree.keys().into_iter().find(|&key| tree.value_of(key) == Some("Model")).unwrap();
            tree.bounds_of(key).unwrap()
        };
        let service = fixture.by_label("Choose a service").unwrap().rect;
        let editor = fixture.by_label("Model ID").unwrap();
        assert_eq!(service.left(), editor.rect.left());
        assert!(caption(&fixture).right() < editor.rect.left());
        fixture.click(&editor);
        width.set(210.0);
        fixture.settle();
        let narrow = fixture.by_label("Model ID").unwrap();
        assert_eq!(fixture.tree().focused_key(), narrow.node);
        assert_eq!(editor.node, narrow.node);
        let caption = caption(&fixture);
        assert!(caption.bottom() < narrow.rect.top());
        assert_eq!(caption.left(), narrow.rect.left());
    }
}
