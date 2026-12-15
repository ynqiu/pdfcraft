//! Non-streaming Chat Completions for a provider selected in the reading panel.

use std::collections::BTreeSet;
use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};
use ureq::http::header::{AUTHORIZATION, HeaderValue};
use ureq::tls::{RootCerts, TlsConfig};
use url::{Host, Position, Url};
use zeroize::Zeroizing;

use super::{ollama::Message, request_images};

const REQUEST_LIMIT: usize = 16 * 1024 * 1024;
const RESPONSE_LIMIT: u64 = 2 * 1024 * 1024;
const MAX_MODELS: usize = 8192;
const MAX_LIST_PAGES: usize = 32;

fn invalid_url() -> String {
    tl!("Enter an HTTPS API base URL, or an HTTP URL on this computer. Omit credentials, queries and fragments.").to_string()
}

fn loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(name)) => name == "localhost",
        None => false,
    }
}

pub(super) fn endpoint(base: &str) -> Result<Url, String> {
    let base = base.trim();
    let (_, rest) = base.split_once("://").ok_or_else(invalid_url)?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if base.len() > 4096 || authority.is_empty() || authority.contains('@') || base.contains('\\') || base.chars().any(char::is_whitespace) {
        return Err(invalid_url());
    }
    let mut url = Url::parse(base).map_err(|_| invalid_url())?;
    if url.host().is_none() || url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return Err(invalid_url());
    }
    match url.scheme() {
        "https" => {}
        "http" if loopback(&url) => {
            if url.host_str() == Some("localhost") {
                // Keep plaintext requests on loopback even with an unusual hosts file.
                url.set_ip_host(IpAddr::V4(Ipv4Addr::LOCALHOST)).map_err(|_| invalid_url())?;
            }
        }
        _ => return Err(invalid_url()),
    }
    let path = url.path().trim_end_matches('/').to_owned();
    url.set_path(&path);
    if !path.ends_with("/chat/completions") {
        let bare_host = path.is_empty();
        let mut segments = url.path_segments_mut().map_err(|_| invalid_url())?;
        segments.pop_if_empty();
        if bare_host {
            segments.push("v1");
        }
        segments.extend(["chat", "completions"]);
    }
    Ok(url)
}

/// The validated destination shown beside the Send button, including a non-default port.
pub(super) fn destination_host(base: &str) -> Result<String, String> {
    endpoint(base).map(|u| u[Position::BeforeHost..Position::AfterPort].to_owned())
}

fn too_large() -> String {
    tl!("The request is too large. Use a smaller selection or omit the page image.").to_string()
}

fn request_body(model: &str, messages: &[Message], images: &[&[u8]]) -> Result<Vec<u8>, String> {
    if model.trim().is_empty() || messages.last().is_none_or(|m| m.role != "user") {
        return Err(tl!("Enter a model name and a question.").to_string());
    }
    // Bound inputs before cloning text and base64-encoding pixels. The final encoded limit includes JSON escaping.
    let raw_len = messages.iter().fold(model.len(), |n, m| n.saturating_add(m.content.len()));
    if messages.len() > 128 || raw_len > REQUEST_LIMIT {
        return Err(too_large());
    }
    let encoded = request_images::base64(images, REQUEST_LIMIT - raw_len)?;
    let mut wire: Vec<Value> = messages.iter().map(|m| json!({"role": m.role, "content": m.content})).collect();
    if !encoded.is_empty()
        && let Some(last) = wire.last_mut()
    {
        let text = last["content"].take();
        let mut parts = vec![json!({"type":"text", "text":text})];
        parts.extend(encoded.into_iter().map(|data| json!({"type":"image_url", "image_url":{"url":format!("data:image/png;base64,{data}")}})));
        last["content"] = Value::Array(parts);
    }
    let bytes = serde_json::to_vec(&json!({"model":model.trim(), "messages":wire, "stream":false})).map_err(|_| too_large())?;
    if bytes.len() > REQUEST_LIMIT {
        return Err(if images.is_empty() { too_large() } else { request_images::too_large() });
    }
    Ok(bytes)
}

