//! The text of a Zotero note stays readable. Its page link carries only the information
//! needed to restore the exchange on another computer, including the original document revision.
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use roxmltree::{Document, Node, ParsingOptions};
use serde::{Deserialize, Serialize};

use super::archive::ArchivedTurn;
use super::zotero_client::Note;

const MARKER: &str = "#pdfcraft-chat-v1-";

#[derive(Serialize, Deserialize)]
struct Position {
    id: String,
    created_ms: i64,
    page: usize,
    label: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    document: bool,
    selected: bool,
    page_text: bool,
    image: bool,
    revision: String,
    local: bool,
    passage_start: Option<[f32; 2]>,
}

pub(super) fn encode(turn: &ArchivedTurn, attachment: &str) -> Result<String, String> {
    turn.validate().map_err(|e| e.to_string())?;
    let page = turn.page.checked_add(1).ok_or_else(invalid_note)?;
    let metadata = Position {
        id: turn.id.clone(),
        created_ms: turn.created_ms,
        page: turn.page,
        label: turn.label.clone(),
        document: turn.document,
        selected: turn.selected,
        page_text: turn.page_text,
        image: turn.image,
        revision: turn.revision.clone(),
        local: turn.local,
        passage_start: turn.passage_start,
    };
    let metadata = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&metadata).map_err(|_| invalid_note())?);
    let scope = if turn.document { tl!("Full document").to_owned() } else { crate::i18n::fmt(tl!("Page {label}"), &[("label", &turn.label)]) };
    Ok(format!(
        "<div><blockquote><p>{}</p></blockquote><p>{}</p><p><a href=\"zotero://open-pdf/library/items/{attachment}?page={page}{MARKER}{metadata}\">PdfCraft AI · {}</a></p></div>",
        escaped(&turn.question)?,
        escaped(&turn.answer)?,
        escaped(&scope)?
    ))
}

fn invalid_note() -> String {
    tl!("This reading note could not be restored. Its original in Zotero is unchanged.").to_owned()
}

/// Escape question, answer and label as inert text. An explicit break also preserves empty lines.
fn escaped(text: &str) -> Result<String, String> {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\n' => out.push_str("<br/>"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..='\u{10ffff}' => out.push(c),
            _ => return Err(tl!("This exchange contains characters that cannot be written in a Zotero note.").to_owned()),
        }
    }
    Ok(out)
}

/// No nodes are interpreted as HTML by the reader. Inline formatting within typed sentences
/// can change in Zotero without losing the text, and adjoined paragraphs retain line breaks.
fn paragraph_text(node: Node<'_, '_>) -> String {
    let mut out = String::new();
    for n in node.descendants() {
        if n.has_tag_name("br") {
            out.push('\n');
        } else if n.is_text() {
            out.push_str(n.text().unwrap_or_default());
        }
    }
    out
}

pub(super) fn decode(note: &Note, attachment: &str) -> Result<Option<ArchivedTurn>, String> {
    if !note.html.contains(MARKER) {
        return Ok(None);
    }
    // The local editor can reserialize XHTML empty elements and use this named HTML entity.
    let wrapped = format!("<root>{}</root>", note.html.replace("<br>", "<br/>").replace("&nbsp;", "&#160;"));
    let options = ParsingOptions { nodes_limit: 500_000, ..Default::default() };
    let doc = Document::parse_with_options(&wrapped, options).map_err(|_| invalid_note())?;
    let start = format!("zotero://open-pdf/library/items/{attachment}?page=");
    let Some((link, page, metadata)) = doc.descendants().filter(|n| n.has_tag_name("a")).find_map(|n| {
        let (page, meta) = n.attribute("href")?.strip_prefix(&start)?.split_once(MARKER)?;
        Some((n, page, meta))
    }) else {
        return Ok(None);
    };
    let bytes = URL_SAFE_NO_PAD.decode(metadata).map_err(|_| invalid_note())?;
    let at: Position = serde_json::from_slice(&bytes).map_err(|_| invalid_note())?;
    if page.parse::<usize>().ok().zip(at.page.checked_add(1)).is_none_or(|(link_page, saved_page)| link_page != saved_page) {
        return Err(invalid_note());
    }
    // Zotero surrounds notes with its own schema-version wrapper. Use the footer paragraph's
    // siblings instead of relying on a specific nesting depth or translated heading text.
    let footer = link.ancestors().find(|n| n.has_tag_name("p")).ok_or_else(invalid_note)?;
    let mut blocks = footer.parent().ok_or_else(invalid_note)?.children().filter(|n| n.is_element()).take_while(|n| *n != footer);
    let question = blocks.find(|n| n.has_tag_name("blockquote")).ok_or_else(invalid_note)?;
    let question = question.children().filter(|n| n.has_tag_name("p")).map(paragraph_text).collect::<Vec<_>>().join("\n");
    let answer = blocks.map(paragraph_text).collect::<Vec<_>>().join("\n");
    let turn = ArchivedTurn {
        id: at.id,
        created_ms: at.created_ms,
        question,
        answer,
        page: at.page,
        label: at.label,
        document: at.document,
        selected: at.selected,
        page_text: at.page_text,
        image: at.image,
        revision: at.revision,
        local: at.local,
        passage_start: at.passage_start,
    };
    turn.validate().map_err(|_| invalid_note())?;
    Ok(Some(turn))
}
