//! Claude Code's stream-json initialization reports the choices shown by its model picker.
use std::collections::HashSet;
use std::io::{BufRead, Write};

use serde_json::{Value, json};

use super::{Reply, model_catalog::Model, protocol};

pub(super) fn unavailable() -> String {
    tl!("Could not read the Claude Code model list. Check the installation and try again.").to_owned()
}

pub(super) fn query(mut writer: impl Write, mut reader: impl BufRead) -> Reply<Vec<Model>> {
    let request_id = "pdfcraft-model-list";
    let request = json!({"type":"control_request", "request_id":request_id, "request":{"subtype":"initialize"}});
    serde_json::to_writer(&mut writer, &request).map_err(|_| unavailable())?;
    writer.write_all(b"\n").and_then(|()| writer.flush()).map_err(|_| unavailable())?;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).map_err(|_| unavailable())? == 0 || !line.ends_with('\n') {
            return Err(unavailable());
        }
        let event: Value = serde_json::from_str(&line).map_err(|_| unavailable())?;
        let reply = &event["response"];
        if event["type"] != "control_response" || reply["request_id"] != request_id {
            continue;
        }
        if reply["subtype"] != "success" {
            return Err(unavailable());
        }
        let rows = reply["response"]["models"].as_array().ok_or_else(unavailable)?;
        let mut models = Vec::new();
        let mut seen = HashSet::new();
        for row in rows {
            let Some(id) = row["value"].as_str() else { continue };
            if id.is_empty() || id == "default" || !protocol::valid_model_id(id) || !seen.insert(id) {
                continue;
            }
            let name = row["displayName"].as_str().filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control));
            models.push(Model { id: id.into(), name: name.unwrap_or(id).to_owned(), is_default: false, efforts: vec![], default_effort: None });
        }
        return Ok(models);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_local_clis_selections_without_sending_a_question() {
        let reply = json!({"type":"control_response","response":{"request_id":"pdfcraft-model-list","subtype":"success",
            "response":{"models":[{"value":"default","displayName":"Runtime choice"},{"value":"sonnet","displayName":"Sonnet"},
                {"value":"org/my-model","displayName":"My model"},{"value":"sonnet"},{"value":"--invalid"}]}}});
        let input = format!("{{\"type\":\"system\"}}\n{reply}\n");
        let mut sent = Vec::new();
        let models = query(&mut sent, input.as_bytes()).unwrap();
        assert_eq!(models.iter().map(|m| (m.name.as_str(), m.id.as_str())).collect::<Vec<_>>(), [("Sonnet", "sonnet"), ("My model", "org/my-model")]);
        let request: Value = serde_json::from_slice(&sent).unwrap();
        assert_eq!(request["request"]["subtype"], "initialize");
        assert!(request.get("message").is_none());
    }
}
