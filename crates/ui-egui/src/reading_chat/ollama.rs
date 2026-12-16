//! Blocking Ollama calls for the desktop reading panel's background workers.

use std::collections::HashMap;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use super::request_images;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const PORT: u16 = 11434;
const MODELS_TIMEOUT: Duration = Duration::from_secs(8);
const CHAT_TIMEOUT: Duration = Duration::from_secs(180);
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;

#[derive(Clone, Serialize)]
pub(super) struct Message {
    pub(super) role: &'static str,
    pub(super) content: String,
}

impl Message {
    pub(super) fn system(text: impl Into<String>) -> Self {
        Self { role: "system", content: text.into() }
    }

    pub(super) fn user(text: impl Into<String>) -> Self {
        Self { role: "user", content: text.into() }
    }

    pub(super) fn assistant(text: impl Into<String>) -> Self {
        Self { role: "assistant", content: text.into() }
    }
}

#[derive(Deserialize)]
struct ModelList {
    models: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    name: String,
    #[serde(default)]
    remote_host: String,
    #[serde(default)]
    remote_model: String,
}

#[derive(Serialize)]
struct WireMessage<'a> {
    #[serde(flatten)]
    message: &'a Message,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<String>,
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: String,
    messages: Vec<WireMessage<'a>>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<Think>,
    #[serde(skip_serializing_if = "Option::is_none")]
    truncate: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    shift: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<ReadingOptions>,
}

#[derive(Serialize)]
struct ReadingOptions {
    num_predict: u16,
}

/// Ollama booleans and the model's named reasoning levels have different wire types.
#[derive(Clone, Deserialize, PartialEq, Serialize)]
#[serde(untagged)]
enum Think {
    Switch(bool),
    Level(String),
}

impl Think {
    fn name(&self) -> &str {
        match self {
            Self::Switch(false) => "off",
            Self::Switch(true) => "on",
            Self::Level(level) => level,
        }
    }
}

#[derive(Deserialize)]
struct ModelInfo {
    thinking: Option<ThinkingInfo>,
    capabilities: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct ThinkingInfo {
    values: Vec<Think>,
}

fn model_family(model: &str) -> &str {
    model.rsplit('/').next().unwrap_or(model).split(':').next().unwrap_or_default()
}

fn qwen35(model: &str) -> bool {
    let family = model_family(model).to_ascii_lowercase();
    family == "qwen3.5" || family.starts_with("qwen3.5-")
}

// Older Ollama releases have no per-model thinking metadata. Only offer a fallback for known families.
fn legacy_thinking(model: &str) -> Vec<Think> {
    match model_family(model).to_ascii_lowercase().as_str() {
        "gpt-oss" => ["low", "medium", "high"].map(|s| Think::Level(s.into())).into(),
        "qwen3" | "qwen3.5" | "deepseek-r1" => vec![Think::Switch(false), Think::Switch(true)],
        _ => vec![],
    }
}

fn thinking_values(port: u16, model: &str) -> Vec<Think> {
    let request = serde_json::json!({ "model": format!("{model}:local") }).to_string();
    let info = client(MODELS_TIMEOUT)
        .post(format!("http://127.0.0.1:{port}/api/show"))
        .content_type("application/json")
        .send(request.as_bytes())
        .ok()
        .and_then(|response| decode::<ModelInfo>(response).ok());
    if let Some(info) = info {
        if let Some(thinking) = info.thinking {
            let mut values = thinking.values;
            values.retain(|v| !v.name().is_empty() && v.name().len() <= 128 && !v.name().chars().any(char::is_control));
            if values.iter().all(|v| *v == Think::Switch(false)) {
                return vec![];
            }
            return values;
        }
        if info.capabilities.is_some_and(|v| !v.iter().any(|s| s == "thinking")) {
            return vec![];
        }
    }
    legacy_thinking(model)
}

enum Lookup {
    Loading(Receiver<super::Reply<Vec<String>>>),
    Ready(Vec<String>),
}

#[derive(Default)]
pub(super) struct ThinkingCatalog {
    models: HashMap<String, Lookup>,
}

impl ThinkingCatalog {
    pub(super) fn clear(&mut self) {
        self.models.clear();
    }

