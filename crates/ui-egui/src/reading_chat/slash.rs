//! Built-in reading commands. The transcript and retry draft keep exactly what the reader typed.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Summarize,
    Explain,
    Review,
    Search,
}

impl Command {
    const ALL: [Self; 4] = [Self::Summarize, Self::Explain, Self::Review, Self::Search];

    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Summarize => &["/summarize"],
            Self::Explain => &["/explain"],
            Self::Review => &["/review", "/审稿"],
            Self::Search => &["/search", "/搜论文"],
        }
    }

    pub(super) fn description(self, selection: bool) -> &'static str {
        match (self, selection) {
            (Self::Summarize, true) => tl!("Summarize selection"),
            (Self::Summarize, false) => tl!("Summarize page"),
            (Self::Explain, true) => tl!("Explain selected text"),
            (Self::Explain, false) => tl!("Explain terms"),
            (Self::Review, true) => tl!("Pre-submission review of selection in English"),
            (Self::Review, false) => tl!("Pre-submission review of this page in English"),
            (Self::Search, _) => tl!("Search papers on Crossref"),
        }
    }
}

fn parse(draft: &str) -> Option<(Command, &str)> {
    let draft = draft.trim();
    let (name, rest) = draft.split_once(char::is_whitespace).unwrap_or((draft, ""));
    let command = Command::ALL.into_iter().find(|cmd| cmd.names().iter().any(|alias| alias.eq_ignore_ascii_case(name)))?;
    Some((command, rest.trim()))
}

pub(super) fn is_command(draft: &str) -> bool {
    parse(draft).is_some()
}

/// Only an explicit search sends its arguments to the literature index.
pub(super) fn search_query(draft: &str) -> Option<&str> {
    parse(draft).and_then(|(cmd, query)| (cmd == Command::Search).then_some(query))
}

/// Offer completions only while the command name itself is being typed.
pub(super) fn completions(draft: &str) -> impl Iterator<Item = (&'static str, Command)> + '_ {
    let prefix = draft.trim_start();
    Command::ALL.into_iter().filter_map(move |cmd| {
        let name = cmd.names().iter().copied().find(|name| {
            prefix.starts_with('/') && prefix.len() < name.len() && name.get(..prefix.len()).is_some_and(|part| part.eq_ignore_ascii_case(prefix))
        })?;
        Some((name, cmd))
    })
}

/// Quote the skill with the current request only. Past turns keep the reader's focus without repeating the rubric.
pub(super) fn prompt(draft: &str, selection: bool) -> Cow<'_, str> {
    let request = history_prompt(draft, selection);
    if matches!(parse(draft), Some((Command::Review, _))) {
        let skill = include_str!("../../../../.agents/skills/paper-review/SKILL.md");
        let body = skill.split_once("\n---\n").or_else(|| skill.split_once("\r\n---\r\n")).map_or(skill, |(_, body)| body).trim();
        Cow::Owned(format!("{body}\n\n{request}"))
    } else {
        request
    }
}

pub(super) fn history_prompt(draft: &str, selection: bool) -> Cow<'_, str> {
    let Some((command, rest)) = parse(draft) else { return Cow::Borrowed(draft) };
    let instruction = match (command, selection, rest.is_empty()) {
        (Command::Summarize, true, _) => tl!("Summarize the main points of the selected passage."),
        (Command::Summarize, false, _) => tl!("Summarize the main points of this page."),
        (Command::Explain, true, true) => tl!("Explain the selected passage."),
        (Command::Explain, false, true) => tl!("Explain the key terms on this page."),
        (Command::Explain, true, false) => tl!("Use the selected passage to explain the following."),
        (Command::Explain, false, false) => tl!("Use this page to explain the following."),
        (Command::Review, true, _) => {
            "Give the authors pre-submission feedback in English on the selected passage only. Identify the design worth keeping. For the main gap, quote a defensible revision and name the evidence still needed."
        }
        (Command::Review, false, _) => {
            "Give the authors pre-submission feedback in English using only the supplied evidence from the current page. Identify the design worth keeping. For the main gap, quote a defensible revision and name the evidence still needed."
        }
        (Command::Search, _, _) => return Cow::Borrowed(draft),
    };
    if rest.is_empty() {
        Cow::Borrowed(instruction)
    } else if command == Command::Review {
        Cow::Owned(format!("{instruction}\nReader's focus: {rest}"))
    } else {
        Cow::Owned(format!("{instruction}\n{rest}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_expand_only_at_a_token_boundary_and_keep_the_readers_arguments() {
        for text in ["compare /summarize and /explain", "/explain/section", "/summarizer", "/"] {
            assert!(!is_command(text));
            assert_eq!(prompt(text, false), text);
        }
        assert_eq!(prompt("/EXPLAIN　量子\n纠缠", true), format!("{}\n量子\n纠缠", tl!("Use the selected passage to explain the following.")));
        assert_eq!(prompt("/explain", false), tl!("Explain the key terms on this page."));
        assert_ne!(prompt("/summarize", true), prompt("/summarize", false));
        assert_eq!(completions("/").count(), Command::ALL.len());
        assert_eq!(completions("/SuM").collect::<Vec<_>>(), [("/summarize", Command::Summarize)]);
        assert_eq!(completions("/explain").count(), 0);
        assert_eq!(completions(" ").count(), 0);
    }

    #[test]
    fn review_alias_completes_and_keeps_the_excerpt_scope_and_focus_across_turns() {
        assert_eq!(completions("/审").collect::<Vec<_>>(), [("/审稿", Command::Review)]);
        assert!(completions("/审稿").next().is_none());
        assert_eq!(prompt("/审稿意见", false), "/审稿意见");
        let request = prompt("/审稿　实验对照", true);
        assert_eq!(request, prompt("/REVIEW 实验对照", true));
        let previous = history_prompt("/审稿　实验对照", true);
        assert!(request.len() > previous.len() && request.ends_with(previous.as_ref()));
        assert!(previous.contains("selected passage") && previous.ends_with("实验对照"));
        assert!(!request.contains("\nname: paper-review"));
        assert!(prompt("/review", false).contains("current page"));
    }

    #[test]
    fn search_uses_only_the_arguments_after_the_command() {
        assert_eq!(search_query("/search　quantum circuit synthesis"), Some("quantum circuit synthesis"));
        assert_eq!(search_query("/搜论文"), Some(""));
        assert_eq!(search_query("explain /search"), None);
        assert_eq!(search_query("/searching"), None);
    }
}
