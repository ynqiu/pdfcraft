//! List models from the local CLI's initialization protocol without starting a reading turn.
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Read as _, Write};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{Reply, Request};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::reading_chat) struct Model {
    /// The provider's model argument, which may differ from the catalog row ID.
    pub(in crate::reading_chat) id: String,
    pub(in crate::reading_chat) name: String,
    pub(in crate::reading_chat) is_default: bool,
    pub(in crate::reading_chat) efforts: Vec<String>,
    pub(in crate::reading_chat) default_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
    data: Vec<Entry>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Entry {
    model: String,
    display_name: Option<String>,
    #[serde(default)]
    hidden: bool,
    #[serde(default)]
    is_default: bool,
    #[serde(default)]
    supported_reasoning_efforts: Vec<Effort>,
    default_reasoning_effort: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Effort {
    reasoning_effort: String,
}

fn unavailable() -> String {
    tl!("Could not read the Codex model list. Check your Codex sign-in and CLI version, then try again.").to_owned()
}

pub(in crate::reading_chat) fn list(request: &Request) -> Reply<Vec<Model>> {
    let kind = request.kind;
    let connection_error = || match kind {
        super::Kind::Claude => super::claude_catalog::unavailable(),
        _ => unavailable(),
    };
    let dir = tempfile::Builder::new().prefix("pdfcraft-models-").tempdir().map_err(|_| connection_error())?;
    let mut cmd = request.command(dir.path());
    match kind {
        super::Kind::Claude => super::protocol::claude(&mut cmd),
        super::Kind::Codex => {
            cmd.args([
                "--no-daemon",
                "-c",
                "model_provider=\"openai\"",
                "-c",
                "cli_auth_credentials_store=\"auto\"",
                "app-server",
                "--listen",
                "stdio://",
            ]);
        }
        super::Kind::OpenCode => return Err(connection_error()),
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let process = request.spawn(&mut cmd, dir.path())?;
    let (stdin, stdout) = {
        let mut child = process.child.lock().unwrap_or_else(|p| p.into_inner());
        (child.stdin.take().ok_or_else(connection_error)?, child.stdout.take().ok_or_else(connection_error)?)
    };
    // A stalled handshake or partial line must not strand the picker or leave an app-server running.
    // The same Process owner as chat reaps the child (also on window close), unblocking the reader.
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::Builder::new()
        .name("pdfcraft-models-stdio".into())
        .spawn(move || {
            let reader = BufReader::new(stdout.take(4 * 1024 * 1024));
            let models = if kind == super::Kind::Claude { super::claude_catalog::query(stdin, reader) } else { query(stdin, reader) };
            let _ = tx.send(models);
        })
        .map_err(|_| connection_error())?;
    rx.recv_timeout(Duration::from_secs(12)).map_err(|_| connection_error())?
}

fn send(writer: &mut impl Write, message: &Value) -> Reply<()> {
    serde_json::to_writer(&mut *writer, message).map_err(|_| unavailable())?;
    writer.write_all(b"\n").and_then(|()| writer.flush()).map_err(|_| unavailable())
}

fn response(reader: &mut impl BufRead, id: u32) -> Reply<Value> {
    let mut line = String::new();
    loop {
        line.clear();
        reader.read_line(&mut line).map_err(|_| unavailable())?;
        if !line.ends_with('\n') {
            return Err(unavailable());
        }
        let mut msg: Value = serde_json::from_str(&line).map_err(|_| unavailable())?;
        if msg.get("id").and_then(Value::as_u64) == Some(u64::from(id)) && msg.get("method").is_none() {
            return msg.get_mut("result").map(Value::take).ok_or_else(unavailable);
        }
    }
}

fn query(mut writer: impl Write, mut reader: impl BufRead) -> Reply<Vec<Model>> {
    send(&mut writer, &json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"pdfcraft","version":env!("CARGO_PKG_VERSION")}}}))?;
    response(&mut reader, 1)?;
    send(&mut writer, &json!({"method":"initialized","params":{}}))?;

    let mut models = Vec::new();
    let mut seen = HashSet::new();
    let mut cursors = HashSet::new();
    let mut cursor = None;
    for id in 2..34 {
        send(&mut writer, &json!({"id":id,"method":"model/list","params":{"includeHidden":false,"limit":100,"cursor":cursor}}))?;
        let page: Page = serde_json::from_value(response(&mut reader, id)?).map_err(|_| unavailable())?;
        for entry in page.data {
            if entry.hidden || !super::protocol::valid_model_id(&entry.model) || entry.model.trim().is_empty() || !seen.insert(entry.model.clone()) {
                continue;
            }
            let name = entry.display_name.filter(|s| !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control));
            let mut efforts = Vec::new();
            for effort in entry.supported_reasoning_efforts {
                if super::super::reasoning::valid_level(&effort.reasoning_effort) && !efforts.contains(&effort.reasoning_effort) {
                    efforts.push(effort.reasoning_effort);
                }
            }
            let default_effort = entry.default_reasoning_effort.filter(|s| efforts.contains(s));
            models.push(Model {
                name: name.unwrap_or_else(|| entry.model.clone()),
                id: entry.model,
                is_default: entry.is_default,
                efforts,
                default_effort,
            });
        }
        let Some(next) = page.next_cursor else { return Ok(models) };
        if next.is_empty() || next.len() > 1024 || !cursors.insert(next.clone()) {
            return Err(unavailable());
        }
        cursor = Some(next);
    }
    Err(unavailable())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_catalog_pages_and_keeps_the_model_argument_its_display_name_and_its_own_effort_choices() {
        let pages = concat!(
            "{\"id\":1,\"result\":{}}\n{\"method\":\"status\",\"params\":{}}\n",
            "{\"id\":2,\"result\":{\"data\":[{\"model\":\"internal\",\"hidden\":true}],\"nextCursor\":\"next\"}}\n",
            "{\"id\":3,\"result\":{\"data\":[{\"id\":\"catalog-id\",\"model\":\"example-model\",\"displayName\":\"Example Model\",",
            "\"isDefault\":true,\"supportedReasoningEfforts\":[{\"reasoningEffort\":\"low\"},{\"reasoningEffort\":\"high\"}],",
            "\"defaultReasoningEffort\":\"high\"},{\"model\":\"other\"},{\"model\":\"example-model\"}],\"nextCursor\":null}}\n"
        );
        let mut sent = Vec::new();
        let models = query(&mut sent, pages.as_bytes()).unwrap();
        assert_eq!(models.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["example-model", "other"]);
        assert!(models[0].is_default);
        assert_eq!(models[0].name, "Example Model");
        assert_eq!(models[0].efforts, ["low", "high"]);
        assert_eq!(models[0].default_effort.as_deref(), Some("high"));
        assert!(models[1].efforts.is_empty() && models[1].default_effort.is_none());
        let requests = serde_json::Deserializer::from_slice(&sent).into_iter::<Value>().collect::<Result<Vec<_>, _>>().unwrap();
        assert_eq!(requests.last().unwrap()["params"]["cursor"], "next");
    }

    #[test]
    fn a_failed_later_page_never_publishes_a_partial_catalog() {
        let pages = concat!(
            "{\"id\":1,\"result\":{}}\n{\"id\":2,\"result\":{\"data\":[{\"model\":\"partial\"}],\"nextCursor\":\"more\"}}\n",
            "{\"id\":3,\"error\":{\"message\":\"upstream detail\"}}\n"
        );
        assert_eq!(query(Vec::new(), pages.as_bytes()), Err(unavailable()));
    }
}
