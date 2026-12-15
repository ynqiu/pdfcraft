//! The destination of one request, captured when the reader presses Send.
use super::{compatible, ollama};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(super) enum Service {
    #[default]
    Local,
    Compatible,
}

#[derive(Clone)]
pub(super) struct Connection {
    url: String,
    model: String,
    key: String,
}

impl Default for Connection {
    fn default() -> Self {
        Self { url: String::from("https://api.openai.com/v1"), model: String::new(), key: String::new() }
    }
}

impl Connection {
    /// Returns true when old conversations must be detached from this destination.
    pub(super) fn settings(&mut self, ui: &mut egui::Ui) -> bool {
        let mut changed = false;
        egui::CollapsingHeader::new(tl!("Connection settings")).default_open(self.model.is_empty()).show(ui, |ui| {
            let url = ui.label(tl!("Base URL"));
            let field = ui.add(egui::TextEdit::singleline(&mut self.url).char_limit(2048).desired_width(f32::INFINITY));
            if field.changed() {
                // A credential belongs to the server for which the reader entered it.
                self.key.clear();
                changed = true;
            }
            field.labelled_by(url.id);
            let model = ui.label(tl!("Model ID"));
            ui.add(egui::TextEdit::singleline(&mut self.model).char_limit(256).desired_width(f32::INFINITY)).labelled_by(model.id);
            let label = ui.label(tl!("API key (optional)"));
            let key = ui.add(
                egui::TextEdit::singleline(&mut self.key)
                    .id_salt(("reading-api-key", &self.url))
                    .char_limit(4096)
                    .password(true)
                    .desired_width(f32::INFINITY),
            );
            changed |= key.changed();
            key.labelled_by(label.id);
            ui.small(tl!("Credentials stay in memory. Changing the URL or key starts a new conversation for this service."));
        });
        changed
    }

    pub(super) fn host(&self) -> Result<String, String> {
        compatible::destination_host(self.url.trim())
    }

    pub(super) fn has_model(&self) -> bool {
        !self.model.trim().is_empty()
    }

    pub(super) fn chat(&self, messages: &[ollama::Message], png: Option<&[u8]>) -> Result<String, String> {
        compatible::chat(self.url.trim(), self.key.trim(), self.model.trim(), messages, png)
    }
}
