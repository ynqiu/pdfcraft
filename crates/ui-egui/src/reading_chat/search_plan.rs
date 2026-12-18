//! Ask the selected model which evidence the current reading question needs.
use serde::Deserialize;
use std::borrow::Cow;
use std::net::{IpAddr, Ipv4Addr};
use std::path::PathBuf;
use url::{Host, Url};

use super::{Reply, ollama::Message};

const LOCAL_PATH: &str = "[local file path]";
const MAX_PLAN_BYTES: usize = 4 * 1024;
const MAX_SEARCH_CHARS: usize = 512;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Plan {
    pub(super) local: bool,
    // A plan must explicitly supply a query or null.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    pub(super) web: Option<String>,
}

pub(super) fn messages(question: &str) -> Vec<Message> {
    let instruction = concat!(
        "Choose evidence sources for a PDF reading assistant. The next message is the reader's question, in any language. ",
        "Return only JSON of the form {\"local\":false,\"web\":null}. Do not answer the question or call tools. ",
        "For an explanation, summary, translation or comparison using the currently open PDF, use local=false and web=null. ",
        "Use local=true when asked to find or read other files, a directory, notes, or a file on this computer. ",
        "A [local file path] marker means the reader mentioned a path. ",
        "Use web for an internet lookup, checking external sources, current information, or a question that requires up-to-date facts. ",
        "Set web to a concise standalone public search query in the reader's language. You may combine local and web when needed. ",
        "Never put local paths, private filenames, internal project identifiers, credentials, or personal details in web. ",
        "If no meaningful public query can be formed from this question, use web=null. ",
        "Respect requests to work offline, use just the document, or avoid local files. ",
        "例如「总结本页」无需检索，「找我电脑里的文献」需要本地检索，「上网核实今年的数据」需要联网检索。"
    );
    vec![Message::system(instruction), Message::user(without_paths(question).into_owned())]
}

fn invalid() -> String {
    tl!("The model returned an invalid search plan.").to_owned()
}

pub(super) fn parse(reply: &str) -> Reply<Plan> {
    if reply.len() > MAX_PLAN_BYTES {
        return Err(invalid());
    }
    let reply = reply.trim();
    let json = if reply.starts_with("```") {
        let (fence, rest) = reply.split_once('\n').ok_or_else(invalid)?;
        if !matches!(fence.trim_end(), "```" | "```json") {
            return Err(invalid());
        }
        rest.strip_suffix("```").ok_or_else(invalid)?.trim()
    } else {
        reply
    };
    if !json.starts_with('{') {
        return Err(invalid());
    }
    let mut plan: Plan = serde_json::from_str(json).map_err(|_| invalid())?;
    // Keep the local request when an otherwise usable plan offers a private web query.
    plan.web = plan.web.as_deref().and_then(public_query).map(str::to_owned);
    Ok(plan)
}

/// Also used for automatic search when the model returns no usable plan.
pub(super) fn public_query(query: &str) -> Option<&str> {
    let query = query.trim();
    if query.is_empty() || query.chars().nth(MAX_SEARCH_CHARS).is_some() || query.chars().any(char::is_control) || path_start(query).is_some() {
        return None;
    }
    let lower = query.to_ascii_lowercase();
    let private =
        [LOCAL_PATH, "@", "bearer ", "github_pat_", "ghp_", "api_key=", "api-key=", "access_token=", "password=", "token=", "-----begin private key"];
    let secret_key = lower.split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_')).any(|word| word.starts_with("sk-"));
    let private_url = lower.split(|c: char| c.is_whitespace() || "，。；！？、（）()<>「」“”‘’\"".contains(c)).any(private_address);
    (!secret_key && !private_url && !private.iter().any(|s| lower.contains(s))).then_some(query)
}

