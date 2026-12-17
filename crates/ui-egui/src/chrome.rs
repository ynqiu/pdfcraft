//! Window composition: the shell's title bar, mode bar, view rail, dock and page area.

use craft::behavior::{IconId, Proposal};
use craft::keymap::CommandRef;
use craft::menu::ThemeChoice;
use craft::theme::ModeChoice;
use craft::ui::buttons::{Button, CommandSearch, IconButton};
use craft::ui::contract::{Bind, Outcome as _, Props as _, Show as _, ShowContainer as _, Sizing};
use craft::ui::menu::{Menu, MenuItem};
use craft::ui::popover::DropVeil;
use craft::ui::runtime::env::WindowKey;
use craft::ui::shell::{AppShell, Slot, TitleBar};
use craft::ui::tabs::Tab;

use crate::panes::Place;
use crate::{PdfCraftApp, side_panels};

pub(crate) mod doc_tabs;
mod mode_bar;
mod paper;
pub(crate) mod view_rail;

pub(crate) const HOME_ICON: &str = "home";

/// Compose the window: title bar, mode bar, view rail and the dock, whose document panel holds the
/// pages.
///
/// The shell carries out every screen-mode change; the mode it ends the pass with goes back to the
/// app, which does the presentation work in one place.
pub(crate) fn shell(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    // Production's dialogs end with their buttons: no close x in the title row.
    craft::ui::dialog::set_close_button(ui.ctx(), false);
    let hidden = app.hidden_interface();
    let modes_visible = !hidden.mode_bar(app.native_menu.is_some());
    let window_ui = !hidden.window_ui;
    let fallback_rail = window_ui && !app.rail_controls_top && !side_panels::top_editing_layout(app) && side_panels::rail_anchor(app).is_none();
    // The view controls in a bar above the document (#5240): the bar is its own row, so it never covers the page.
    let controls_bar = window_ui && app.rail_controls_top && app.active_ids().is_some() && !app.full_screen_document();
    let out = AppShell::new(WindowKey::main())
        .toast_alignment(egui::Align2::RIGHT_TOP)
        .screen_mode(Bind::given(app.screen_mode))
        // A presentation shows the page and nothing else, so no reveal brings the bars back.
        .allow_reveal(false)
        // macOS with a right-to-left system language puts the traffic lights at the right: the title bar mirrors
        // with them, Home beside the lights and the tabs reading from the right (production 4448ee940).
        .title_follows_lights(true)
        .title_bar(|ui, _, app: &mut PdfCraftApp| title_bar(app, ui))
        .top(Slot::new("modes").visible(modes_visible), |ui, _, app: &mut PdfCraftApp| mode_bar::show(app, ui))
        .top(Slot::new("view-rail-top").visible(controls_bar), |ui, _, app: &mut PdfCraftApp| {
            // A narrow window scrolls the row sideways, so every control stays reachable.
            egui::ScrollArea::horizontal().id_salt("view-rail-top").auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal(|ui| view_rail::show_top(app, ui));
            });
        })
        .start(
            Slot::new("view-rail-start").visible(fallback_rail && app.rail_side == craft::behavior::DockSide::Start),
            |ui, _, app: &mut PdfCraftApp| view_rail::show(app, ui),
        )
        .end(Slot::new("view-rail").visible(fallback_rail && app.rail_side == craft::behavior::DockSide::End), |ui, _, app: &mut PdfCraftApp| {
            view_rail::show(app, ui)
        })
        .body(|ui, _, app: &mut PdfCraftApp| window_body(app, ui))
        .show(ui, app);
    // PLAN: assumed `set_screen_mode(&mut self, ScreenMode)` (pdf-shell-w8)
    app.set_screen_mode(out.screen_mode);
}

/// The dock, under the veil that shows files held over the window. Files dropped on the window open as
/// documents; the Combine files tab takes its own through its veil.
fn window_body(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let mut dropped = None;
    let pages = app.dock.layout().panel_state(&side_panels::PanelId::Pages) == craft::behavior::dock::PanelState::Front
        && !app.modal_open()
        && !app.palette_open
        && !app.full_screen_document()
        && !app.hidden_interface().window_ui
        && !(app.mode == crate::Mode::AllTools && app.all_tools_full);
    let positional = app.active_ids().is_some_and(|(index, id)| {
        app.session.get(id).is_some_and(|doc| {
            doc.allows_assembly() && app.views.get(index).is_some_and(|view| view.organize || (pages && doc.read_only_reason.is_none()))
        })
    });
    let veil = DropVeil::new(tl!("Drop to open the files"));
    // Pages thumbnails need a position too, before the window fallback can open the files.
    let veil = if positional { veil.positional() } else { veil };
    let _ = veil.show_with_files(ui, |ui, files| {
        if let Some(files) = files {
            dropped = Some(files.files.clone());
        }
        side_panels::dock(app, ui);
    });
    if let Some(files) = dropped
        && !app.combine_showing()
    {
        // While the page grid shows, it takes files dropped anywhere in the window: one let go off the grid goes
        // in after the last page, as there is no gap under the pointer to say where.
        let grid = app.active_ids().filter(|(_, id)| app.session.get(*id).is_some_and(|doc| doc.allows_assembly())).map(|(index, _)| index);
        match grid.and_then(|index| app.views.get_mut(index)).filter(|view| view.organize) {
            Some(view) => view.dropped_files = Some((usize::MAX, files)),
            None => {
                let ctx = ui.ctx().clone();
                app.open_dropped(&ctx, files);
            }
        }
    }
}

