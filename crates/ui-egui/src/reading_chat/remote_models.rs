//! The optional provider model list. A request starts only when the reader asks for the list.
use std::sync::mpsc::Receiver;

use craft::ui::buttons::Button;
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft::ui::text::TextField;

use super::{Reply, background, compatible, poll};

#[derive(Default)]
pub(super) struct RemoteModels {
    state: State,
    filter: String,
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    Loading(Receiver<Reply<Vec<String>>>),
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

    /// A deliberate visit to the provider's tab fetches its catalog once per connection.
    /// This view keeps the list open independently of the connection editor's disclosure.
    pub(super) fn picker(&mut self, ui: &mut egui::Ui, base: &str, key: &str, fetch: bool, selected: &mut String) -> bool {
        self.update();
        if matches!(self.state, State::Idle) && fetch && compatible::destination_host(base).is_ok() {
            self.fetch(ui.ctx(), base, key);
        }
        match &self.state {
            State::Loading(_) => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tl!("Fetching models…"));
                });
                return false;
            }
            State::Ready { ids, .. } if !ids.is_empty() => {
                if model_choices(ui, ids, &mut self.filter, selected) {
                    self.filter.clear();
                    return true;
                }
            }
            State::Ready { .. } => {
                ui.weak(tl!("No models listed. Enter a model ID in Model settings."));
            }
            State::Failed(error) => {
                ui.add(egui::Label::new(error.as_str()).wrap());
            }
            State::Idle => {}
        }
        let refresh = match &self.state {
            State::Idle => tl!("Fetch available models"),
            State::Failed(_) => tl!("Retry fetching models"),
            _ => tl!("Refresh available models"),
        };
        if ui.add_enabled(compatible::destination_host(base).is_ok(), egui::Button::new(refresh)).clicked() {
            self.fetch(ui.ctx(), base, key);
        }
        false
    }

    pub(super) fn listed(&self, model: &str) -> bool {
        matches!(&self.state, State::Ready { ids, .. } if ids.iter().any(|id| id == model))
    }

    fn update(&mut self) {
        if let State::Loading(recv) = &self.state
            && let Some(result) = poll(recv)
        {
            self.state = match result {
                Ok(ids) => State::Ready { ids, expanded: true },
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
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::mpsc;

    #[test]
    fn search_selects_from_a_large_list_and_preserves_manual_entry() {
        let model = Rc::new(RefCell::new(String::from("manual")));
        let chosen = Rc::clone(&model);
        let ids: Vec<String> = (0..150).map(|n| format!("provider/model-{n:03}")).collect();
        let mut listing = RemoteModels { state: State::Ready { ids, expanded: true }, filter: String::new() };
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
    fn choosing_a_remote_model_closes_settings_and_reopening_keeps_it() {
        use crate::reading_chat::ReadingChat;
        use crate::reading_chat::connection::Service;

        let chat = Rc::new(RefCell::new(ReadingChat {
            service: Service::Compatible,
            settings_open: true,
            remote_models: RemoteModels { state: State::Ready { ids: vec!["example-model".into()], expanded: true }, filter: String::new() },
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
        let remote = Rc::new(RefCell::new(RemoteModels { state: State::Loading(rx), filter: "old".into() }));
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
        assert!(tx.send(Ok(vec!["from-old-account".into()])).is_err());
    }
}
