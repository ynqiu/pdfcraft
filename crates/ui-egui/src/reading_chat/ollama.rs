//! Blocking Ollama calls for the desktop reading panel's background workers.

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
    think: Option<bool>,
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

pub(super) fn chat(model: &str, messages: &[Message], images: &[&[u8]], full_document: bool) -> Result<String, String> {
    chat_at(PORT, model, messages, images, full_document)
}

fn chat_at(port: u16, model: &str, messages: &[Message], images: &[&[u8]], full_document: bool) -> Result<String, String> {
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
    let name = installed.rsplit('/').next().unwrap_or(installed).split(':').next().unwrap_or_default();
    let qwen35 = name.eq_ignore_ascii_case("qwen3.5") || name.to_ascii_lowercase().starts_with("qwen3.5-");
    let request = ChatRequest {
        model: format!("{installed}:local"),
        messages: wire,
        stream: false,
        think: qwen35.then_some(false),
        // Keep the user's configured context size. In whole-document mode, ask the server to
        // report a context overflow so a partial paper cannot look like a complete reading.
        truncate: full_document.then_some(false),
        shift: full_document.then_some(false),
        options: qwen35.then_some(ReadingOptions { num_predict: 1024 }),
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
        let result = chat_at(port, "reader", &history, &[b"PNG", b"NEW"], false);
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
        let error = chat_at(port, "reader", &[Message::user("First page. Last page.")], &[], true).unwrap_err();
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
        let err = chat_at(port, "disguised", &[Message::user("Private page")], &[], false).unwrap_err();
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
        let error = chat_at(port, "qwen3.5:2b", &[Message::user("Explain this page")], &[], false).unwrap_err();
        assert!(error.contains("output limit"));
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
        let err = chat_at(port, "reader:tiny", &[Message::user("Question?")], &[], false).unwrap_err();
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