fn http_error(status: u16) -> String {
    // Providers may echo a bearer token, request text, or image in an error. Use only the numeric status.
    let detail = match status {
        300..=399 => tl!("Redirects are disabled. Check the API base URL.").to_string(),
        401 | 403 => tl!("Check the API key and access to this model.").to_string(),
        404 => tl!("Check the API base URL and model name.").to_string(),
        429 => tl!("The provider has reached a usage or rate limit.").to_string(),
        400 | 413 | 415 | 422 => tl!("Check the model name, input length and image support.").to_string(),
        _ => tl!("The provider could not complete the request.").to_string(),
    };
    format!("HTTP {status} · {detail}")
}

fn unreadable() -> String {
    tl!("The provider returned no readable Chat Completions answer.").to_string()
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: Answer,
}

#[derive(Deserialize)]
struct Answer {
    content: Option<String>,
    refusal: Option<String>,
}

fn agent(url: &Url) -> ureq::Agent {
    let config = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(12)))
        .timeout_global(Some(Duration::from_secs(180)))
        .http_status_as_error(false);
    // A configured HTTPS service can use the user's proxy. Local prompts stay on loopback.
    let config = if loopback(url) { config.proxy(None) } else { config };
    config.build().into()
}

fn authorize<B>(mut request: ureq::RequestBuilder<B>, api_key: &str) -> Result<ureq::RequestBuilder<B>, String> {
    let key = api_key.trim();
    if !key.is_empty() {
        let invalid_key = || tl!("The API key has an invalid format.").to_string();
        if key.len() > 8192 || key.chars().any(char::is_whitespace) {
            return Err(invalid_key());
        }
        let bearer = Zeroizing::new(format!("Bearer {key}"));
        let mut value = HeaderValue::from_str(bearer.as_str()).map_err(|_| invalid_key())?;
        value.set_sensitive(true);
        request = request.header(AUTHORIZATION, value);
    }
    Ok(request)
}

fn connection_error(err: ureq::Error) -> String {
    match err {
        ureq::Error::Timeout(_) => tl!("The provider took too long to respond.").to_string(),
        _ => tl!("Connection failed. Check the provider address, network and TLS certificate.").to_string(),
    }
}

pub(super) fn chat(base_url: &str, api_key: &str, model: &str, messages: &[Message], images: &[&[u8]]) -> Result<String, String> {
    let url = endpoint(base_url)?;
    let body = request_body(model, messages, images)?;
    let request = agent(&url).post(url.as_str()).content_type("application/json");
    let mut response = authorize(request, api_key)?.send(body.as_slice()).map_err(connection_error)?;
    let status = response.status();
    if !status.is_success() {
        return Err(http_error(status.as_u16()));
    }
    let bytes = response.body_mut().with_config().limit(RESPONSE_LIMIT).read_to_vec().map_err(|_| unreadable())?;
    let completion: Completion = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
    let reply = completion.choices.into_iter().next().ok_or_else(unreadable)?.message;
    let text = reply.content.filter(|text| !text.trim().is_empty()).or(reply.refusal).filter(|s| !s.trim().is_empty()).ok_or_else(unreadable)?;
    Ok(text)
}

#[derive(Deserialize)]
struct ModelPage {
    data: Vec<Model>,
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Deserialize)]
struct Model {
    id: String,
}

fn model_list_invalid() -> String {
    tl!("The provider returned an unreadable model list. Enter a model ID manually.").to_string()
}

fn list_limit() -> String {
    tl!("The model list is too large. Enter a model ID manually.").to_string()
}

fn model_list_url(base: &str) -> Result<Url, String> {
    let mut url = endpoint(base)?;
    url.path_segments_mut().map_err(|_| invalid_url())?.pop().pop().push("models");
    Ok(url)
}

