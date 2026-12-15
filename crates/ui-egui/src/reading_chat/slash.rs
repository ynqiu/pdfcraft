//! Built-in reading commands. The transcript and retry draft keep exactly what the reader typed.
use std::borrow::Cow;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Command {
    Summarize,
    Explain,
}

impl Command {
    const ALL: [Self; 2] = [Self::Summarize, Self::Explain];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Summarize => "/summarize",
            Self::Explain => "/explain",
        }
    }

    pub(super) fn description(self, selection: bool) -> &'static str {
        match (self, selection) {
            (Self::Summarize, true) => tl!("Summarize selection"),
            (Self::Summarize, false) => tl!("Summarize page"),
            (Self::Explain, true) => tl!("Explain selected text"),
            (Self::Explain, false) => tl!("Explain terms"),
        }
    }
}

fn parse(draft: &str) -> Option<(Command, &str)> {
    let draft = draft.trim();
    let (name, rest) = draft.split_once(char::is_whitespace).unwrap_or((draft, ""));
    let command = Command::ALL.into_iter().find(|cmd| cmd.name().eq_ignore_ascii_case(name))?;
    Some((command, rest.trim()))
}

pub(super) fn is_command(draft: &str) -> bool {
    parse(draft).is_some()
}

/// Offer completions only while the command name itself is being typed.
pub(super) fn completions(draft: &str) -> impl Iterator<Item = Command> + '_ {
    let prefix = draft.trim_start();
    Command::ALL.into_iter().filter(move |cmd| {
        let name = cmd.name();
        prefix.starts_with('/') && prefix.len() < name.len() && name.get(..prefix.len()).is_some_and(|part| part.eq_ignore_ascii_case(prefix))
    })
}

pub(super) fn prompt(draft: &str, selection: bool) -> Cow<'_, str> {
    let Some((command, rest)) = parse(draft) else { return Cow::Borrowed(draft) };
    let instruction = match (command, selection, rest.is_empty()) {
        (Command::Summarize, true, _) => tl!("Summarize the main points of the selected passage."),
        (Command::Summarize, false, _) => tl!("Summarize the main points of this page."),
        (Command::Explain, true, true) => tl!("Explain the selected passage."),
        (Command::Explain, false, true) => tl!("Explain the key terms on this page."),
        (Command::Explain, true, false) => tl!("Use the selected passage to explain the following."),
        (Command::Explain, false, false) => tl!("Use this page to explain the following."),
    };
    if rest.is_empty() { Cow::Borrowed(instruction) } else { Cow::Owned(format!("{instruction}\n{rest}")) }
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
        assert_eq!(completions("/").count(), 2);
        assert_eq!(completions("/SuM").collect::<Vec<_>>(), [Command::Summarize]);
        assert_eq!(completions("/explain").count(), 0);
        assert_eq!(completions(" ").count(), 0);
    }
}
