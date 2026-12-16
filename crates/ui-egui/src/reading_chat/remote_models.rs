//! The optional provider model list. A request starts only when the reader asks for the list.
use std::sync::mpsc::Receiver;

use craft::behavior::IconId;
use craft::theme::ControlSize;
use craft::ui::buttons::IconButton;
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft::ui::runtime::env::Env;
use craft::ui::text::TextField;

use super::{Reply, background, compatible, picker_rows, poll};

#[derive(Default)]
pub(super) struct RemoteModels {
    state: State,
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
            State::Ready { ids } => ids.as_slice(),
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
            State::Ready { ids } if ids.is_empty() && manual.is_none() => {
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
                    State::Ready { ids: catalog.ids }
                }
                Err(error) => State::Failed(error),
            };
        }
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, base: &str, key: &str, selected: &mut String) -> bool {
        let label = tl!("API model");
        ui.label(label);
        let current = selected.trim();
        let text = if current.is_empty() { tl!("Choose model") } else { current };
        let mut picked = None;
        let trigger = picker_rows::settings_dropdown(ui, label, text.to_owned(), |ui| {
            // Sizing an unopened or newly opened menu must never start a provider request.
            let fetch = matches!(self.state, State::Idle) && !ui.is_sizing_pass() && !craft::ui::runtime::measure::active(ui.ctx());
            picked = self.picker(ui, base, key, fetch, current, true);
            if picked.is_some() {
                ui.close();
            }
        });
        if trigger.clicked() {
            self.picker_filter.clear();
        }
        if let Some(model) = picked {
            *selected = model;
            trigger.request_focus();
            return true;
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
        let (tx, rx) = mpsc::channel();
        let mut listing = RemoteModels { state: State::Loading(rx), ..Default::default() };
        let mut ui = Fixture::new(move |ui| {
            listing.show(ui, "https://example.org/v1", "", &mut chosen.borrow_mut());
        });
        ui.settle();
        assert!(ui.by_label("Search models").is_none(), "the closed settings picker takes only one row");
        ui.click(&ui.by_label("API model").unwrap());
        ui.settle();
        assert!(ui.by_label("manual").is_some(), "the current ID is available even when the provider omitted it");
        tx.send(Ok(compatible::Catalog { ids, ..Default::default() })).unwrap();
        ui.settle();
        assert!(ui.by_label("provider/model-000").is_some(), "results arrive in the already-open popup");
        assert!(ui.by_label("provider/model-142").is_none(), "distant rows are virtualized");
        let search = ui.by_label("Search models").unwrap();
        ui.click(&search);
        ui.frame_through(vec![egui::Event::Paste("MODEL-142".into())]);
        assert_eq!(&*model.borrow(), "manual");
        let row = ui.by_label("provider/model-142").unwrap();
        ui.click(&row);
        ui.settle();
        assert_eq!(&*model.borrow(), "provider/model-142");
        assert!(ui.by_label("Search models").is_none());
        let reopen = ui.by_label("API model").unwrap();
        assert_eq!(ui.tree().value_of(reopen.node), Some("provider/model-142"));
        ui.key(egui::Key::Enter, egui::Modifiers::NONE);
        ui.settle();
        assert!(ui.by_label("Search models").is_some(), "focus returns to the picker after selection");
        assert!(ui.by_label("provider/model-000").is_some(), "reopening clears the search");
    }

    #[test]
    fn picker_search_includes_the_manual_model_and_keeps_refresh_beside_the_field() {
        let chosen = Rc::new(RefCell::new(None));
        let answer = Rc::clone(&chosen);
        let bounds = Rc::new(Cell::new(egui::Rect::NOTHING));
        let frame_bounds = Rc::clone(&bounds);
        let mut listing =
            RemoteModels { state: State::Ready { ids: (0..150).map(|i| format!("provider/model-{i:03}")).collect() }, ..Default::default() };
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
    fn choosing_a_remote_model_saves_it_while_settings_remain_open() {
        use crate::reading_chat::ReadingChat;
        use crate::reading_chat::connection::Service;
        use crate::reading_chat::model_memory::ModelMemory;
        use crate::reading_chat::model_settings::ModelSettings;

        let profile = tempfile::tempdir().unwrap();
        let chat = Rc::new(RefCell::new(ReadingChat {
            service: Service::Compatible,
            settings_open: true,
            memory: ModelMemory::for_test_profile(profile.path()),
            remote_models: RemoteModels { state: State::Ready { ids: vec!["example-model".into()] }, ..Default::default() },
            ..Default::default()
        }));
        let data = Rc::clone(&chat);
        let mut ui = Fixture::new(move |ui| data.borrow_mut().connection_ui(ui));
        ui.settle();
        let key = ui.by_label("API key (optional)").unwrap();
        assert_eq!(ui.tree().value_of(key.node), None);
        ui.click(&ui.by_label("API model").unwrap());
        ui.settle();
        let row = ui.by_label("example-model").unwrap();
        ui.click(&row);
        ui.settle();
        assert!(chat.borrow().settings_open && ui.by_label("Done").is_some());
        assert!(ui.by_label("Search models").is_none());
        assert_eq!(chat.borrow().remote.model(), "example-model");
        chat.borrow_mut().finish_model_writes();
        assert_eq!(ModelSettings::read_in(profile.path()).unwrap().remote_model, "example-model", "the model is saved before Done");
        ui.click(&ui.by_label("Done").unwrap());
        ui.settle();
        ui.click(&ui.by_label("Model settings").unwrap());
        ui.settle();
        assert_eq!(ui.tree().value_of(ui.by_label("API model").unwrap().node), Some("example-model"));
    }

    #[test]
    fn changing_credentials_discards_an_in_flight_list() {
        let (tx, rx) = mpsc::channel();
        let remote = Rc::new(RefCell::new(RemoteModels {
            state: State::Loading(rx),
            picker_filter: "old".into(),
            efforts: [("shared-model-id".into(), vec!["high".into()])].into(),
            ..Default::default()
        }));
        let ui_models = Rc::clone(&remote);
        let mut connection = Connection::default();
        let mut ui = Fixture::new(move |ui| {
            connection.settings(ui, &mut ui_models.borrow_mut(), true);
        });
        ui.settle();
        let key = ui.by_label("API key (optional)").unwrap();
        ui.click(&key);
        ui.frame_through(vec![egui::Event::Paste("example-only".into())]);
        assert!(matches!(remote.borrow().state, State::Idle));
        assert!(remote.borrow().picker_filter.is_empty());
        assert!(remote.borrow().efforts.is_empty(), "another account can publish different levels for the same model");
        assert!(tx.send(Ok(compatible::Catalog { ids: vec!["from-old-account".into()], ..Default::default() })).is_err());
    }
}
