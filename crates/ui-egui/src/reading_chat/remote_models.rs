//! The optional provider model list. A request starts only when the reader asks for the list.
use std::sync::mpsc::Receiver;

use craft::behavior::IconId;
use craft::theme::ControlSize;
use craft::ui::buttons::{Button, IconButton};
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft::ui::runtime::env::Env;
use craft::ui::text::TextField;

use super::{Reply, background, compatible, picker_rows, poll};

#[derive(Default)]
pub(super) struct RemoteModels {
    state: State,
    filter: String,
    pub(super) efforts: std::collections::BTreeMap<String, Vec<String>>,
    picker_filter: String,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Loading(Receiver<Reply<compatible::Catalog>>),
    Ready {
        ids: Vec<String>,
        expanded: bool,
    },
    Failed(String),
}

impl RemoteModels {
    fn fetch(&mut self, ctx: &egui::Context, base: &str, key: &str) {
        let (base, key) = (base.to_owned(), key.to_owned());
        self.state = match background(ctx, move || compatible::list_models(&base, &key)) {
            Ok(recv) => State::Loading(recv),
            Err(error) => State::Failed(error),
        };
    }

    /// Opening the provider group fetches its catalog once per connection. A saved ID stays
    /// available even for providers that do not expose a catalog.
    pub(super) fn picker(
        &mut self,
        ui: &mut egui::Ui,
        base: &str,
        key: &str,
        fetch: bool,
        configured_model: &str,
        service_selected: bool,
    ) -> Option<String> {
        self.update();
        let valid = compatible::destination_host(base).is_ok();
        if fetch {
            self.picker_filter.clear();
            if valid && matches!(self.state, State::Idle) {
                self.fetch(ui.ctx(), base, key);
            }
        }
        let refresh = match self.state {
            State::Idle => tl!("Fetch available models"),
            State::Failed(_) => tl!("Retry fetching models"),
            _ => tl!("Refresh available models"),
        };
        if picker_controls(ui, &mut self.picker_filter, refresh, valid && !matches!(self.state, State::Loading(_))) {
            self.fetch(ui.ctx(), base, key);
        }
        let ids = match &self.state {
            State::Ready { ids, .. } => ids.as_slice(),
            _ => &[],
        };
        let manual = (valid && !configured_model.is_empty() && !ids.iter().any(|id| id == configured_model)).then_some(configured_model);
        let query = self.picker_filter.trim().to_lowercase();
        let models: Vec<_> =
            manual.into_iter().chain(ids.iter().map(String::as_str)).filter(|id| query.is_empty() || id.to_lowercase().contains(&query)).collect();
        if !models.is_empty() {
            let selected = service_selected.then_some(configured_model);
            if let Some(chosen) = picker_choices(ui, &models, selected) {
                self.picker_filter.clear();
                return Some(chosen);
            }
        }
        match &self.state {
            State::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.weak(tl!("Fetching models…"));
                });
            }
            State::Failed(error) => {
                ui.add(egui::Label::new(error.as_str()).wrap());
            }
            State::Idle if models.is_empty() && query.is_empty() => {
                ui.weak(tl!("Connect a provider in Model settings."));
            }
            State::Ready { ids, .. } if ids.is_empty() && manual.is_none() => {
                ui.weak(tl!("No models listed. Enter a model ID in Model settings."));
            }
            _ if !query.is_empty() && models.is_empty() => {
                ui.weak(tl!("No models match this search."));
            }
            _ => {}
        }
        None
    }

    fn update(&mut self) {
        if let State::Loading(recv) = &self.state
            && let Some(result) = poll(recv)
        {
            self.state = match result {
                Ok(catalog) => {
                    self.efforts = catalog.efforts;
                    State::Ready { ids: catalog.ids, expanded: true }
                }
                Err(error) => State::Failed(error),
            };
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, base: &str, key: &str, selected: &mut String) -> bool {
        self.update();
        if let State::Ready { expanded: expanded @ false, .. } = &mut self.state {
            if Button::new(tl!("Choose another model")).show(ui).clicked() {
                *expanded = true;
            }
            return false;
        }
        let action = match self.state {
            State::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tl!("Fetching models…"));
                });
                return false;
            }
            State::Idle => tl!("Fetch available models"),
            State::Failed(_) => tl!("Retry fetching models"),
            State::Ready { .. } => tl!("Refresh available models"),
        };
        if Button::new(action).enabled(compatible::destination_host(base).is_ok()).show(ui).clicked() {
            self.fetch(ui.ctx(), base, key);
            return false;
        }
        match &mut self.state {
            State::Failed(error) => {
                ui.label(error.as_str());
                ui.weak(tl!("You can still enter a model ID above."));
            }
            State::Ready { ids, .. } if ids.is_empty() => {
                ui.weak(tl!("This service listed no models. Enter a model ID above."));
            }
            State::Ready { ids, expanded } if model_choices(ui, ids, &mut self.filter, selected) => {
                *expanded = false;
                self.filter.clear();
                return true;
            }
            _ => {}
        }
        false
    }
}