/// Query parameters and fragments can hold one-time links even on a public website.
/// This inspects URL syntax only; it never resolves a host or contacts the address.
fn private_address(token: &str) -> bool {
    let token = token.trim_matches([',', ';', '\'', '`']);
    if let Ok(ip) = token.parse::<IpAddr>() {
        return private_ip(ip);
    }
    let address = if let Some((prefix, address)) = token.split_once("://") {
        let scheme = prefix.rsplit(|c: char| !c.is_ascii_alphabetic()).next();
        if !matches!(scheme, Some("http" | "https")) {
            return true;
        }
        address
    } else {
        let authority = token.split(['/', '?', '#']).next().unwrap_or_default();
        let host = authority.split(':').next().unwrap_or_default().trim_end_matches('.');
        if !host.contains('.') && host != "localhost" && !authority.starts_with('[') {
            return false;
        }
        token
    };
    let Ok(url) = Url::parse(&format!("https://{address}")) else { return true };
    if url.query().is_some() || url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
        return true;
    }
    match url.host() {
        Some(Host::Ipv4(v4)) => private_ipv4(v4),
        Some(Host::Ipv6(v6)) => private_ip(IpAddr::V6(v6)),
        Some(Host::Domain(host)) => {
            let host = host.trim_end_matches('.');
            !host.contains('.')
                || [".local", ".localdomain", ".localhost", ".internal", ".intranet", ".lan", ".home", ".corp", ".home.arpa"]
                    .iter()
                    .any(|suffix| host.ends_with(suffix))
                || host == "home.arpa"
        }
        None => true,
    }
}

fn private_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => private_ipv4(ip),
        IpAddr::V6(ip) => {
            ip.to_ipv4_mapped().is_some_and(private_ipv4)
                || ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_unique_local()
                || ip.is_unicast_link_local()
                || ip.is_multicast()
        }
    }
}

fn private_ipv4(ip: Ipv4Addr) -> bool {
    let [first, second, ..] = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || first == 0
        || first >= 240
        || (first == 100 && (64..128).contains(&second))
}

/// Detect a mention even when a name containing unquoted spaces needs the explicit picker.
pub(super) fn has_path(question: &str) -> bool {
    path_start(question).is_some()
}

/// A quoted path ends at its closing quote. For an unquoted path with spaces, the rest
/// of the line is ambiguous; omit it rather than passing a private filename to a planner.
fn without_paths(input: &str) -> Cow<'_, str> {
    let Some(mut start) = path_start(input) else { return Cow::Borrowed(input) };
    let mut out = String::new();
    let mut rest = input;
    loop {
        let before = &rest[..start];
        out.push_str(before);
        out.push_str(LOCAL_PATH);
        let end_quote = closing_quote(before);
        let tail = &rest[start..];
        let Some(end) = tail.find(|c| Some(c) == end_quote || c == '\n') else { break };
        rest = &tail[end..];
        let Some(next) = path_start(rest) else {
            out.push_str(rest);
            break;
        };
        start = next;
    }
    Cow::Owned(out)
}

fn closing_quote(before: &str) -> Option<char> {
    match before.chars().next_back() {
        Some('"') => Some('"'),
        Some('\'') => Some('\''),
        Some('`') => Some('`'),
        Some('“') => Some('”'),
        Some('‘') => Some('’'),
        Some('「') => Some('」'),
        Some('『') => Some('』'),
        _ => None,
    }
}

/// Candidate grants come from the reader's own text. No path is opened or resolved here.
pub(super) fn mentioned_paths(question: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut rest = question;
    while let Some(start) = path_start(rest) {
        let tail = &rest[start..];
        let quote = closing_quote(&rest[..start]);
        let delimiter = |c: char| c.is_whitespace() || "，。；！？、,;)]}".contains(c);
        let end = if let Some(quote) = quote {
            let Some(end) = tail.find(quote) else { break };
            end
        } else {
            tail.find(delimiter).unwrap_or(tail.len())
        };
        let raw = &tail[..end];
        rest = &tail[end..];
        if raw.is_empty() {
            break;
        }
        // In an unquoted path containing spaces this first token may be an ancestor
        // directory. Leave ambiguous grants to the explicit file/folder picker.
        if quote.is_none() && rest.starts_with(char::is_whitespace) && !raw.ends_with('/') && std::path::Path::new(raw).extension().is_none() {
            continue;
        }
        let path = if let Some(relative) = raw.strip_prefix("~/") {
            std::env::home_dir().map(|home| home.join(relative))
        } else if raw.get(..5).is_some_and(|s| s.eq_ignore_ascii_case("file:")) {
            url::Url::parse(raw).ok().and_then(|url| url.to_file_path().ok())
        } else {
            Some(PathBuf::from(raw))
        };
        if let Some(path) = path.filter(|path| path.is_absolute())
            && !paths.contains(&path)
        {
            paths.push(path);
        }
    }
    paths
}

