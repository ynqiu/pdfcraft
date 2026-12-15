//! The top slot: the menus, the mode strip, the document buttons and the command search.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, IconId, ItemSource, Proposal, SelectionChange};
use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{CommandSearch, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, Pad, PopupKind, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Trigger};
use craft::ui::layout_components::Row;
use craft::ui::menu::{HelpEntry, Menu, MenuItem};
use craft::ui::patterns::panels::CommandPalette;
use craft::ui::runtime::env::Env;
use craft::ui::tabs::{Tab, TabKind, TabStrip};

use pdfcraft_engine::catalog::{Availability, TOOL_GROUPS};

use crate::{Mode, PdfCraftApp};

/// The modes the strip offers. Read is a View command, not a tab.
const MODES: [(Mode, &str); 4] = [(Mode::AllTools, "All tools"), (Mode::Edit, "Edit"), (Mode::Convert, "Convert"), (Mode::Sign, "E-Sign")];

/// The mode labels, keyed by position.
struct ModeTabs;

impl DisplayOrder<usize> for ModeTabs {
    fn len(&self) -> usize {
        MODES.len()
    }

    fn key(&self, at: usize) -> usize {
        at
    }

    fn index_of(&self, key: &usize) -> Option<usize> {
        (*key < MODES.len()).then_some(*key)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        MODES.get(at).map(|(_, label)| Cow::Borrowed(tl!(*label)))
    }
}

impl ItemSource<usize> for ModeTabs {}