fn picker_controls(ui: &mut egui::Ui, filter: &mut String, refresh: &str, enabled: bool) -> bool {
    let side = Env::of(ui).tokens.size.control.sm.max(24.0);
    ui.horizontal(|ui| {
        let field_width = (ui.available_width() - side - ui.spacing().item_spacing.x).max(0.0);
        ui.allocate_ui_with_layout(egui::vec2(field_width, side), egui::Layout::top_down(egui::Align::Min), |ui| {
            TextField::search(tl!("Search models"), Bind::bound(filter))
                .id_salt("picker-model-filter")
                .placeholder(tl!("Search models"))
                .sizing(Sizing::FillWidth)
                .size(ControlSize::Sm)
                .limit(256)
                .show(ui);
        });
        IconButton::new(IconId::new("refresh"))
            .size(ControlSize::Sm)
            .label(refresh.to_owned())
            .tooltip(refresh.to_owned())
            .enabled(enabled)
            .show(ui)
            .clicked()
    })
    .inner
}

fn picker_choices(ui: &mut egui::Ui, models: &[&str], selected: Option<&str>) -> Option<String> {
    let scroll = picker_rows::catalog_scroll(ui, "picker-remote-models");
    let mut picked = None;
    if models.len() <= 32 {
        scroll.show(ui, |ui| {
            for &id in models {
                if picker_rows::model(ui, id, selected == Some(id)).clicked() {
                    picked = Some(id.to_owned());
                }
            }
        });
    } else {
        // Large provider catalogs stay virtualized. Filtering down to a few models also
        // restores wrapping for long, similar names even in a narrow popover.
        let height = picker_rows::single_line_height(ui);
        scroll.show_rows(ui, height, models.len(), |ui, range| {
            for &id in &models[range] {
                if picker_rows::model_single_line(ui, id, selected == Some(id)).clicked() {
                    picked = Some(id.to_owned());
                }
            }
        });
    }
    picked
}

