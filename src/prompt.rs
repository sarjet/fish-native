//! Colored Windows-style prompt with git branch and operation state.

use crate::git;
use crate::pathutil::display_path;
use rustyline::Prompt;
use std::env;
use std::path::Path;

pub const RESET: &str = "\x1b[0m";
pub const USER_STYLE: &str = "\x1b[1;32m"; // bright green
pub const HOST_STYLE: &str = "\x1b[1;36m"; // bright cyan
pub const PATH_STYLE: &str = "\x1b[1;34m"; // bright blue
pub const BRANCH_STYLE: &str = "\x1b[1;32m"; // bright green
/// Muted gray for inline completion/autosuggestion hints.
pub const HINT_STYLE: &str = "\x1b[90m";
pub const OP_STYLE: &str = "\x1b[1;33m"; // yellow
pub const ERROR_STYLE: &str = "\x1b[1;31m"; // bright red
pub const PROMPT_STYLE: &str = "\x1b[1;32m";
pub const COMMAND_STYLE: &str = "\x1b[1;36m";
pub const BUILTIN_STYLE: &str = "\x1b[1;32m";
pub const QUOTE_STYLE: &str = "\x1b[33m";
pub const OPERATOR_STYLE: &str = "\x1b[1;34m";
pub const OPTION_STYLE: &str = "\x1b[36m";
pub const DIR_STYLE: &str = "\x1b[1;34m";
pub const EXE_STYLE: &str = "\x1b[1;32m";

#[derive(Clone, Debug)]
pub struct FishPrompt {
    raw: String,
    styled: String,
}

impl FishPrompt {
    pub fn new(raw: String, styled: String) -> Self {
        Self { raw, styled }
    }
}

impl Prompt for FishPrompt {
    fn raw(&self) -> &str {
        &self.raw
    }

    fn styled(&self) -> &str {
        &self.styled
    }
}

pub fn user_name() -> String {
    env::var("USERNAME")
        .or_else(|_| env::var("USER"))
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "user".to_owned())
}

pub fn host_name() -> String {
    env::var("COMPUTERNAME")
        .or_else(|_| env::var("HOSTNAME"))
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "host".to_owned())
}

/// Build the prompt for a directory. Uses fast .git reads (no git subprocess).
pub fn build_prompt(cwd: &Path, last_status: i32, color: bool) -> FishPrompt {
    let path_text = display_path(cwd);
    let user = user_name();
    let host = host_name();
    let label = git::prompt_git_label(cwd);

    let mut raw = String::new();
    raw.push_str(&format!("{user}@{host} "));
    raw.push_str(&path_text);
    if let Some(ref label) = label {
        raw.push_str(&format!(" ({label})"));
    }
    if last_status != 0 {
        raw.push_str(&format!(" [{last_status}]"));
    }
    raw.push_str("> ");

    if !color {
        return FishPrompt::new(raw.clone(), raw);
    }

    let mut styled = String::new();
    styled.push_str(USER_STYLE);
    styled.push_str(&user);
    styled.push_str(RESET);
    styled.push('@');
    styled.push_str(HOST_STYLE);
    styled.push_str(&host);
    styled.push_str(RESET);
    styled.push(' ');
    styled.push_str(PATH_STYLE);
    styled.push_str(&path_text);
    styled.push_str(RESET);
    if let Some(ref label) = label {
        styled.push(' ');
        styled.push_str(BRANCH_STYLE);
        styled.push('(');
        if let Some((branch, op)) = label.split_once('|') {
            styled.push_str(branch);
            styled.push_str(RESET);
            styled.push_str(OP_STYLE);
            styled.push('|');
            styled.push_str(op);
            styled.push_str(RESET);
            styled.push_str(BRANCH_STYLE);
            styled.push(')');
            styled.push_str(RESET);
        } else {
            styled.push_str(label);
            styled.push(')');
            styled.push_str(RESET);
        }
    }
    if last_status != 0 {
        styled.push(' ');
        styled.push_str(ERROR_STYLE);
        styled.push_str(&format!("[{last_status}]"));
        styled.push_str(RESET);
    }
    styled.push_str(if last_status == 0 {
        PROMPT_STYLE
    } else {
        ERROR_STYLE
    });
    styled.push('>');
    styled.push_str(RESET);
    styled.push(' ');

    FishPrompt::new(raw, styled)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strip_ansi(s: &str) -> String {
        let mut out = String::new();
        let mut chars = s.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn plain_prompt_has_windows_path() {
        let p = std::env::temp_dir();
        let prompt = build_prompt(&p, 0, false);
        assert!(prompt.raw().contains(&display_path(&p)));
        assert!(prompt.raw().ends_with("> "));
        assert_eq!(prompt.raw(), prompt.styled());
    }

    #[test]
    fn color_prompt_preserves_visible_width() {
        let p = std::env::temp_dir();
        let prompt = build_prompt(&p, 7, true);
        assert!(prompt.styled().contains("\x1b["));
        assert_eq!(strip_ansi(prompt.styled()), prompt.raw());
        assert!(prompt.raw().contains("[7]"));
    }
}
