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

fn has_horizontal_bar(h: &Harness<'static, PdfCraftApp>) -> bool {
    h.query_all_by_role_and_label(egui::accesskit::Role::ScrollBar, "Horizontal scroll bar").next().is_some()
}

#[test]
fn the_vertical_scroll_bar_is_a_usable_width() {
    let h = harness(1400.0, 1.0, "300");
    let track = vertical_bar(&h);
    assert!(track.width() >= 16.0, "the scroll bar is a usable width ({:.1} pt), not a sliver the user must preempt", track.width());
}

fn wheel(h: &mut Harness<'static, PdfCraftApp>, delta: egui::Vec2) {
    h.hover_at(h.state().views[0].viewport_rect().center());
    h.run_steps(1);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta,
        phase: egui::TouchPhase::Move,
        modifiers: egui::Modifiers::NONE,
        source: egui::MouseWheelSource::Trackpad,
    });
    h.run_steps(3);
}

#[test]
fn horizontal_scrolling_starts_when_the_paper_or_spread_exceeds_the_viewport() {
    for (layout, zoom, last_page) in [("continuous", "200", 0), ("two-up", "100", 1)] {
        let mut h = harness(1400.0, 2.0, zoom);
        let ctx = h.ctx.clone();
        h.state_mut().set_left_open(false);
        h.state_mut().set_option(&ctx, "layout", layout).unwrap();
        h.run_steps(5);
        let row = |h: &Harness<'static, PdfCraftApp>| {
            let view = &h.state().views[0];
            view.page_screen_rect(0).unwrap().union(view.page_screen_rect(last_page).unwrap())
        };
        let page_width = row(&h).width();
        let fixed_zoom = h.state().views[0].view.zoom;

        // Resize across both sides of the boundary, then grow back after panning.
        for spare in [32.0, 0.0, -48.0, 32.0] {
            let window_chrome = h.ctx.content_rect().width() - h.state().views[0].viewport_rect().width();
            h.set_size(egui::vec2(window_chrome + page_width + spare, 680.0));
            h.run_steps(5);
            let viewport = h.state().views[0].viewport_rect();
            let before = row(&h);
            assert!((viewport.width() - before.width() - spare).abs() < 0.51, "{layout}: viewport {viewport:?}, pages {before:?}");
            assert_eq!(h.state().views[0].view.zoom, fixed_zoom);
            assert_eq!(has_horizontal_bar(&h), spare < 0.0, "{layout}, spare width {spare}");

            wheel(&mut h, egui::vec2(-120.0, 0.0));
            let left_after_pan = row(&h).left();
            wheel(&mut h, egui::vec2(120.0, 0.0));
            let left_after_return = row(&h).left();
            if spare >= 0.0 {
                assert!((before.center().x - viewport.center().x).abs() <= 0.5, "{layout}: fitted paper stays centered");
                assert_eq!((left_after_pan, left_after_return), (before.left(), before.left()), "{layout}: no horizontal pan");
            } else {
                let travel = left_after_return - left_after_pan;
                let overflow = before.width() - viewport.width();
                assert!((travel - overflow).abs() <= 0.5, "{layout}: pan range {travel} must reach both edges of {overflow} points of overflow");
            }
        }
        let before = row(&h).top();
        wheel(&mut h, egui::vec2(0.0, -60.0));
        assert!(row(&h).top() < before, "{layout}: vertically continuous pages still scroll");
    }
}

#[test]
fn single_page_view_bounds_horizontal_pan_to_the_page_being_shown() {
    let mut h = crate::view::mixed_harness(&[("layout", "single"), ("zoom", "200")]);
    let zoom = h.state().views[0].view.zoom;
    for page in [0, 1, 0] {
        h.state_mut().views[0].go_to_page(page);
        h.run_steps(5);
        let view = &h.state().views[0];
        let rect = view.page_screen_rect(page).unwrap();
        let viewport = view.viewport_rect();
        let overflow = rect.width() - viewport.width();
        assert_eq!(view.view.zoom, zoom);
        assert_eq!(overflow > 0.0, page == 1, "only the second page is wider than the viewport");
        assert_eq!(has_horizontal_bar(&h), overflow > 0.0);
        wheel(&mut h, egui::vec2(-600.0, 0.0));
        let moved = h.state().views[0].page_screen_rect(page).unwrap();
        if overflow > 0.0 {
            assert!((moved.right() - viewport.right()).abs() <= 0.5, "pan to the wide page's far edge");
        } else {
            assert!((moved.center().x - viewport.center().x).abs() <= 0.5, "center the narrower paper, including after returning from the wide page");
            assert_eq!(moved.left(), rect.left(), "another page's width must not create a pan range on this page");
        }
    }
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