    pub(super) fn levels(&mut self, ctx: &egui::Context, model: &str) -> &[String] {
        if model.is_empty() {
            return &[];
        }
        if !self.models.contains_key(model) {
            let selected = model.to_owned();
            let lookup = super::background(ctx, move || Ok(thinking_values(PORT, &selected).into_iter().map(|v| v.name().to_owned()).collect()))
                .map_or_else(|_| Lookup::Ready(vec![]), Lookup::Loading);
            self.models.insert(model.to_owned(), lookup);
        }
        let Some(state) = self.models.get_mut(model) else { return &[] };
        if let Lookup::Loading(rx) = state
            && let Some(res) = super::poll(rx)
        {
            *state = Lookup::Ready(res.unwrap_or_default());
        }
        self.cached_levels(model)
    }

    pub(super) fn cached_levels(&self, model: &str) -> &[String] {
        match self.models.get(model) {
            Some(Lookup::Ready(levels)) => levels,
            _ => &[],
        }
    }
}

#[derive(Deserialize)]
struct ChatResponse {
    done: bool,
    done_reason: Option<String>,
    message: Reply,
}

#[derive(Deserialize)]
struct Reply {
    role: String,
    content: String,
}

#[derive(Deserialize)]
struct ApiError {
    error: String,
}

fn client(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .proxy(None)
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(3)))
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .into()
}

fn connection_error(err: ureq::Error) -> String {
    match err {
        ureq::Error::Timeout(_) => tl!("Ollama took too long to respond. Try a smaller model or a shorter question.").to_string(),
        _ => format!("{} ({err})", tl!("Could not reach Ollama. Check that it is running on this computer.")),
    }
}

fn decode<T: DeserializeOwned>(mut response: ureq::http::Response<ureq::Body>) -> Result<T, String> {
    let status = response.status();
    let body = response.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_vec().map_err(|e| e.to_string())?;
    if !status.is_success() {
        return match serde_json::from_slice::<ApiError>(&body) {
            Ok(e) => Err(format!("Ollama HTTP {status}: {}", e.error)),
            Err(_) => Err(format!("Ollama HTTP {status}")),
        };
    }
    serde_json::from_slice(&body).map_err(|e| format!("{} ({e})", tl!("Ollama returned an unreadable response.")))
}

fn local_models(port: u16) -> Result<Vec<String>, String> {
    let response = client(MODELS_TIMEOUT).get(format!("http://127.0.0.1:{port}/api/tags")).call().map_err(connection_error)?;
    let models: ModelList = decode(response)?;
    Ok(models
        .models
        .into_iter()
        .filter(|m| {
            let name = m.name.to_ascii_lowercase();
            !name.is_empty() && m.remote_host.is_empty() && m.remote_model.is_empty() && !name.ends_with(":cloud") && !name.ends_with("-cloud")
        })
        .map(|m| m.name)
        .collect())
}

pub(super) fn list_models() -> Result<Vec<String>, String> {
    local_models(PORT)
}

pub(super) fn chat(model: &str, messages: &[Message], images: &[&[u8]], full_document: bool, effort: Option<&str>) -> Result<String, String> {
    chat_at(PORT, model, messages, images, full_document, effort)
}