/// Lists IDs from this provider. Optional cursor pages stay on the original endpoint, even if a
/// provider includes a separate next-page URL. Bound total bytes, pages, IDs and elapsed time.
pub(super) fn list_models(base_url: &str, api_key: &str) -> Result<Vec<String>, String> {
    let mut url = model_list_url(base_url)?;
    let client = agent(&url);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut remaining = RESPONSE_LIMIT;
    let mut models = BTreeSet::new();
    let mut cursors = BTreeSet::new();
    for _ in 0..MAX_LIST_PAGES {
        let timeout = deadline.checked_duration_since(Instant::now()).ok_or_else(|| tl!("The provider took too long to respond.").to_string())?;
        let request = client.get(url.as_str()).header("Accept", "application/json").config().timeout_global(Some(timeout)).build();
        let mut response = authorize(request, api_key)?.call().map_err(connection_error)?;
        let status = response.status().as_u16();
        if !response.status().is_success() {
            let detail = match status {
                401 | 403 => tl!("Check the API key and permission to list models."),
                404 | 405 | 501 => tl!("This service does not expose a model list at this URL. Enter a model ID manually."),
                _ => return Err(http_error(status)),
            };
            return Err(format!("HTTP {status} · {detail}"));
        }
        let bytes = response.body_mut().with_config().limit(remaining).read_to_vec().map_err(|err| match err {
            ureq::Error::BodyExceedsLimit(_) => list_limit(),
            _ => model_list_invalid(),
        })?;
        remaining -= bytes.len() as u64;
        let page: ModelPage = serde_json::from_slice(&bytes).map_err(|_| model_list_invalid())?;
        let cursor = page.last_id.or_else(|| page.data.last().map(|m| m.id.clone()));
        for model in page.data {
            let id = model.id.trim();
            if id.is_empty() || id.chars().any(char::is_control) {
                return Err(model_list_invalid());
            }
            models.insert(id.to_owned());
            if models.len() > MAX_MODELS {
                return Err(list_limit());
            }
        }
        if !page.has_more {
            return Ok(models.into_iter().collect());
        }
        let cursor = cursor.filter(|s| !s.trim().is_empty() && s.len() <= 4096).ok_or_else(model_list_invalid)?;
        if !cursors.insert(cursor.clone()) {
            return Err(model_list_invalid());
        }
        url.query_pairs_mut().clear().append_pair("after", &cursor);
    }
    Err(list_limit())
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    use serde_json::{Value, json};

    use super::{Message, chat, destination_host, endpoint, list_models, model_list_url};

    fn provider(status: u16, extra_headers: &str, response: Value) -> (String, thread::JoinHandle<(String, Value)>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}/gateway/v1/", listener.local_addr().unwrap());
        let extra_headers = extra_headers.to_owned();
        let task = thread::spawn(move || exchange(&listener, status, &extra_headers, response));
        (base, task)
    }

    fn exchange(listener: &TcpListener, status: u16, extra_headers: &str, response: Value) -> (String, Value) {
        let response = response.to_string();
        let (mut stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&stream);
        let mut headers = String::new();
        let mut length = 0;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                break;
            }
            if let Some((key, value)) = line.split_once(':')
                && key.eq_ignore_ascii_case("content-length")
            {
                length = value.trim().parse().unwrap();
            }
            headers.push_str(&line);
        }
        let mut body = vec![0; length];
        reader.read_exact(&mut body).unwrap();
        write!(
            stream,
            "HTTP/1.1 {status} Test\r\n{extra_headers}Connection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{response}",
            response.len()
        )
        .unwrap();
        (headers, if body.is_empty() { Value::Null } else { serde_json::from_slice(&body).unwrap() })
    }

    #[test]
    fn validates_transport_and_preserves_provider_prefixes() {
        for invalid in [
            "http://provider.test/v1",
            "http://localhost.remote.test/v1",
            "https://token@provider.test/v1",
            "https://user:password@provider.test/v1",
            "https://provider.test/v1?key=fake",
            "https://provider.test/#fragment",
            "file:///tmp/model",
            "provider.test/v1",
            "http://localhost\\@provider.test/v1",
        ] {
            assert!(destination_host(invalid).is_err(), "{invalid}");
        }
        assert_eq!(endpoint("https://provider.test").unwrap().path(), "/v1/chat/completions");
        assert_eq!(endpoint("https://provider.test/vendor/beta/v1///").unwrap().path(), "/vendor/beta/v1/chat/completions");
        assert_eq!(endpoint("https://provider.test/gateway/chat/completions/").unwrap().path(), "/gateway/chat/completions");
        assert_eq!(endpoint("http://localhost:1234/v1").unwrap().host_str(), Some("127.0.0.1"));
        assert_eq!(destination_host("http://[::1]:1234/v1").unwrap(), "[::1]:1234");
        for (base, expected) in [
            ("https://provider.test", "/v1/models"),
            ("https://provider.test/v1/", "/v1/models"),
            ("https://provider.test/vendor/beta///", "/vendor/beta/models"),
            ("https://provider.test/vendor/v1/chat/completions/", "/vendor/v1/models"),
            ("https://provider.test/chat/completions", "/models"),
        ] {
            assert_eq!(model_list_url(base).unwrap().path(), expected);
        }
    }

    #[test]
    fn lists_models_with_bearer_across_cursor_pages_on_the_original_endpoint() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = format!("http://{}/gateway/v1/chat/completions", listener.local_addr().unwrap());
        let task = thread::spawn(move || {
            let first = json!({"data":[{"id":"zeta"},{"id":"alpha"}],"has_more":true,"last_id":"a&b/1","next":"https://elsewhere.test"});
            let second = json!({"data":[{"id":"alpha"},{"id":"vision"}]});
            [exchange(&listener, 200, "", first), exchange(&listener, 200, "", second)]
        });
        assert_eq!(list_models(&url, "test-token").unwrap(), ["alpha", "vision", "zeta"]);
        for ((headers, body), path) in task.join().unwrap().into_iter().zip(["/gateway/v1/models", "/gateway/v1/models?after=a%26b%2F1"]) {
            assert!(headers.starts_with(&format!("GET {path} ")));
            assert!(headers.to_ascii_lowercase().contains("authorization: bearer test-token\r\n"));
            assert!(body.is_null());
        }
    }

    #[test]
    fn lists_no_models_without_a_key_and_reports_unavailable_lists_safely() {
        let (base, task) = provider(200, "", json!({"object":"list", "data":[]}));
        assert!(list_models(&base, "").unwrap().is_empty());
        assert!(!task.join().unwrap().0.to_ascii_lowercase().contains("authorization:"));
        for status in [401, 403, 404, 405, 307] {
            let (base, task) = provider(status, "Location: https://other.test/elsewhere\r\n", json!({"error":{"message":"test-token: private"}}));
            let message = list_models(&base, "test-token").unwrap_err();
            task.join().unwrap();
            assert!(message.contains(&status.to_string()));
            assert!(!message.contains("test-token") && !message.contains("private"));
        }
        let (base, task) = provider(200, "", json!({"choices":[]}));
        assert!(list_models(&base, "").is_err());
        task.join().unwrap();
    }

    #[test]
    fn sends_bearer_vision_and_history_to_the_configured_prefix() {
        let (base, task) = provider(200, "", json!({"choices":[{"message":{"role":"assistant","content":"A diagram."}}]}));
        let messages =
            [Message::system("Read the page"), Message::user("First page"), Message::assistant("First answer"), Message::user("What is here?")];
        let answer = chat(&base, "test-token", "mock-vision", &messages, &[b"PNG", b"NEW"]).unwrap();
        let (headers, request) = task.join().unwrap();
        assert_eq!(answer, "A diagram.");
        assert!(headers.starts_with("POST /gateway/v1/chat/completions "));
        assert!(headers.to_ascii_lowercase().contains("authorization: bearer test-token\r\n"));
        assert_eq!(request["model"], "mock-vision");
        assert_eq!(
            request["messages"],
            json!([
                {"role":"system","content":"Read the page"}, {"role":"user","content":"First page"}, {"role":"assistant","content":"First answer"},
                {"role":"user","content":[{"type":"text","text":"What is here?"},{"type":"image_url","image_url":{"url":"data:image/png;base64,UE5H"}},{"type":"image_url","image_url":{"url":"data:image/png;base64,TkVX"}}]}
            ])
        );
    }

    #[test]
    fn local_keyless_chat_omits_authorization_and_accepts_a_text_reply() {
        let (base, task) = provider(200, "", json!({"choices":[{"message":{"content":"本页讲了树木。"}}]}));
        assert_eq!(chat(&base, "", "local", &[Message::user("概括本页")], &[]).unwrap(), "本页讲了树木。");
        let (headers, request) = task.join().unwrap();
        assert!(!headers.to_ascii_lowercase().contains("authorization:"));
        assert_eq!(request["messages"][0]["content"], "概括本页");
    }

    #[test]
    fn redirects_and_server_diagnostics_never_reveal_request_data() {
        for (status, header) in [(401, ""), (307, "Location: http://127.0.0.1:1/other\r\n")] {
            let (base, task) = provider(status, header, json!({"error":{"message":"Authorization: Bearer test-token; PRIVATE PAGE"}}));
            let error = chat(&base, "test-token", "mock", &[Message::user("PRIVATE PAGE")], &[]).unwrap_err();
            task.join().unwrap();
            assert!(error.contains(&status.to_string()));
            for secret in ["Authorization", "test-token", "PRIVATE PAGE"] {
                assert!(!error.contains(secret));
            }
        }
    }
}
