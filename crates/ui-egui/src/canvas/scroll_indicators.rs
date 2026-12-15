//! Slim ink for the page view's full-width, accessible scroll controls.

use craft::behavior::PartKey;
use craft::ui::runtime::{env::Env, pointer};
use egui::{CornerRadius, Rect, Shape, Ui, layers::ShapeIdx};

/// Identifies a docked track and its thumb in the page view's scroll-bar paint slot.
/// Check the exact outer edge and common cross-axis span as well as their nesting.
fn track(pair: &[Shape], canvas: Rect, margin: f32) -> Option<(Rect, PartKey)> {
    let [Shape::Rect(track), Shape::Rect(thumb)] = pair else { return None };
    let (track, thumb) = (track.rect, thumb.rect);
    if !canvas.contains_rect(track) || !track.contains_rect(thumb) {
        return None;
    }
    let key = if track.bottom() == canvas.bottom() - margin && track.left() == canvas.left() + margin && track.y_range() == thumb.y_range() {
        PartKey::new("horizontal")
    } else if track.right() == canvas.right() - margin && track.top() == canvas.top() + margin && track.x_range() == thumb.x_range() {
        PartKey::new("vertical")
    } else {
        return None;
    };
    Some((track, key))
}

/// PageView reserves its scroll-bar PaintSlot above the pictures, then its pre-draw tool
/// slot, immediately before our overlay callback. Work only in that slot. The framework
/// keeps ownership of the actual hit parts, drag ranges, access nodes and state colours.
pub(super) fn paint(ui: &Ui, canvas: Rect) {
    let ctx = ui.ctx();
    let layer = ui.layer_id();
    let tokens = &Env::of(ui).tokens;
    let Some((slot, bars)) = ctx.graphics(|graphics| {
        let list = graphics.get(layer)?;
        let index = list.next_idx().0.checked_sub(2)?;
        let Shape::Vec(shapes) = &list.all_entries().nth(index)?.shape else { return None };
        if !matches!(shapes.len(), 2 | 4) {
            return None;
        }
        let margin = tokens.space.gap.tight;
        let first = track(&shapes[..2], canvas, margin)?;
        let second = if shapes.len() == 4 { Some(track(&shapes[2..], canvas, margin)?) } else { None };
        Some((ShapeIdx(index), [Some(first), second]))
    }) else {
        return;
    };
    let to_screen = ctx.layer_transform_to_global(layer).unwrap_or_default();
    let pointer = ctx.input(|input| [input.pointer.hover_pos(), input.pointer.press_origin()]);
    for (index, (hit, key)) in bars.into_iter().flatten().enumerate() {
        // The registered thumb retains its active state even when dragged beyond its track.
        let screen_hit = to_screen * hit;
        let hovered = pointer.into_iter().flatten().any(|pos| screen_hit.contains(pos))
            && pointer::shapes_at(ctx, screen_hit.center()).into_iter().any(|(owner, part)| {
                part.is_some_and(|part| part.key == key) && pointer::active_part(ctx, owner).is_some_and(|active| active.key == key)
            });
        let thickness = tokens.size.handle.sm * if hovered { 1.0 } else { 0.75 };
        ctx.graphics_mut(|graphics| {
            let Some(list) = graphics.get_mut(layer) else { return };
            list.mutate_shape(slot, |entry| {
                let Shape::Vec(shapes) = &mut entry.shape else { return };
                let Some([Shape::Rect(track), Shape::Rect(thumb)]) = shapes.as_chunks_mut::<2>().0.get_mut(index) else { return };
                for shape in [&mut *track, thumb] {
                    if key == PartKey::new("horizontal") {
                        shape.rect.min.y = hit.bottom() - thickness.min(hit.height());
                    } else {
                        shape.rect.min.x = hit.right() - thickness.min(hit.width());
                    }
                    shape.corner_radius = CornerRadius::from(thickness / 2.0);
                }
                track.fill = track.fill.gamma_multiply(if hovered { 0.45 } else { 0.16 });
            });
        });
    }
}
