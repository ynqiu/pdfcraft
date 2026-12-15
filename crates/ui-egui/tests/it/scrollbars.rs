//! The page indicators stay slim over the PDF while their full-width hit areas remain easy to drag.

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pdfcraft_ui_egui::PdfCraftApp;

/// Six 300 × 200 pt pages in continuous mode.
fn harness(width: f32, density: f32, zoom: &'static str) -> Harness<'static, PdfCraftApp> {
    let mut h = Harness::builder().with_size(egui::vec2(width, 900.0)).with_pixels_per_point(density).build_eframe(move |cc| {
        crate::support::install_runtime(&cc.egui_ctx);
        {
            let mut app = crate::control::new_app();
            app.set_option(&egui::Context::default(), "language", "en").unwrap();
            app.open_bytes(&egui::Context::default(), "pages.pdf", None, crate::support::fixtures::pdf_pages(6)).unwrap();
            app.set_option(&egui::Context::default(), "continuous", "on").unwrap();
            app.set_option(&egui::Context::default(), "zoom", zoom).unwrap();
            app
        }
    });
    crate::support::settle(&mut h);
    h.run_steps(5);
    h
}

/// The full clickable track as registered in the accessibility tree.
fn vertical_bar(h: &Harness<'static, PdfCraftApp>) -> egui::Rect {
    h.get_by_role_and_label(egui::accesskit::Role::ScrollBar, "Vertical scroll bar").rect()
}

#[test]
fn the_vertical_scroll_bar_is_a_usable_width() {
    let h = harness(1400.0, 1.0, "300");
    let track = vertical_bar(&h);
    assert!(track.width() >= 16.0, "the scroll bar is a usable width ({:.1} pt), not a sliver the user must preempt", track.width());
}

/// The two visible rectangles inside an access track, longest first (track then thumb).
#[cfg(target_os = "macos")]
fn painted_bar(h: &Harness<'static, PdfCraftApp>, hit: egui::Rect, horizontal: bool) -> [egui::Rect; 2] {
    fn collect(shape: &egui::Shape, hit: egui::Rect, horizontal: bool, found: &mut Vec<egui::Rect>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect(shape, hit, horizontal, found)),
            egui::Shape::Rect(paint) if paint.fill.a() > 0 && hit.expand(0.01).contains_rect(paint.rect) => {
                let edge = if horizontal { paint.rect.bottom() - hit.bottom() } else { paint.rect.right() - hit.right() };
                if edge.abs() < 0.01 {
                    found.push(paint.rect);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    h.output().shapes.iter().for_each(|shape| collect(&shape.shape, hit, horizontal, &mut found));
    found.sort_by(|a, b| b.size().length_sq().total_cmp(&a.size().length_sq()));
    found.try_into().expect("the reader paints one track and one thumb at the access track's outer edge")
}

#[cfg(target_os = "macos")]
#[test]
fn both_page_indicators_stay_slim_and_drag_from_outside_their_ink_on_retina() {
    let mut h = harness(740.0, 2.0, "200");
    let ctx = h.ctx.clone();
    h.state_mut().set_option(&ctx, "ui-scale", "200%").unwrap();
    h.run_steps(5);
    for (horizontal, name) in [(true, "Horizontal scroll bar"), (false, "Vertical scroll bar")] {
        let hit = h.get_by_role_and_label(egui::accesskit::Role::ScrollBar, name).rect();
        let across = |rect: egui::Rect| if horizontal { rect.height() } else { rect.width() };
        let [track, thumb] = painted_bar(&h, hit, horizontal);
        assert!(across(track) < across(hit) / 2.0 && across(thumb) < across(hit) / 2.0, "{name} resting ink {thumb:?}, hit {hit:?}");
        let start = if horizontal { egui::pos2(thumb.center().x, hit.center().y) } else { egui::pos2(hit.center().x, thumb.center().y) };
        let end = start + if horizontal { egui::vec2(36.0, 0.0) } else { egui::vec2(0.0, 36.0) };
        h.hover_at(start);
        h.run_steps(2);
        let [track, thumb] = painted_bar(&h, hit, horizontal);
        assert!(across(track) < across(hit) / 2.0 && !thumb.contains(start), "{name} hover ink {thumb:?}, start {start:?}");
        let before = h.state().views[0].view.offset;
        h.drag_at(start);
        h.hover_at(end);
        h.drop_at(end);
        h.run_steps(4);
        let after = h.state().views[0].view.offset;
        assert!(if horizontal { after.0 != before.0 } else { after.1 != before.1 }, "{name} moves on a drag from the clear part of its thumb");
    }
}
