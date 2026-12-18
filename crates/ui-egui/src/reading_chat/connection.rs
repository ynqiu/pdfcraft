//! The destination of one request, captured when the reader presses Send.
use craft::ui::contract::{Bind, Props as _, Show as _, Sizing};
use craft::ui::text::TextField;

use super::remote_models::RemoteModels;
use super::{compatible, ollama, settings_form};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Service {
    #[default]
    Local,
    Compatible,
    Codex,
    ClaudeCode,
    OpenCode,
}

#[derive(Clone)]
pub(super) struct Connection {
    pub(super) url: String,
    pub(super) model: String,
    pub(super) key: zeroize::Zeroizing<String>,
    pub(super) key_edited: bool,
    key_field_epoch: u64,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            url: super::model_settings::DEFAULT_BASE_URL.to_owned(),
            model: String::new(),
            key: Default::default(),
            key_edited: false,
            key_field_epoch: 0,
        }
    }
}

pub(super) struct SettingsEdits {
    pub(super) credentials_changed: bool,
    pub(super) picked_model: bool,
}

impl Connection {
    pub(super) fn replace_key(&mut self, key: zeroize::Zeroizing<String>) {
        self.key = key;
        self.key_edited = false;
        self.key_field_epoch = self.key_field_epoch.wrapping_add(1);
    }

    pub(super) fn settings(&mut self, ui: &mut egui::Ui, models: &mut RemoteModels, credentials_ready: bool) -> SettingsEdits {
        let mut changed = setting(ui, tl!("Base URL"), "https://api.example.com/v1", &mut self.url, 2048, None);
        if changed {
            // The new destination receives a fresh password editor, including its undo history.
            self.replace_key(Default::default());
        }
        let key_changed = setting(ui, tl!("API key (optional)"), tl!("Paste an API key"), &mut self.key, 4096, Some(self.key_field_epoch));
        self.key_edited |= key_changed;
        changed |= key_changed;
        if changed {
            // Drop the receiver as well as the visible list. A late reply belongs to the old credentials.
            *models = RemoteModels::default();
        }
        let picked = ui.add_enabled_ui(credentials_ready || changed, |ui| models.show(ui, &self.url, &self.key, &mut self.model)).inner;
        settings_form::detail(ui, |ui| {
            ui.collapsing(tl!("Enter a model ID manually"), |ui| {
                setting(ui, tl!("Model ID"), tl!("Enter the provider’s model ID"), &mut self.model, 256, None);
            });
            settings_form::hint(
                ui,
                tl!(
                    "Choosing a model or clicking Done saves this connection. On macOS the API key is stored in Keychain. To remove it, clear the key and click Done."
                ),
            );
        });
        SettingsEdits { credentials_changed: changed, picked_model: picked }
    }

    pub(super) fn model(&self) -> &str {
        self.model.trim()
    }

    pub(super) fn host(&self) -> Result<String, String> {
        compatible::destination_host(self.url.trim())
    }

    pub(super) fn has_model(&self) -> bool {
        !self.model.trim().is_empty()
    }

    pub(super) fn chat(&self, messages: &[ollama::Message], images: &[&[u8]], effort: Option<&str>) -> Result<String, String> {
        compatible::chat(self.url.trim(), self.key.trim(), self.model.trim(), messages, images, effort)
    }
}

/// A framework text stop owns paste from the keyboard and Edit menu while it has focus.
pub(super) fn setting(ui: &mut egui::Ui, label: &str, hint: &str, value: &mut String, limit: usize, password_epoch: Option<u64>) -> bool {
    let mut field = TextField::new(label.to_owned(), Bind::given(value.clone()))
        .id_salt(("reading-connection", label, password_epoch))
        .sizing(Sizing::FillWidth)
        .placeholder(hint.to_owned())
        .limit(limit);
    if password_epoch.is_some() {
        field = field.masked();
    }
    let output = settings_form::field(ui, label, |ui| field.show(ui));
    if let Some(next) = output.events.landed()
        && next != value
    {
        value.clone_from(next);
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use craft::ui::runtime::commands::{self, FireSource};
    use craft::ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[test]
    fn picking_an_installed_model_restores_the_compact_header() {
        use crate::reading_chat::{Models, ReadingChat};

        let names = vec!["first-model".to_owned(), "second-model".to_owned()];
        let models = Models { selected: names[0].clone(), names, asked: true, ..Default::default() };
        let chat = Rc::new(RefCell::new(ReadingChat { models, ..Default::default() }));
        let data = Rc::clone(&chat);
        let mut ui = Fixture::new(move |ui| {
            let mut reading = data.borrow_mut();
            reading.connection_header(ui);
            if reading.settings_open {
                reading.connection_ui(ui);
            }
        });
        ui.settle();
        assert!(ui.by_label("Local model").is_none());
        ui.click(&ui.by_label("Model settings").unwrap());
        ui.click(&ui.by_label("Local model").unwrap());
        ui.click(&ui.by_label("second-model").unwrap());
        assert_eq!(chat.borrow().models.selected, "second-model");
        assert!(chat.borrow().models.user_selected);
        assert!(!chat.borrow().settings_open);
        assert!(ui.by_label("Model settings").is_some());
    }

    #[test]
    fn focused_connection_fields_accept_paste_and_keep_credentials_private() {
        let connection = Rc::new(RefCell::new(Connection::default()));
        let changes = Rc::new(Cell::new(0));
        let (data, count) = (Rc::clone(&connection), Rc::clone(&changes));
        let mut models = RemoteModels::default();
        let mut ui = Fixture::new(move |ui| {
            if data.borrow_mut().settings(ui, &mut models, true).credentials_changed {
                count.set(count.get() + 1);
            }
        });
        ui.settle();

        let url = ui.by_label("Base URL").unwrap();
        ui.click(&url);
        ui.key(egui::Key::A, egui::Modifiers::COMMAND);
        ui.frame_through(vec![egui::Event::Paste("https://one.example/v1".into())]);
        assert_eq!(connection.borrow().url, "https://one.example/v1");
        assert_eq!(changes.get(), 1);

        assert!(ui.by_label("Model ID").is_none());
        ui.click(&ui.by_label("Enter a model ID manually").unwrap());
        ui.settle();
        let model = ui.by_label("Model ID").unwrap();
        ui.click(&model);
        assert!(commands::fire(ui.ctx(), "edit.paste", FireSource::Menu));
        ui.frame_through(vec![egui::Event::Paste("example-model".into())]);
        assert_eq!(connection.borrow().model, "example-model");

        let key = ui.by_label("API key (optional)").unwrap();
        ui.click(&key);
        ui.frame_through(vec![egui::Event::Paste("example-only".into())]);
        assert!(connection.borrow().key.as_str() == "example-only");
        assert_eq!(ui.tree().value_of(key.node), None);
        assert_eq!(changes.get(), 2);

        ui.click(&url);
        ui.key(egui::Key::A, egui::Modifiers::COMMAND);
        ui.frame_through(vec![egui::Event::Paste("https://two.example/v1".into())]);
        assert!(connection.borrow().key.is_empty());
        assert_eq!(changes.get(), 3);
        let new_key = ui.by_label("API key (optional)").unwrap();
        assert_ne!(key.node, new_key.node);
    }
}