fn path_start(text: &str) -> Option<usize> {
    let mut prev = None::<char>;
    for (pos, c) in text.char_indices() {
        let tail = &text[pos..];
        let bytes = tail.as_bytes();
        let boundary = prev.is_none_or(|p| !p.is_ascii_alphanumeric() && !matches!(p, '/' | '_' | '.' | '-'));
        // An http(s) URL can contain a path; its two slashes after the scheme do not name a local file.
        let unix = c == '/' && !(tail.starts_with("//") && prev == Some(':')) && tail[1..].chars().next().is_some_and(|n| !n.is_whitespace());
        let drive = c.is_ascii_alphabetic() && bytes.get(1) == Some(&b':') && matches!(bytes.get(2), Some(b'/' | b'\\'));
        if boundary
            && (unix
                || drive
                || tail.starts_with("\\\\")
                || tail.starts_with("~/")
                || tail.starts_with("$HOME/")
                || tail.starts_with("../")
                || tail.starts_with("./")
                || tail.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("file:/")))
        {
            return Some(pos);
        }
        prev = Some(c);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_planner_gets_the_question_without_paths_or_directory_names() {
        let question = "比较“/Users/reader/Private notes/春季研究.pdf”和 `C:\\Users\\Reader\\secret.txt`，再联网查论文的 DOI";
        let conversation = messages(question);
        let sent = &conversation.last().unwrap().content;
        assert!(sent.contains("比较") && sent.contains("再联网查论文的 DOI"));
        assert_eq!(sent.matches(LOCAL_PATH).count(), 2);
        for part in ["Users", "Private notes", "春季研究", "Reader", "secret.txt"] {
            assert!(!sent.contains(part));
        }
        assert_eq!(without_paths("Read ~/My Folder/notes.txt"), format!("Read {LOCAL_PATH}"));
        assert_eq!(without_paths("Search https://docs.example.org/topic/one"), "Search https://docs.example.org/topic/one");
        assert_eq!(without_paths("Open file:///home/reader/test\n继续"), format!("Open {LOCAL_PATH}\n继续"));
    }

    #[test]
    fn path_candidates_respect_quotes_and_do_not_offer_an_ambiguous_parent_folder() {
        let home = std::env::home_dir().unwrap();
        let expected = vec![home.join("Private notes/abc.pdf"), home.join("notes.md")];
        assert_eq!(mentioned_paths(r#"Compare "~/Private notes/abc.pdf" with ~/notes.md please"#), expected);
        assert!(has_path("Read ~/Private notes/abc.pdf") && mentioned_paths("Read ~/Private notes/abc.pdf").is_empty());
        assert!(mentioned_paths("Compare https://example.org/book/part with this PDF").is_empty());
    }

    #[test]
    fn a_public_query_can_cite_public_sites_but_cannot_send_private_networks_or_link_tokens() {
        for question in [
            "联网查https://192.168.42.7/reports",
            "search http://[::ffff:10.2.3.4]/news",
            "http://intranet/reports",
            "metrics.home.arpa",
            "test: https://host.internal.",
            "router.local:8080/papers",
            "docs.example.org/file?sig=one-time",
            "https://example.org/file#private-id",
            "http://reader:password@example.org/",
            "a ULA fd00::3",
        ] {
            assert!(public_query(question).is_none(), "{question}");
        }
        for question in
            ["RFC 9110 site:ietf.org", "search https://www.rfc-editor.org/rfc/rfc9110", "What is multi-task-learning?", "Look up recent research."]
        {
            assert_eq!(public_query(question), Some(question));
        }
    }

    #[test]
    fn accepts_only_a_single_plan_and_keeps_private_queries_off_the_web() {
        let p = parse("```json\n{\"local\":true,\"web\":\"公开的引力波论文\"}\n```").unwrap();
        assert!(p.local && p.web.as_deref() == Some("公开的引力波论文"));
        for query in ["/Users/reader/paper", "Visit file:///etc/hosts", "email person@example.org", "api_key=private", "C:\\Users\\file.txt"] {
            let p = parse(&serde_json::json!({"local":true,"web":query}).to_string()).unwrap();
            assert!(p.local && p.web.is_none());
        }
        for bad in ["Sure! {\"local\":true}", "[true,null]", "{\"local\":true}", "{\"local\":\"true\"}", "{\"local\":true,\"extra\":\"read\"}"] {
            assert!(parse(bad).is_err());
        }
        assert!(parse(&" ".repeat(MAX_PLAN_BYTES + 1)).is_err());
    }
}