fn model_choices(ui: &mut egui::Ui, ids: &[String], filter: &mut String, selected: &mut String) -> bool {
    TextField::new(tl!("Search models"), Bind::bound(filter))
        .id_salt("reading-model-filter")
        .placeholder(tl!("Search models"))
        .sizing(Sizing::FillWidth)
        .limit(256)
        .show(ui);
    let query = filter.trim().to_lowercase();
    let matches: Vec<_> = ids.iter().filter(|id| query.is_empty() || id.to_lowercase().contains(&query)).collect();
    if matches.is_empty() {
        ui.weak(tl!("No models match this search."));
        return false;
    }
    let mut picked = false;
    let height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical().id_salt("reading-available-models").max_height(height * 4.5).show_rows(ui, height, matches.len(), |ui, range| {
        for id in &matches[range] {
            let active = selected == *id;
            let label = if active { format!("✓  {id}") } else { (*id).clone() };
            let item = egui::Button::selectable(active, label).truncate();
            if ui.add_sized([ui.available_width(), height], item).accessible_name(id.as_str()).on_hover_text(id.as_str()).clicked() {
                selected.clone_from(id);
                picked = true;
            }
        }
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reading_chat::connection::Connection;
    use craft::ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::mpsc;

    #[test]
    fn search_selects_from_a_large_list_and_preserves_manual_entry() {
        let model = Rc::new(RefCell::new(String::from("manual")));
        let chosen = Rc::clone(&model);
        let ids: Vec<String> = (0..150).map(|n| format!("provider/model-{n:03}")).collect();
        let mut listing = RemoteModels { state: State::Ready { ids, expanded: true }, ..Default::default() };
        let mut ui = Fixture::new(move |ui| {
            listing.show(ui, "https://example.org/v1", "", &mut chosen.borrow_mut());
        });
        ui.settle();
        assert!(ui.by_label("provider/model-142").is_none(), "distant rows are virtualized");
        let search = ui.by_label("Search models").unwrap();
        ui.click(&search);
        ui.frame_through(vec![egui::Event::Paste("MODEL-142".into())]);
        assert_eq!(&*model.borrow(), "manual");
        let row = ui.by_label("provider/model-142").unwrap();
        ui.click(&row);
        assert_eq!(&*model.borrow(), "provider/model-142");
        assert!(ui.by_label("Search models").is_none());
        let reopen = ui.by_label("Choose another model").unwrap();
        ui.click(&reopen);
        assert!(ui.by_label("Search models").is_some());
    }

    #[test]
    fn picker_search_includes_the_manual_model_and_keeps_refresh_beside_the_field() {
        let chosen = Rc::new(RefCell::new(None));
        let answer = Rc::clone(&chosen);
        let bounds = Rc::new(Cell::new(egui::Rect::NOTHING));
        let frame_bounds = Rc::clone(&bounds);
        let mut listing = RemoteModels {
            state: State::Ready { ids: (0..150).map(|i| format!("provider/model-{i:03}")).collect(), expanded: false },
            ..Default::default()
        };
        let mut ui = Fixture::new(move |ui| {
            // Before a catalog arrives, an anchored popup may only have had room for a spinner.
            let frame = ui.allocate_ui_with_layout(egui::vec2(300.0, 10.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                if let Some(id) = listing.picker(ui, "https://example.invalid/v1", "", false, "manual-model", false) {
                    *answer.borrow_mut() = Some(id);
                }
            });
            frame_bounds.set(frame.response.rect);
        });
        ui.settle();
        let manual = ui.by_label("manual-model").unwrap();
        let search = ui.by_label("Search models").unwrap();
        let refresh = ui.by_label("Refresh available models").unwrap();
        assert!(search.rect.right() <= refresh.rect.left() && refresh.rect.y_range().contains(search.rect.center().y));
        assert!(manual.rect.top() >= search.rect.bottom());
        assert!(ui.by_label("provider/model-142").is_none());
        let list_bounds = bounds.get();
        assert!(ui.by_label("provider/model-004").is_some_and(|row| list_bounds.contains_rect(row.rect)));
        ui.click(&search);
        ui.frame_through(vec![egui::Event::Paste("MODEL-142".into())]);
        assert!(ui.by_label("manual-model").is_none());
        assert!(bounds.get().height() < list_bounds.height(), "a single matching row shrinks the popup");
        ui.click(&ui.by_label("provider/model-142").unwrap());
        assert_eq!(chosen.borrow().as_deref(), Some("provider/model-142"));
    }

    #[test]
    fn choosing_a_remote_model_closes_settings_and_reopening_keeps_it() {
        use crate::reading_chat::ReadingChat;
        use crate::reading_chat::connection::Service;

        let chat = Rc::new(RefCell::new(ReadingChat {
            service: Service::Compatible,
            settings_open: true,
            remote_models: RemoteModels { state: State::Ready { ids: vec!["example-model".into()], expanded: true }, ..Default::default() },
            ..Default::default()
        }));
        let data = Rc::clone(&chat);
        let mut ui = Fixture::new(move |ui| data.borrow_mut().connection_ui(ui));
        ui.settle();
        let key = ui.by_label("API key (optional)").unwrap();
        assert_eq!(ui.tree().value_of(key.node), None);
        let row = ui.by_label("example-model").unwrap();
        ui.click(&row);
        assert!(!chat.borrow().settings_open);
        assert_eq!(chat.borrow().remote.model(), "example-model");
        assert!(ui.by_label("API key (optional)").is_none());
        ui.click(&ui.by_label("Model settings").unwrap());
        assert!(ui.by_label("Choose another model").is_some());
        assert!(ui.by_label("Model ID").is_some());
    }

    #[test]
    fn changing_credentials_discards_an_in_flight_list() {
        let (tx, rx) = mpsc::channel();
        let remote = Rc::new(RefCell::new(RemoteModels {
            state: State::Loading(rx),
            filter: "old".into(),
            efforts: [("shared-model-id".into(), vec!["high".into()])].into(),
            ..Default::default()
        }));
        let ui_models = Rc::clone(&remote);
        let mut connection = Connection::default();
        let mut ui = Fixture::new(move |ui| {
            connection.settings(ui, &mut ui_models.borrow_mut());
        });
        ui.settle();
        let key = ui.by_label("API key (optional)").unwrap();
        ui.click(&key);
        ui.frame_through(vec![egui::Event::Paste("example-only".into())]);
        assert!(matches!(remote.borrow().state, State::Idle));
        assert!(remote.borrow().filter.is_empty());
        assert!(remote.borrow().efforts.is_empty(), "another account can publish different levels for the same model");
        assert!(tx.send(Ok(compatible::Catalog { ids: vec!["from-old-account".into()], ..Default::default() })).is_err());
    }
}
