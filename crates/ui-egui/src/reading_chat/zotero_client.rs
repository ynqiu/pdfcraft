//! Attachment-scoped access to the desktop library through the documented Zotero 10 local API.
//! https://www.zotero.org/support/dev/web_api/v3/local_api
use serde::Deserialize;
use serde_json::{Value, json};
use std::fmt;
use std::path::{Path, PathBuf};
use std::time::Duration;
use ureq::http::Response;
use ureq::http::header::HeaderValue;
use url::Url;
use zeroize::Zeroizing;

const PORT: u16 = 23119;
const ITEMS: &str = "users/0/items";
const SERVER_ID: &str = "Zotero-Server-ID";
const LIST_PAGE: usize = 16;
const MAX_NOTES_BYTES: usize = 32 * 1024 * 1024;
type Reply = Response<ureq::Body>;

#[derive(Clone)]
pub(super) struct Zotero {
    http: ureq::Agent,
    port: u16,
    server_id: String,
    attachment: String,
    parent: Option<String>,
    file: PathBuf,
    tag: String,
    authorization: Option<Zeroizing<String>>,
    remembered: bool,
}

impl fmt::Debug for Zotero {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Zotero").field("authorized", &self.authorization.is_some()).finish_non_exhaustive()
    }
}

pub(super) struct Note {
    pub(super) key: String,
    pub(super) html: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum CreateResult {
    Created,
    Exists,
}

fn valid_key(key: &str) -> bool {
    key.len() == 8 && key.bytes().all(|ch| b"23456789ABCDEFGHIJKLMNPQRSTUVWXYZ".contains(&ch))
}

fn storage_key(path: &Path) -> Option<&str> {
    let directory = path.parent()?;
    if path.extension()?.to_str()?.eq_ignore_ascii_case("pdf") && directory.parent()?.file_name()? == "storage" {
        directory.file_name()?.to_str().filter(|k| valid_key(k))
    } else {
        None
    }
}

fn unreadable() -> String {
    tl!("The library returned an unreadable response.").into()
}

fn unmatched() -> String {
    tl!("Open a stored PDF from your personal Zotero library to sync its conversation.").into()
}

fn local_error(_: ureq::Error) -> String {
    tl!("Open Zotero and allow other applications to communicate with it in Settings → Advanced.").into()
}

fn status_error(code: u16) -> String {
    match code {
        401 => tl!("Write permission expired. Connect again to allow writing notes.").into(),
        403 => tl!("Access was denied. Check local API access and write permission in Zotero.").into(),
        412 => tl!("The library changed during the request. Reconnect and try again.").into(),
        429 => tl!("The library is busy. Wait a moment before reconnecting.").into(),
        _ => format!("{} (HTTP {code})", tl!("The library request failed.")),
    }
}

fn require_ok(response: &Reply) -> Result<(), String> {
    if response.status().as_u16() == 200 { Ok(()) } else { Err(status_error(response.status().as_u16())) }
}

fn body(response: &mut Reply, limit: u64) -> Result<Vec<u8>, String> {
    response.body_mut().with_config().limit(limit).read_to_vec().map_err(|_| unreadable())
}

fn decode(response: &mut Reply, limit: u64) -> Result<Value, String> {
    serde_json::from_slice(&body(response, limit)?).map_err(|_| unreadable())
}

impl Zotero {
    pub(super) fn recognizes(path: &Path) -> bool {
        storage_key(path).is_some()
    }

    pub(super) fn discover(path: &Path) -> Result<Self, String> {
        Self::discover_at(path, PORT)
    }