/// The title bar: Home, the document tabs and Open, then command search, shortcuts, theme and
/// Preferences buttons. The window's caption buttons are the bar's own.
fn title_bar(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let ctx = ui.ctx().clone();
    let (theme_icon, theme_label) = match app.theme_preference {
        ModeChoice::System => ("monitor", tl!("Use system setting")),
        ModeChoice::Light => ("sun", tl!("Light gray")),
        ModeChoice::Dark => ("moon", tl!("Dark gray")),
    };
    // The button names the choice it shows; a click steps to the next one.
    let theme_label = format!("{}: {theme_label}", tl!("Display theme"));
    let show_search = !app.hidden_interface().toolbar;
    let search = || CommandSearch::new("view.palette", tl!("Find tools and commands"));
    let search_size = search().measure_in(ui, Proposal::Ideal);
    let gap = ui.spacing().item_spacing.x;
    let icon_slot = IconButton::new(IconId::new(HOME_ICON)).measure_in(ui, Proposal::Ideal).x + gap;
    let open_width =
        Button::command("file.open").label(crate::commands::control_label("file.open")).icon(IconId::new("plus")).measure_in(ui, Proposal::Ideal).x;
    // Leave room for Home, the three trailing buttons, window controls and Open.
    let mut search_room = ui.ctx().content_rect().width() - 7.0 * icon_slot - open_width - 2.0 * gap;
    let min_search_width = search().sizing(Sizing::Content).measure_in(ui, Proposal::Ideal).x;
    for view in app.views.iter().filter(|v| v.place() == Place::Main && !v.group.is_some_and(|id| app.group(id).is_some_and(|g| g.collapsed))) {
        if search_room < min_search_width {
            break;
        }
        if let Some(doc) = app.session.get(view.id) {
            let mut tab = Tab::new(doc.name.clone()).icon(IconId::new("file-text"));
            // Long file names can elide in the strip. Reserve a readable prefix and its icons;
            // short titles give the remaining space back to the search field.
            let tab_width = tab.measure_in(ui, Proposal::Ideal).x.min(5.0 * icon_slot);
            search_room -= tab_width + gap;
        }
    }
    let paper = app.active_ids().map(|_| (app.reading_appearance(), app.reading_warmth()));
    let mut paper_action = None;
    let out = TitleBar::new()
        .trailing(|ui, _| {
            if show_search {
                // Let the title row align all three forms. A narrower field can take just
                // the room its translated label, magnifier and keyboard shortcut need.
                if search_room >= search_size.x {
                    search().show(ui);
                } else if search_room >= min_search_width {
                    search().sizing(Sizing::Content).show(ui);
                } else {
                    IconButton::command(IconId::new("search"), "view.palette").label(tl!("Find tools and commands")).show(ui);
                }
            }
            IconButton::command(IconId::new("circle-help"), "help.shortcuts").show(ui);
            let opener = if let Some((mode, warmth)) = paper {
                let (response, change) = paper::button(mode, warmth, ui);
                paper_action = change;
                response
            } else {
                IconButton::command(IconId::new(theme_icon), ThemeChoice::NextMode.command()).label(theme_label.clone()).show(ui).response().clone()
            };
            Menu::context(tl!("Appearance"), &opener).show(ui, |ui, _| {
                let appearance = CommandRef::with_params("app.preferences", serde_json::json!({ "tab": "appearance" }));
                MenuItem::command(appearance).label(tl!("Appearance settings…")).show(ui);
            });
            IconButton::command(IconId::new("settings"), "app.preferences").show(ui);
        })
        .show(ui, |ui, _| {
            let home = app.active.is_none() && !app.combine_showing();
            if IconButton::new(IconId::new(HOME_ICON)).label(tl!("Home")).selected(home).show(ui).clicked() {
                app.active = None;
                app.combine_tab.focused = false;
            }
            doc_tabs::strip(app, ui, Place::Main);
        })
        .output;
    if let Some(action) = paper_action {
        action.apply(app);
    }
    if out.close_requested {
        app.request_quit(&ctx);
    }
}

/// What the rail shows under the page box: the page count, or, when the current page's label is
/// not its physical number (front matter numbered i, ii, …), its position as "3/180" (#2834).
fn page_position(current: usize, count: usize, label: &str) -> String {
    let number = current.saturating_add(1).to_string();
    if label.is_empty() || label == number || current >= count { count.to_string() } else { format!("{number}/{count}") }
}

#[cfg(test)]
mod page_position_tests {
    use super::page_position;

    #[test]
    fn position_shows_only_when_the_label_is_not_the_page_number() {
        assert_eq!(page_position(0, 180, "i"), "1/180");
        assert_eq!(page_position(2, 180, "1"), "3/180");
        assert_eq!(page_position(2, 180, "3"), "180");
        assert_eq!(page_position(2, 180, ""), "180");
        assert_eq!(page_position(0, 0, "i"), "0");
        assert_eq!(page_position(usize::MAX, 3, "x"), "3");
    }
}