fn chat_at(port: u16, model: &str, messages: &[Message], images: &[&[u8]], full_document: bool, effort: Option<&str>) -> Result<String, String> {
    if messages.last().is_none_or(|m| m.role != "user") {
        return Err(tl!("Enter a question to send to Ollama.").to_string());
    }
    let encoded = request_images::base64(images, 16 * 1024 * 1024)?;
    let models = local_models(port)?;
    let name = model.trim();
    let latest = format!("{name}:latest");
    let installed =
        models.iter().find(|m| **m == name || **m == latest).ok_or_else(|| tl!("Select a locally installed Ollama model.").to_string())?;

    let mut wire: Vec<_> = messages.iter().map(|message| WireMessage { message, images: Vec::new() }).collect();
    if let Some(last) = wire.last_mut() {
        last.images = encoded;
    }
    // Ollama's :local source qualifier also prevents a replaced model tag from forwarding the page to the cloud.
    // Qwen3.5 otherwise spends most of a short page question generating a thinking trace.
    let qwen35 = qwen35(installed);
    let think = match effort {
        Some(level) => Some(
            thinking_values(port, installed)
                .into_iter()
                .find(|v| v.name() == level)
                .ok_or_else(|| tl!("Choose a thinking level supported by the selected Ollama model.").to_string())?,
        ),
        None => qwen35.then_some(Think::Switch(false)),
    };
    let short_answer = qwen35 && think == Some(Think::Switch(false));
    let request = ChatRequest {
        model: format!("{installed}:local"),
        messages: wire,
        stream: false,
        think,
        // Keep the user's configured context size. In whole-document mode, ask the server to
        // report a context overflow so a partial paper cannot look like a complete reading.
        truncate: full_document.then_some(false),
        shift: full_document.then_some(false),
        options: short_answer.then_some(ReadingOptions { num_predict: 1024 }),
    };
    let body = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    let response = client(CHAT_TIMEOUT)
        .post(format!("http://127.0.0.1:{port}/api/chat"))
        .content_type("application/json")
        .send(body.as_slice())
        .map_err(connection_error)?;
    let status = response.status();
    let reply: ChatResponse = decode(response).map_err(|error| {
        let lower = error.to_ascii_lowercase();
        if full_document
            && (status == ureq::http::StatusCode::PAYLOAD_TOO_LARGE
                || ["context length", "context window", "context size", "input length", "prompt is too long", "input too long"]
                    .iter()
                    .any(|kind| lower.contains(kind)))
        {
            let hint =
                tl!("Increase the context length in Ollama, choose a model with a larger context, or turn off Full document to ask about one page.");
            format!("{error}\n{hint}")
        } else {
            error
        }
    })?;
    if matches!(reply.done_reason.as_deref(), Some("length" | "max_tokens")) {
        return Err(tl!("Ollama reached its output limit. Ask for a shorter answer or select a smaller passage.").to_string());
    }
    if !reply.done
        || reply.done_reason.as_deref().is_some_and(|reason| reason != "stop")
        || reply.message.role != "assistant"
        || reply.message.content.trim().is_empty()
    {
        return Err(tl!("Ollama returned no complete answer.").to_string());
    }
    Ok(reply.message.content)
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

    use serde_json::{Value, json};

    use super::{Message, chat_at, client, connection_error, local_models};

    fn serve_one(listener: &TcpListener, status: &str, extra_headers: &str, response: Value) -> (String, Vec<u8>) {
        let (mut stream, _) = listener.accept().unwrap();
        let (request_line, body) = read_request(&stream);
        let body_out = response.to_string();
        write!(
            stream,
            "HTTP/1.1 {status}\r\n{extra_headers}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body_out}",
            body_out.len()
        )
        .unwrap();
        (request_line, body)
    }

    fn read_request(stream: &TcpStream) -> (String, Vec<u8>) {
        let mut reader = BufReader::new(stream);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        let request = line.trim_end().to_owned();
        let mut length = 0;
        loop {
            line.clear();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        (request, body)
    }

    #[test]
    fn posts_the_page_only_with_the_current_question() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let models = json!({"models": [{"name": "reader:latest"}]});
            let (route, _) = serve_one(&listener, "200 OK", "", models);
            assert!(route.starts_with("GET /api/tags "));
            let answer = json!({"done": true, "message": {"role": "assistant", "content": "Page two."}});
            let (route, bytes) = serve_one(&listener, "200 OK", "", answer);
            assert!(route.starts_with("POST /api/chat "));
            serde_json::from_slice::<Value>(&bytes).unwrap()
        });
        let history = [Message::system("Context"), Message::user("First page?"), Message::assistant("One."), Message::user("Current page?")];
        let result = chat_at(port, "reader", &history, &[b"PNG", b"NEW"], false, None);
        assert_eq!(result.unwrap(), "Page two.");
        let request = server.join().unwrap();
        assert_eq!(request["model"], "reader:latest:local");
        assert_eq!(request["stream"], false);
        assert!(request.get("think").is_none());
        assert!(request.get("options").is_none());
        assert!(request.get("truncate").is_none() && request.get("shift").is_none());
        assert_eq!(
            request["messages"],
            json!([
                {"role": "system", "content": "Context"},
                {"role": "user", "content": "First page?"},
                {"role": "assistant", "content": "One."},
                {"role": "user", "content": "Current page?", "images": ["UE5H","TkVX"]}
            ])
        );
    }

    #[test]
    fn document_chat_requests_an_overflow_error_and_explains_how_to_recover() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            serve_one(&listener, "200 OK", "", json!({"models": [{"name": "reader:latest"}]}));
            let (_, body) = serve_one(&listener, "400 Bad Request", "", json!({"error": "input exceeds available context size"}));
            serde_json::from_slice::<Value>(&body).unwrap()
        });
        let error = chat_at(port, "reader", &[Message::user("First page. Last page.")], &[], true, None).unwrap_err();
        let request = server.join().unwrap();
        assert_eq!(request["truncate"], false);
        assert_eq!(request["shift"], false);
        assert!(error.contains("input exceeds available context size") && error.contains("turn off Full document"));
    }

    #[test]
    fn excludes_remote_aliases_before_sending_document_content() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            let models = json!({"models": [
                {"name": "local:latest"},
                {"name": "disguised:latest", "remote_model": "provider-model"},
                {"name": "old-format:cloud"}
            ]});
            serve_one(&listener, "200 OK", "", models.clone());
            serve_one(&listener, "200 OK", "", models);
        });
        assert_eq!(local_models(port).unwrap(), vec!["local:latest"]);
        let err = chat_at(port, "disguised", &[Message::user("Private page")], &[], false, None).unwrap_err();
        assert!(err.contains("locally installed"));
        server.join().unwrap();
    }

    #[test]
    fn qwen35_uses_a_reading_budget_and_reports_truncation() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            serve_one(&listener, "200 OK", "", json!({"models":[{"name":"qwen3.5:2b"}]}));
            let answer = json!({"done":true, "done_reason":"length", "message":{"role":"assistant", "content":"Only half of"}});
            let (_, bytes) = serve_one(&listener, "200 OK", "", answer);
            let wire: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(wire["think"], false);
            assert_eq!(wire["options"]["num_predict"], 1024);
        });
        let error = chat_at(port, "qwen3.5:2b", &[Message::user("Explain this page")], &[], false, None).unwrap_err();
        assert!(error.contains("output limit"));
        server.join().unwrap();
    }

    #[test]
    fn selected_models_send_their_advertised_levels_with_the_right_wire_type() {
        for (tag, values, effort, expected) in [
            ("qwen3.5:2b", json!([false, true]), "on", json!(true)),
            ("gpt-oss:20b", json!(["low", "medium", "high"]), "high", json!("high")),
            ("lab/reader:latest", json!(["quick", "deliberate"]), "deliberate", json!("deliberate")),
        ] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let server = thread::spawn(move || {
                serve_one(&listener, "200 OK", "", json!({"models":[{"name":tag}]}));
                let (route, body) = serve_one(&listener, "200 OK", "", json!({"thinking":{"values":values}}));
                assert!(route.starts_with("POST /api/show "));
                assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["model"], format!("{tag}:local"));
                let (_, body) = serve_one(&listener, "200 OK", "", json!({"done":true,"message":{"role":"assistant","content":"Done."}}));
                serde_json::from_slice::<Value>(&body).unwrap()
            });
            assert_eq!(chat_at(port, tag, &[Message::user("Read this")], &[], false, Some(effort)).unwrap(), "Done.");
            let wire = server.join().unwrap();
            assert_eq!(wire["think"], expected);
            assert!(wire.get("options").is_none(), "an explicit thinking request must have room for its final answer");
        }
    }

    #[test]
    fn fresh_capabilities_prevent_a_stale_override_from_sending_the_question() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            serve_one(&listener, "200 OK", "", json!({"models":[{"name":"qwen3:instruct"}]}));
            serve_one(&listener, "200 OK", "", json!({"thinking":{"values":[false]}}));
        });
        let result = chat_at(port, "qwen3:instruct", &[Message::user("Private question")], &[], false, Some("on"));
        assert!(result.unwrap_err().contains("supported by the selected Ollama model"));
        server.join().unwrap();
    }

    #[test]
    fn reports_ollama_model_errors_for_text_only_requests() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            serve_one(&listener, "200 OK", "", json!({"models": [{"name": "reader:tiny"}]}));
            let (_, bytes) = serve_one(&listener, "500 Internal Server Error", "", json!({"error": "model load failed"}));
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            assert!(request["messages"][0].get("images").is_none());
        });
        let err = chat_at(port, "reader:tiny", &[Message::user("Question?")], &[], false, None).unwrap_err();
        assert!(err.contains("500") && err.contains("model load failed"));
        server.join().unwrap();
    }

    #[test]
    fn rejects_redirects_from_the_local_endpoint() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = thread::spawn(move || {
            serve_one(&listener, "307 Temporary Redirect", "Location: http://127.0.0.1:1/redirected\r\n", json!({}));
        });
        assert!(local_models(port).unwrap_err().contains("307"));
        server.join().unwrap();
    }

    #[test]
    fn times_out_an_unresponsive_daemon() {
        // TCP can connect to the listener, but nobody writes a response.
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let result = client(Duration::from_millis(100)).get(format!("http://127.0.0.1:{port}/api/tags")).call();
        assert!(matches!(result, Err(ureq::Error::Timeout(_))));
        assert!(connection_error(result.unwrap_err()).contains("too long"));
    }
}