    fn discover_at(path: &Path, port: u16) -> Result<Self, String> {
        let attachment = storage_key(path).ok_or_else(unmatched)?;
        let expected = path.canonicalize().map_err(|_| unmatched())?;
        let http: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(2)))
            .timeout_global(Some(Duration::from_secs(12)))
            .build()
            .into();
        let root = http.get(format!("http://127.0.0.1:{port}/api/")).call().map_err(local_error)?;
        require_ok(&root)?;
        let server_id = root
            .headers()
            .get(SERVER_ID)
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_'))
            .map(str::to_owned)
            .ok_or_else(|| tl!("Writing library notes requires Zotero 10 or later.").to_owned())?;
        let mut client = Self {
            http,
            port,
            server_id,
            attachment: attachment.into(),
            parent: None,
            file: expected,
            tag: format!("pdfcraft-chat-{attachment}"),
            authorization: None,
            remembered: false,
        };
        client.parent = client.current_parent()?;
        Ok(client)
    }

    fn current_parent(&self) -> Result<Option<String>, String> {
        let item_path = format!("{ITEMS}/{}", self.attachment);
        let mut item = self.get(&item_path)?;
        if item.status().as_u16() == 404 {
            return Err(unmatched());
        }
        require_ok(&item)?;
        let item = decode(&mut item, 1024 * 1024)?;
        let data = &item["data"];
        if item["key"] != self.attachment
            || data["itemType"] != "attachment"
            || !matches!(data["linkMode"].as_str(), Some("imported_file" | "imported_url"))
            || data["deleted"] == 1
            || data["deleted"] == true
        {
            return Err(unmatched());
        }
        let parent = match data.get("parentItem") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::String(key)) if valid_key(key) => Some(key.clone()),
            _ => return Err(unreadable()),
        };
        let mut file = self.get(&format!("{item_path}/file/view/url"))?;
        require_ok(&file)?;
        let file = body(&mut file, 32 * 1024)?;
        let url = std::str::from_utf8(&file).ok().and_then(|s| Url::parse(s.trim()).ok()).ok_or_else(unmatched)?;
        if url.scheme() != "file"
            || url.host().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.to_file_path().ok().and_then(|p| p.canonicalize().ok()).as_ref() != Some(&self.file)
        {
            return Err(unmatched());
        }
        Ok(parent)
    }

    fn verify_attachment(&self) -> Result<(), String> {
        if self.current_parent()? == self.parent { Ok(()) } else { Err(unmatched()) }
    }

    pub(super) fn attachment_key(&self) -> &str {
        &self.attachment
    }

    pub(super) fn server_id(&self) -> &str {
        &self.server_id
    }

    pub(super) fn remembered_key(&self) -> Option<&str> {
        self.authorization.as_ref().filter(|_| self.remembered).map(|key| key.as_str())
    }

    pub(super) fn use_remembered_key(&mut self, key: Zeroizing<String>) {
        self.remembered = key.len() == 32 && key.bytes().all(|ch| ch.is_ascii_alphanumeric());
        self.authorization = self.remembered.then_some(key);
    }

    fn endpoint(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}/api/{path}", self.port)
    }

    fn checked(&self, response: Result<Reply, ureq::Error>) -> Result<Reply, String> {
        let response = response.map_err(local_error)?;
        if response.status().as_u16() == 412 || response.headers().get(SERVER_ID).and_then(|v| v.to_str().ok()) != Some(self.server_id.as_str()) {
            return Err(status_error(412));
        }
        Ok(response)
    }

    fn get(&self, path: &str) -> Result<Reply, String> {
        self.checked(self.http.get(self.endpoint(path)).header(SERVER_ID, self.server_id.as_str()).call())
    }

    /// Only an explicit connection request may open the desktop authorization dialog.
    pub(super) fn authorize(&mut self) -> Result<(), String> {
        self.authorization = None;
        self.remembered = false;
        let request = self
            .http
            .post(self.endpoint("local/authorize"))
            .header(SERVER_ID, self.server_id.as_str())
            .content_type("application/json")
            .config()
            .timeout_global(Some(Duration::from_secs(120)))
            .build();
        let mut response = self.checked(request.send(r#"{"appName":"PdfCraft AI"}"#))?;
        require_ok(&response)?;
        #[derive(Deserialize)]
        struct Authorization {
            key: String,
            remember: bool,
        }
        let bytes = Zeroizing::new(body(&mut response, 4096)?);
        let auth: Authorization = serde_json::from_slice(&bytes).map_err(|_| unreadable())?;
        let key = Zeroizing::new(auth.key);
        if key.len() != 32 || !key.bytes().all(|c| c.is_ascii_alphanumeric()) {
            return Err(unreadable());
        }
        self.authorization = Some(key);
        self.remembered = auth.remember;
        Ok(())
    }

    pub(super) fn notes(&self) -> Result<Vec<Note>, String> {
        self.verify_attachment()?;
        let mut notes = Vec::new();
        let mut size = 0;
        let mut start = 0;
        loop {
            // The tag is composed entirely of unreserved ASCII. Never follow Link or file redirects.
            let mut response =
                self.get(&format!("{ITEMS}?itemType=note&tag={}&limit={LIST_PAGE}&start={start}&sort=dateAdded&direction=asc", self.tag))?;
            require_ok(&response)?;
            let entries = decode(&mut response, 8 * 1024 * 1024)?;
            let entries = entries.as_array().ok_or_else(unreadable)?;
            for item in entries {
                let data = &item["data"];
                let matches_parent = match data.get("parentItem") {
                    None | Some(Value::Bool(false)) => self.parent.is_none(),
                    Some(Value::String(key)) => self.parent.as_ref() == Some(key),
                    _ => false,
                };
                if data["itemType"] != "note"
                    || !matches_parent
                    || !data["tags"].as_array().is_some_and(|tags| tags.iter().any(|t| t["tag"] == self.tag))
                {
                    continue;
                }
                let key = item["key"].as_str().filter(|key| valid_key(key)).ok_or_else(unreadable)?;
                let html = data["note"].as_str().ok_or_else(unreadable)?;
                size += html.len();
                if size > MAX_NOTES_BYTES {
                    return Err(tl!("This conversation is too large to load from the library.").into());
                }
                notes.push(Note { key: key.into(), html: html.into() });
            }
            if entries.len() < LIST_PAGE {
                return Ok(notes);
            }
            start += entries.len();
            if start >= 16384 {
                return Err(tl!("This conversation is too large to load from the library.").into());
            }
        }
    }

    /// Check for an occupied key, including trashed items, and condition the insert on that
    /// same library version. An intervening edit cannot turn a create into an overwrite.
    pub(super) fn create_note(&self, key: &str, html: &str) -> Result<CreateResult, String> {
        if !valid_key(key) {
            return Err(unreadable());
        }
        let key_text = self.authorization.as_ref().ok_or_else(|| status_error(401))?;
        let mut auth = HeaderValue::from_str(key_text).map_err(|_| unreadable())?;
        auth.set_sensitive(true);
        let mut lookup = self.get(&format!("{ITEMS}?itemKey={key}&format=keys&includeTrashed=1"))?;
        require_ok(&lookup)?;
        let version =
            lookup.headers().get("Last-Modified-Version").and_then(|h| h.to_str().ok()).and_then(|s| s.parse::<u64>().ok()).ok_or_else(unreadable)?;
        let found = body(&mut lookup, 1024)?;
        match std::str::from_utf8(&found).ok().map(str::trim) {
            Some("") => {}
            Some(existing) if existing == key => return Ok(CreateResult::Exists),
            _ => return Err(unreadable()),
        }
        self.verify_attachment()?;
        let mut note = json!({"key": key, "itemType": "note", "note": html, "tags": [{"tag": self.tag}]});
        if let Some(parent) = &self.parent {
            note["parentItem"] = json!(parent);
        }
        let batch = serde_json::to_vec(&[note]).map_err(|_| unreadable())?;
        let request = self
            .http
            .post(self.endpoint(ITEMS))
            .content_type("application/json")
            .header(SERVER_ID, self.server_id.as_str())
            .header("Zotero-API-Key", auth)
            .header("If-Unmodified-Since-Version", version.to_string());
        let mut response = self.checked(request.send(batch.as_slice()))?;
        require_ok(&response)?;
        let saved = decode(&mut response, 1024 * 1024)?;
        if saved["successful"]["0"]["key"] == key || saved["success"]["0"] == key {
            Ok(CreateResult::Created)
        } else if saved["unchanged"]["0"] == key {
            Ok(CreateResult::Exists)
        } else if let Some(code) = saved["failed"]["0"]["code"].as_u64().and_then(|c| u16::try_from(c).ok()) {
            Err(status_error(code))
        } else {
            Err(unreadable())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::thread;

    // All requests and fixtures in these tests use an ephemeral port and generated documents.
    fn exchange(listener: &TcpListener, status: &str, headers: &str, reply: &str) -> (String, Vec<u8>) {
        let (mut socket, _) = listener.accept().unwrap();
        let mut input = BufReader::new(&socket);
        let mut request = String::new();
        let mut line = String::new();
        let mut length = 0;
        while input.read_line(&mut line).unwrap() > 0 && line != "\r\n" {
            if let Some((_, value)) = line.split_once(':').filter(|(k, _)| k.eq_ignore_ascii_case("Content-Length")) {
                length = value.trim().parse().unwrap();
            }
            request.push_str(&line);
            line.clear();
        }
        let mut payload = vec![0; length];
        input.read_exact(&mut payload).unwrap();
        write!(socket, "HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{reply}", reply.len()).unwrap();
        (request, payload)
    }

    #[test]
    fn reads_only_matching_child_notes_and_conditionally_inserts_without_overwriting() {
        const INSTANCE: &str = "Zotero-Server-ID: test-instance\r\n";
        const VERSION: &str = "Zotero-Server-ID: test-instance\r\nLast-Modified-Version: 48\r\n";
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let root = std::env::temp_dir().join(format!("pdfcraft-library-test-{}-{port}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let storage = root.join("storage").join("ABCD2345");
        fs::create_dir_all(&storage).unwrap();
        let path = storage.join("测试 Paper.pdf");
        fs::write(&path, b"generated fixture").unwrap();
        let local_url = Url::from_file_path(&path).unwrap().to_string();
        let test_key = "s".repeat(32);
        let authorization = json!({"key":test_key,"remember":false}).to_string();
        let worker = thread::spawn(move || {
            exchange(&listener, "200 OK", INSTANCE, "{}");
            let attachment = json!({"key":"ABCD2345","data":{"itemType":"attachment","linkMode":"imported_file","parentItem":"PARE2345"}});
            let (lookup, _) = exchange(&listener, "200 OK", INSTANCE, &attachment.to_string());
            assert!(lookup.starts_with("GET /api/users/0/items/ABCD2345 "));
            assert!(lookup.to_ascii_lowercase().contains("zotero-server-id: test-instance"));
            let (file, _) = exchange(&listener, "200 OK", INSTANCE, &local_url);
            assert!(file.starts_with("GET /api/users/0/items/ABCD2345/file/view/url "));
            exchange(&listener, "200 OK", INSTANCE, &attachment.to_string());
            exchange(&listener, "200 OK", INSTANCE, &local_url);
            let note = |parent, tag, text| json!({"key":"JKLM2345","data":{"itemType":"note","parentItem":parent,"tags":[{"tag":tag}],"note":text}});
            let notes = json!([
                note("PARE2345", "pdfcraft-chat-ABCD2345", "first"),
                note("EFGH2345", "pdfcraft-chat-ABCD2345", "foreign"),
                note("PARE2345", "pdfcraft-chat-BCDE2345", "other PDF")
            ]);
            let (read, _) = exchange(&listener, "200 OK", INSTANCE, &notes.to_string());
            assert!(read.contains("tag=pdfcraft-chat-ABCD2345"));
            assert!(!read.to_ascii_lowercase().contains("zotero-api-key"));
            let (auth, _) = exchange(&listener, "200 OK", INSTANCE, &authorization);
            assert!(auth.starts_with("POST /api/local/authorize "));
            let (lookup, _) = exchange(&listener, "200 OK", VERSION, "");
            assert!(lookup.contains("includeTrashed=1"));
            exchange(&listener, "200 OK", INSTANCE, &attachment.to_string());
            exchange(&listener, "200 OK", INSTANCE, &local_url);
            let (write, bytes) = exchange(&listener, "200 OK", INSTANCE, r#"{"successful":{"0":{"key":"JKLM2345"}}}"#);
            assert!(write.to_ascii_lowercase().contains("if-unmodified-since-version: 48"));
            assert!(write.to_ascii_lowercase().contains("zotero-api-key: "));
            let value: Value = serde_json::from_slice(&bytes).unwrap();
            assert_eq!(value[0]["parentItem"], "PARE2345");
            assert_eq!(value[0]["note"], "<p>second</p>");
            exchange(&listener, "200 OK", VERSION, "JKLM2345\n");
            exchange(&listener, "200 OK", VERSION, "");
            let mut moved = attachment.clone();
            moved["data"]["parentItem"] = json!("NEWP2345");
            exchange(&listener, "200 OK", INSTANCE, &moved.to_string());
            exchange(&listener, "200 OK", INSTANCE, &local_url);
            let (next, _) = exchange(&listener, "200 OK", "Zotero-Server-ID: another-profile\r\n", "[]");
            assert!(next.starts_with("GET "), "no write to the previous parent");
        });
        let mut client = Zotero::discover_at(&path, port).unwrap();
        let notes = client.notes().unwrap();
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].html, "first");
        assert!(client.create_note("JKLM2345", "<p>second</p>").is_err());
        client.authorize().unwrap();
        assert_eq!(client.remembered_key(), None);
        assert!(!format!("{client:?}").contains(&test_key));
        assert_eq!(client.create_note("JKLM2345", "<p>second</p>").unwrap(), CreateResult::Created);
        assert_eq!(client.create_note("JKLM2345", "<p>second</p>").unwrap(), CreateResult::Exists);
        assert!(client.create_note("NEWK2345", "<p>Moved</p>").is_err(), "a reparented PDF must be resolved again");
        assert!(client.notes().is_err(), "a different local database must not supply conversation data");
        worker.join().unwrap();
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn file_resolution_does_not_follow_a_redirect_or_accept_another_stored_file() {
        for redirect in [true, false] {
            let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let root = std::env::temp_dir().join(format!("pdfcraft-library-mismatch-{}-{port}", std::process::id()));
            fs::create_dir(&root).unwrap();
            let storage = root.join("storage/ABCD2345");
            fs::create_dir_all(&storage).unwrap();
            let path = storage.join("Paper.pdf");
            fs::write(&path, b"our sample").unwrap();
            let other = root.join("Paper.pdf");
            fs::write(&other, b"same name").unwrap();
            let other_url = Url::from_file_path(other).unwrap().to_string();
            let worker = thread::spawn(move || {
                let headers = "Zotero-Server-ID: fixture\r\n";
                exchange(&listener, "200 OK", headers, "{}");
                exchange(&listener, "200 OK", headers, r#"{"key":"ABCD2345","data":{"itemType":"attachment","linkMode":"imported_file"}}"#);
                if redirect {
                    exchange(&listener, "302 Found", &format!("{headers}Location: {other_url}\r\n"), "");
                } else {
                    exchange(&listener, "200 OK", headers, &other_url);
                }
            });
            assert!(Zotero::discover_at(&path, port).is_err());
            worker.join().unwrap();
            fs::remove_dir_all(root).unwrap();
        }
    }
}