fn mode_tab(label: &'static str) -> Tab<'static> {
    Tab::new(tl!(label)).kind(TabKind::Text).text_role(craft::theme::TypeRole::Label)
}

/// Draw the menus, the mode strip and the buttons after it, then the command palette over them.
pub(super) fn show(app: &mut PdfCraftApp, ui: &mut egui::Ui) {
    let hidden = app.hidden_interface();
    let menus = app.native_menu.is_none() && !hidden.menubar;
    Row::new().fill().show(ui, |ui, _| {
        if menus {
            // The mode bar insets its controls by the control pad. Give the menu titles the same inset.
            Row::new().pad(Pad::Control).show(ui, |ui, _| app.menu_bar_ui(ui));
        }
        // Keep every workspace name visible before giving room to the wide search opener. Both the
        // translated labels and the preferred field width change with the theme's text size.
        let search = || CommandSearch::new("view.palette", tl!("Find tools and commands"));
        let env = Env::of(ui);
        let mode_width: f32 = MODES.iter().map(|(_, label)| mode_tab(label).measure_in(ui, Proposal::Ideal).x).sum();
        let button_width = IconButton::command(IconId::new("save"), "file.save").measure_in(ui, Proposal::Ideal).x;
        let header = crate::side_panels::top_editing_layout(app) && !hidden.window_ui && app.active_ids().is_some();
        let fields = header && !app.rail_controls_top;
        let gap = env.tokens.space.gap.row;
        let frame = 2.0 * env.tokens.space.pad.control + env.tokens.space.gap.stack;
        let mut required = frame + mode_width + button_width; // mode strip and compact search
        if header {
            required += 2.0 * (button_width + gap); // assistant and side panels
        }
        if fields {
            required += super::view_rail::header_field_width(ui) + 2.0 * gap;
        }
        let width = ui.available_width();
        let compact_modes = header && width < required;
        let document_buttons = if header { width >= required + 3.0 * (button_width + gap) } else { width >= 200.0 };
        let trailing_docs = if document_buttons { 3.0 * (button_width + gap) } else { 0.0 };
        let compact_search = width < required - button_width + search().measure_in(ui, Proposal::Ideal).x + trailing_docs;
        // A tab shows its tools panel. With the panel closed, no tab is selected, so the
        // framework can select the same workspace again by pointer, keyboard, or accessibility.
        let shown = MODES.iter().position(|(mode, _)| app.left_open() && *mode == app.mode);
        let mut chosen = None;
        Bar::new(tl!("Modes"), BarKind::Tool)
            .trailing(|ui, _| {
                if hidden.toolbar {
                    return;
                }
                if fields {
                    super::view_rail::show_header_fields(app, ui);
                }
                if header {
                    panel_buttons(app, ui);
                }
                if compact_search {
                    IconButton::command(IconId::new("search"), "view.palette").label(tl!("Find tools and commands")).show(ui);
                } else {
                    search().show(ui);
                }
                // Production puts the search first and the document buttons at the right edge.
                if document_buttons {
                    IconButton::command(IconId::new("info"), "file.properties").show(ui);
                    IconButton::command(IconId::new("save"), "file.save").show(ui);
                    IconButton::command(IconId::new("printer"), "print.dialog").show(ui);
                }
            })
            .show(ui, |ui, _| {
                if hidden.toolbar {
                    return;
                }
                if compact_modes {
                    let button = IconButton::new(IconId::new("layout_grid")).label(tl!("Modes")).popup(PopupKind::Menu).show(ui);
                    Menu::new(tl!("Modes")).opened_by(&button.response, Trigger::Press).show(ui, |ui, _| {
                        for (mode, label) in MODES {
                            if MenuItem::new(tl!(label)).show(ui).ran {
                                chosen = Some(mode);
                            }
                        }
                    });
                    return;
                }
                // The bar lays its parts out along an unbounded row, so the strip takes its natural length (16.3).
                let strip = TabStrip::new(tl!("Modes")).kind(TabKind::Text).natural_height(true);
                let strip = match shown {
                    Some(at) => strip.shown(at),
                    None => strip,
                };
                let out = strip.show_items(ui, &ModeTabs, &mut |key, _| mode_tab(MODES[*key % MODES.len()].1));
                for event in out.response.events {
                    if let CollectionEvent::Selection(SelectionChange::Set(keys)) = event
                        && let Some((mode, _)) = keys.last().and_then(|at| MODES.get(*at))
                    {
                        chosen = Some(*mode);
                    }
                }
            });
        if let Some(mode) = chosen {
            app.switch_mode(ui.ctx(), mode, true);
        }
    });
    if app.palette_open {
        let ctx = ui.ctx().clone();
        let entries = palette_entries(app, &ctx);
        CommandPalette::new(tl!("Find tools and commands"), &entries, Bind::bound(&mut app.palette_open)).show(ui);
    }
}

/// The assistant opens beside the page. Less frequent panels share one menu in the header.
fn panel_buttons(_app: &PdfCraftApp, ui: &mut egui::Ui) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let opened = _app.right() == Some(crate::RightPanel::ReadingChat);
        let action = if opened { CommandRef::new("view.side_panel") } else { crate::menus::panel_command("reading_chat") };
        IconButton::command(IconId::new("sparkles"), action).label(tl!("Reading assistant")).selected(opened).show(ui);
    }
    let button = IconButton::new(IconId::new("panel-right")).label(tl!("Side panels")).popup(PopupKind::Menu).show(ui);
    Menu::new(tl!("Side panels")).opened_by(&button.response, Trigger::Press).show(ui, |ui, _| {
        for (_, name, label) in crate::menus::PANELS {
            MenuItem::command(crate::menus::panel_command(name)).label(tl!(*label)).show(ui);
        }
    });
}

/// What the palette searches: the menus' commands, each ready tool group, and the catalogue items
/// that are not commands of their own.
fn palette_entries(app: &PdfCraftApp, ctx: &egui::Context) -> Vec<HelpEntry> {
    let mut entries = app.menu_bar(ctx).help_entries(crate::menus::shell_target(ctx), &crate::menus::layout_options());
    for group in TOOL_GROUPS {
        if group.availability == Availability::Ready {
            let select = CommandRef::with_params("tool.group", serde_json::json!({ "group": group.id }));
            entries.push(HelpEntry::new(select, tl!(group.label)).with_path([tl!("Tool")]));
        }
        for section in group.sections {
            for item in section.items {
                if item.availability == Availability::Ready && pdfcraft_engine::commands::command(item.command).is_none() {
                    entries.push(HelpEntry::new(item.command, tl!(item.label)).with_path([tl!(group.label)]));
                }
            }
        }
    }
    entries
}
