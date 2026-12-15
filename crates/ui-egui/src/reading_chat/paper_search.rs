//! Search Crossref's public bibliographic index using only the reader's explicit query.
use std::collections::HashSet;
use std::time::Duration;

use serde::Deserialize;
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;

const WORKS: &str = "https://api.crossref.org/works";
const MAX_QUERY_CHARS: usize = 512;
const MAX_RESULTS: usize = 5;
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Envelope {
    message: Items,
}

#[derive(Deserialize)]
struct Items {
    items: Vec<Work>,
}

#[derive(Deserialize)]
struct Work {
    #[serde(rename = "DOI")]
    doi: Option<String>,
    title: Option<Vec<String>>,
    author: Option<Vec<Author>>,
    issued: Option<Issued>,
}

#[derive(Deserialize)]
struct Author {
    given: Option<String>,
    family: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Issued {
    #[serde(rename = "date-parts")]
    parts: Vec<Vec<Option<u32>>>,
}

pub(super) fn search(query: &str) -> Result<String, String> {
    let client = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().root_certs(RootCerts::PlatformVerifier).build())
        .timeout_connect(Some(Duration::from_secs(6)))
        .timeout_global(Some(Duration::from_secs(15)))
        .max_redirects(0)
        .http_status_as_error(false)
        .build()
        .into();
    let url = Url::parse(WORKS).map_err(|_| unavailable())?;
    search_with(query, url, &client)
}

fn unavailable() -> String {
    tl!("Could not reach Crossref. Check your connection and try again.").to_string()
}

fn transport(error: ureq::Error) -> String {
    match error {
        ureq::Error::Timeout(_) => tl!("The paper search timed out. Try again.").to_string(),
        ureq::Error::BodyExceedsLimit(_) => tl!("The paper search response was too large. Try a narrower search.").to_string(),
        _ => unavailable(),
    }
}

fn search_with(query: &str, mut url: Url, client: &ureq::Agent) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err(tl!("Enter keywords after /search.").to_string());
    }
    if query.chars().nth(MAX_QUERY_CHARS).is_some() {
        return Err(tl!("Use at most 512 characters for a paper search.").to_string());
    }
    url.query_pairs_mut()
        .append_pair("query.bibliographic", query)
        .append_pair("filter", "type:journal-article,type:proceedings-article,type:posted-content")
        .append_pair("rows", &MAX_RESULTS.to_string())
        .append_pair("select", "DOI,title,author,issued");
    let mut response =
        client.get(url.as_str()).header("Accept", "application/json").header("User-Agent", "PdfCraft-ReadingAssistant").call().map_err(transport)?;
    let status = response.status();
    if status.as_u16() == 429 {
        return Err(tl!("Crossref is receiving too many requests. Try again later.").to_string());
    }
    if !status.is_success() {
        return Err(format!("{} (HTTP {})", tl!("Crossref could not complete the paper search."), status.as_u16()));
    }
    let bytes = response.body_mut().with_config().limit(MAX_BYTES).read_to_vec().map_err(transport)?;
    let data: Envelope = serde_json::from_slice(&bytes).map_err(|_| tl!("Crossref returned an unreadable response.").to_string())?;
    if data.message.items.is_empty() {
        return Err(tl!("No matching papers were found in Crossref.").to_string());
    }
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    for work in data.message.items {
        let Some(doi) = work.doi.as_deref().and_then(doi_url) else { continue };
        let Some(title) = work.title.as_deref().and_then(|titles| titles.iter().map(|s| title_text(s)).find(|s| !s.is_empty())) else { continue };
        if !seen.insert(doi.as_str().to_ascii_lowercase()) {
            continue;
        }
        let mut names = work.author.iter().flatten().filter_map(Author::display_name);
        let mut authors = names.by_ref().take(4).collect::<Vec<_>>().join(", ");
        if authors.is_empty() {
            authors = tl!("Authors unavailable").to_string();
        } else if names.next().is_some() {
            authors.push_str(", et al.");
        }
        let year = work
            .issued
            .and_then(|d| d.parts.first()?.first().copied().flatten())
            .filter(|y| (1..=9999).contains(y))
            .map_or_else(|| tl!("Year unavailable").to_string(), |y| y.to_string());
        entries.push(format!("- [{title}](<{doi}>) — {authors} · {year}"));
        if entries.len() == MAX_RESULTS {
            break;
        }
    }
    if entries.is_empty() {
        return Err(tl!("Crossref returned no records with a usable title and DOI.").to_string());
    }
    Ok(format!("**{}**\n\n{}", tl!("Papers from Crossref"), entries.join("\n\n")))
}

