//! Small reader for fish-native's setting.yaml (currently local.autocomplete).
//!
//! The syntax needed here is deliberately tiny: a top-level local: block with
//! an autocomplete: <seconds> entry. Unknown keys and sections are ignored.

use std::env;
use std::fs;
use std::path::PathBuf;

/// Seconds of typing pause before auto-completion opens when setting.yaml is missing or
/// has no local.autocomplete value. 0 disables auto-completion.
pub const DEFAULT_AUTOCOMPLETE_SECONDS: f64 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Config {
    pub autocomplete_seconds: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            autocomplete_seconds: DEFAULT_AUTOCOMPLETE_SECONDS,
        }
    }
}

/// setting.yaml beside the exe wins; then setting.yaml in the current directory.
fn setting_path() -> Option<PathBuf> {
    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            let path = dir.join("setting.yaml");
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let path = PathBuf::from("setting.yaml");
    if path.is_file() {
        return Some(path);
    }
    None
}

/// Read setting.yaml if it exists; a missing (or unreadable) file means the defaults.
pub fn load() -> Config {
    match setting_path().and_then(|p| fs::read_to_string(p).ok()) {
        Some(text) => parse(&text),
        None => Config::default(),
    }
}

/// Parse the local.autocomplete seconds value. A missing value/file keeps 2s; an
/// invalid value also falls back to the default. 0 (or negative) disables the idle popup.
pub fn parse(text: &str) -> Config {
    let mut config = Config::default();
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let line = lines[i].trim_end_matches('\r');
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let without_comment = strip_comment(trimmed).trim();
        if let Some(rest) = without_comment.strip_prefix("local:") {
            let rest = rest.trim();
            if rest.is_empty() || rest.starts_with('#') {
                i += 1;
                while i < lines.len() {
                    let child = lines[i].trim_end_matches('\r');
                    let child_trimmed = child.trim_start();
                    let child_indent = child.len() - child_trimmed.len();
                    if child_trimmed.is_empty() || child_trimmed.starts_with('#') {
                        i += 1;
                        continue;
                    }
                    if child_indent <= indent {
                        break;
                    }
                    let content = strip_comment(child_trimmed).trim();
                    if let Some((key, value)) = content.split_once(':') {
                        if key.trim() == "autocomplete" {
                            if let Some(seconds) = parse_seconds(value) {
                                config.autocomplete_seconds = seconds;
                            }
                        }
                    }
                    i += 1;
                }
                continue;
            }
        }
        i += 1;
    }
    config
}

/// Return the slice before an unquoted YAML comment (#).
fn strip_comment(s: &str) -> &str {
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' && quote == Some('"') {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
        } else if ch == '#' {
            return &s[..idx];
        }
    }
    s
}

fn parse_seconds(raw: &str) -> Option<f64> {
    let mut value = raw.trim().trim_matches(|c| c == '"' || c == '\'');
    value = value
        .trim_end_matches(|c: char| c.is_ascii_alphabetic())
        .trim();
    let seconds = value.parse::<f64>().ok()?;
    if seconds.is_finite() && seconds >= 0.0 {
        Some(seconds)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_setting_yaml_defaults_to_two_seconds() {
        assert_eq!(Config::default().autocomplete_seconds, 2.0);
        assert_eq!(parse(""), Config::default());
        assert_eq!(
            parse("local:\n  display:\n    warning: true\n"),
            Config::default()
        );
        assert_eq!(parse("not yaml at all"), Config::default());
    }

    #[test]
    fn reads_local_autocomplete_seconds_with_a_comment() {
        assert_eq!(
            parse("local:\n  autocomplete: 2 #sec\n").autocomplete_seconds,
            2.0
        );
        assert_eq!(
            parse("local:\n  autocomplete: 0.5 # half a second\n").autocomplete_seconds,
            0.5
        );
        assert_eq!(
            parse("local:\n  autocomplete: 0 # disabled\n").autocomplete_seconds,
            0.0
        );
        assert_eq!(
            parse("local:\r\n  autocomplete: 3 #sec\r\n").autocomplete_seconds,
            3.0
        );
        assert_eq!(
            parse("\u{feff}local:\n  autocomplete: 1.5\n").autocomplete_seconds,
            1.5
        );
        assert_eq!(
            parse("local:\n  autocomplete: \"2\"\n").autocomplete_seconds,
            2.0
        );
        assert_eq!(
            parse("local:\n  autocomplete: 4s\n").autocomplete_seconds,
            4.0
        );
    }

    #[test]
    fn ignores_other_sections_and_bad_values() {
        assert_eq!(
            parse("other:\n  autocomplete: 9\n").autocomplete_seconds,
            2.0
        );
        assert_eq!(
            parse("local:\n  autocomplete: nope\n").autocomplete_seconds,
            2.0
        );
        assert_eq!(
            parse("local:\n  autocomplete: -1\n").autocomplete_seconds,
            2.0
        );
        let text = "local:\n  display:\n    autocomplete: 9\n  autocomplete: 1 # override wins\n";
        assert_eq!(parse(text).autocomplete_seconds, 1.0);
        assert_eq!(
            parse("local: {autocomplete: 9}\n").autocomplete_seconds,
            2.0
        );
    }
}
