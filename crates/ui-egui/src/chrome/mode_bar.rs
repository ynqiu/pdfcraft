//! The top slot: the menus, the mode strip, the document buttons and the command search.

use std::borrow::Cow;

use craft::behavior::{DisplayOrder, IconId, ItemSource, Proposal, SelectionChange};
use craft::keymap::CommandRef;
use craft::ui::bars::{Bar, BarKind};
use craft::ui::buttons::{CommandSearch, IconButton};
use craft::ui::contract::{Bind, CollectionEvent, Pad, PopupKind, Props as _, Show as _, ShowCollection as _, ShowContainer as _, Trigger};
use craft::ui::docking::{DockGrid, DockSizes};
use craft::ui::layout_components::Row;
use craft::ui::menu::{HelpEntry, Menu, MenuItem};
use craft::ui::patterns::panels::CommandPalette;
use craft::ui::popover::Popover;
use craft::ui::rails::ToolDropped;
use craft::ui::runtime::env::{Env, in_room};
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
        let search_button = || IconButton::command(IconId::new("search"), "view.palette").label(tl!("Find tools and commands"));
        let button_width = search_button().measure_in(ui, Proposal::Ideal).x;
        let header = crate::side_panels::top_editing_layout(app) && !hidden.window_ui && app.active_ids().is_some();
        let fields = header && !app.rail_controls_top;
        let gap = env.tokens.space.gap.row;
        let pad = env.tokens.space.pad.control;
        let room = ui.available_rect_before_wrap();
        let tools = crate::side_panels::header_toolbar(app);
        let tools_width = if tools { DockGrid::rail(crate::hotbar::rail_cells(app)).resolved(&DockSizes::of_scope(ui)).width(u16::MAX) } else { 0.0 };
        let view_width = if fields { super::view_rail::header_field_width(ui) + button_width + 3.0 * gap } else { 0.0 };
        // The end region contains search, panel controls and the toolbar editor.
        let panel_count = if header { 1 + usize::from(cfg!(not(target_arch = "wasm32"))) } else { 0 };
        let end_buttons = (panel_count + usize::from(tools)) as f32 * (button_width + gap);
        let frame = 2.0 * pad + env.tokens.space.gap.stack;
        let compact_min = frame + mode_width + view_width + end_buttons + button_width;
        let fold_tools = tools && room.width() < compact_min + tools_width + gap;
        let group_width = if fold_tools { button_width } else { tools_width };
        let required = compact_min + if tools { group_width + gap } else { 0.0 };
        let compact_modes = (header || tools) && room.width() < required;
        let wide_search = search().measure_in(ui, Proposal::Ideal).x;
        let compact_search = room.width() < required - button_width + wide_search;
        let search_width = if compact_search { button_width } else { wide_search };

        // The end region is anchored to the window edge. Leave enough space between tools and
        // search to put the tools' midpoint at the window center without covering the mode tabs.
        let end_width = search_width + end_buttons;
        let spare = (room.width() - required + if compact_modes { mode_width - button_width } else { 0.0 } + button_width - search_width).max(0.0);
        let center = ui.ctx().content_rect().center().x;
        let to_end = if ui.layout().prefer_right_to_left() { center - room.left() } else { room.right() - center };
        let after_tools = (to_end - pad - end_width - gap - group_width * 0.5).clamp(0.0, spare);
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
                    super::view_rail::show_header_controls(app, ui);
                }
                let dropped = if tools {
                    let dropped = editing_tools(app, ui, tools_width, fold_tools);
                    ui.add_space(after_tools);
                    dropped
                } else {
                    None
                };
                if compact_search {
                    search_button().show(ui);
                } else {
                    search().show(ui);
                }
                if header {
                    panel_buttons(app, ui);
                }
                if tools {
                    crate::hotbar::show_header_editor(app, ui, dropped);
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

/// When the editing tools do not fit inline, their opener reveals the same tools in a popover.
fn editing_tools(app: &mut PdfCraftApp, ui: &mut egui::Ui, width: f32, folded: bool) -> Option<ToolDropped> {
    if folded {
        let label = tl!("Toolbar");
        let id = ui.scope_id().with("header-tools-popover");
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let opener = IconButton::new(IconId::new("pencil")).label(label).popup(PopupKind::Dialog).expanded(open).show(ui);
        if opener.clicked() {
            open = !open;
        }
        let margin = Env::of(ui).tokens.space.pad.control;
        let body_width = width.min((ui.ctx().content_rect().width() - 4.0 * margin).max(0.0));
        let mut dropped = None;
        Popover::new(label.to_owned(), Bind::bound(&mut open)).opened_by(&opener.response).show(ui, |ui, _| {
            // Use the same grid width on the popup's measuring and painting passes: otherwise
            // a last slot can wrap after the popup has already measured a single row.
            ui.set_width(body_width);
            dropped = crate::hotbar::show_header_rail(app, ui);
        });
        ui.data_mut(|d| d.insert_temp(id, open));
        dropped
    } else {
        let tokens = &Env::of(ui).tokens;
        let (slot, _) = ui.allocate_exact_size(egui::vec2(width, tokens.size.control.md), egui::Sense::hover());
        // The dock rail has its own vertical padding. Center its buttons on the mode row
        // without letting that padding enlarge the bar and push the controls under the page.
        let rail_size = egui::vec2(width, tokens.size.rail.button + 2.0 * tokens.space.pad.control);
        let bounds = egui::Rect::from_center_size(slot.center(), rail_size);
        let mut rail = ui.new_child(egui::UiBuilder::new().max_rect(bounds));
        let extra = (tokens.size.rail.button - slot.height()).max(0.0) * 0.5;
        rail.set_clip_rect(ui.clip_rect().expand2(egui::vec2(0.0, extra)).intersect(bounds));
        in_room(&mut rail, bounds, |ui| crate::hotbar::show_header_rail(app, ui))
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