impl Author {
    fn display_name(&self) -> Option<String> {
        let personal = [self.given.as_deref(), self.family.as_deref()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        let name = if personal.trim().is_empty() { self.name.as_deref()? } else { &personal };
        let name = plain_markdown(name, 96);
        (!name.is_empty()).then_some(name)
    }
}

/// Crossref may include inline XML in a deposited title (italics, subscripts or MathML).
fn title_text(raw: &str) -> String {
    if raw.contains(['<', '&']) {
        let xml = format!("<title xmlns:jats='http://jats.nlm.nih.gov' xmlns:mml='http://www.w3.org/1998/Math/MathML'>{raw}</title>");
        if let Ok(doc) = roxmltree::Document::parse(&xml) {
            let text: String = doc.descendants().filter(|n| n.is_text()).filter_map(|n| n.text()).collect();
            return plain_markdown(&text, 512);
        }
    }
    plain_markdown(raw, 512)
}

/// Display deposited metadata as a single plain-text line inside Markdown.
fn plain_markdown(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = line.chars().filter(|c| !c.is_control());
    let mut out: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    craft_markdown::escape(&out)
}

fn doi_url(raw: &str) -> Option<Url> {
    let doi = raw.trim();
    let (prefix, suffix) = doi.strip_prefix("10.")?.split_once('/')?;
    if doi.len() > pdfcraft_engine::links::MAX_DOCUMENT_URL
        || !prefix.split('.').all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        || suffix.is_empty()
        || doi.chars().any(|c| c.is_whitespace() || c.is_control())
        || suffix.split('/').any(|part| matches!(part, "." | ".."))
    {
        return None;
    }
    let mut url = Url::parse("https://doi.org/").ok()?;
    url.path_segments_mut().ok()?.pop_if_empty().extend(doi.split('/'));
    (url.as_str().len() <= pdfcraft_engine::links::MAX_DOCUMENT_URL).then_some(url)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::thread;

    fn exchange(query: &str, status: &str, body: Vec<u8>) -> (Result<String, String>, String) {
        let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = Url::parse(&format!("http://{}/works", server.local_addr().unwrap())).unwrap();
        let status = status.to_owned();
        let served = thread::spawn(move || {
            let (mut socket, _) = server.accept().unwrap();
            let mut input = BufReader::new(&socket);
            let mut request = String::new();
            while !request.ends_with("\r\n\r\n") {
                if input.read_line(&mut request).unwrap() == 0 {
                    break;
                }
            }
            write!(socket, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            // A client rejecting a large response can close without draining it.
            let _ = socket.write_all(&body);
            request
        });
        let agent = ureq::Agent::config_builder().proxy(None).http_status_as_error(false).build().into();
        (search_with(query, url, &agent), served.join().unwrap())
    }

    #[test]
    fn searches_only_for_the_explicit_terms_and_links_to_resolvable_papers() {
        let body = json!({"message":{"items":[
            {"title":["Incomplete entry"]},
            {"DOI":"10.5555/one(2)?x#y","title":["A <i>mixed</i> \n[title]"],"issued":{"date-parts":[[2024]]},
             "author":[{"given":"An","family":"Example"},{"name":"Synthetic Group"}]},
            {"DOI":"10.5555/ONE(2)?X#Y","title":["Duplicate"]},
            {"DOI":"10.5555/next","title":["Second paper"]},
            {"DOI":"https://example.invalid/not-a-doi","title":["Unusable record"]}
        ]}});
        let terms = "C++ 中文 & path/one?type=wrong";
        let (answer, request) = exchange(terms, "200 OK", serde_json::to_vec(&body).unwrap());
        let target = request.lines().next().unwrap().split_whitespace().nth(1).unwrap();
        let parsed = Url::parse(&format!("http://localhost{target}")).unwrap();
        let pairs = parsed.query_pairs().collect::<std::collections::BTreeMap<_, _>>();
        assert_eq!(parsed.path(), "/works");
        assert_eq!(pairs["query.bibliographic"], terms);
        assert_eq!(pairs.len(), 4, "the other request parameters are the metadata field, type and size constraints");
        assert!(!request.to_ascii_lowercase().contains("authorization:"));
        let answer = answer.unwrap();
        assert!(answer.contains("An Example, Synthetic Group") && answer.contains("2024"));
        let flow = craft_markdown::parse(&answer);
        let mut links = flow
            .blocks
            .iter()
            .filter_map(|b| match b {
                craft_flow::FBlock::Para(p) => Some(&p.inlines),
                _ => None,
            })
            .flatten()
            .filter_map(|i| match i {
                craft_flow::Inline::Text(label, fmt) => Some((label.as_str(), fmt.link.as_deref()?)),
                _ => None,
            });
        assert_eq!(links.next(), Some(("A mixed [title]", "https://doi.org/10.5555/one(2)%3Fx%23y")));
        assert_eq!(links.next(), Some(("Second paper", "https://doi.org/10.5555/next")));
        assert!(links.next().is_none());
        assert!(answer.contains("Second paper") && answer.contains("Year unavailable"));
        assert!(!answer.contains("Duplicate") && !answer.contains("Unusable record") && !answer.contains("Incomplete entry"));
    }

    #[test]
    fn empty_results_and_failed_searches_explain_which_occurred() {
        let empty = br#"{"message":{"items":[]}}"#.to_vec();
        assert!(exchange("topic", "200 OK", empty).0.unwrap_err().contains("No matching papers"));
        let incomplete = br#"{"message":{"items":[{"DOI":"10.5555/missing-title"}]}}"#.to_vec();
        assert!(exchange("topic", "200 OK", incomplete).0.unwrap_err().contains("usable title and DOI"));
        assert!(exchange("topic", "429 Too Many Requests", vec![]).0.unwrap_err().contains("too many requests"));
        let error = exchange("topic", "503 Service Unavailable", b"private server diagnostic".to_vec()).0.unwrap_err();
        assert!(error.contains("503") && !error.contains("private server diagnostic"));
        assert!(exchange("topic", "200 OK", b"incomplete JSON".to_vec()).0.unwrap_err().contains("unreadable response"));
        assert!(exchange("topic", "200 OK", vec![b' '; MAX_BYTES as usize + 1]).0.unwrap_err().contains("too large"));
        assert!(search("").unwrap_err().contains("keywords"));
        assert!(search(&"词".repeat(MAX_QUERY_CHARS + 1)).unwrap_err().contains("512"));
    }

    #[test]
    fn a_server_that_never_sends_headers_reports_a_timeout() {
        let idle = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let url = Url::parse(&format!("http://{}/works", idle.local_addr().unwrap())).unwrap();
        let agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_millis(100))).build().into();
        assert!(search_with("paper", url, &agent).unwrap_err().contains("timed out"));
    }
}
