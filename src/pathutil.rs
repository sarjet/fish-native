//! Windows path helpers shared by the shell, prompt, and completion.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Strip the extended-length prefix that std::fs::canonicalize adds on Windows.
pub fn strip_verbatim(s: &str) -> String {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        s.to_owned()
    }
}

/// Convert a path into the Windows-style path shown to the user.
pub fn display_path(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let s = strip_verbatim(&raw);
    // The root itself keeps its trailing backslash; other paths lose one.
    if s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        let trimmed = s.trim_end_matches(['\\', '/']);
        if trimmed.len() == 2 && trimmed.as_bytes()[1] == b':' {
            return format!("{trimmed}\\");
        }
        trimmed.to_owned()
    } else {
        s
    }
}

pub fn current_dir_clean() -> PathBuf {
    let p = env::current_dir().unwrap_or_else(|_| home_dir());
    let s = display_path(&p);
    PathBuf::from(s)
}

pub fn home_dir() -> PathBuf {
    if let Some(p) = env::var_os("USERPROFILE") {
        let p = PathBuf::from(p);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    if let Some(p) = env::var_os("HOME") {
        let p = PathBuf::from(p);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    env::current_dir().unwrap_or_else(|_| PathBuf::from(r"C:\"))
}

/// Expand a leading tilde using the user's home directory.
pub fn expand_tilde(input: &str) -> String {
    if input == "~" {
        return display_path(&home_dir());
    }
    if let Some(rest) = input.strip_prefix("~\\") {
        return format!("{}\\{rest}", display_path(&home_dir()));
    }
    if let Some(rest) = input.strip_prefix("~/") {
        return format!("{}\\{rest}", display_path(&home_dir()));
    }
    input.to_owned()
}

fn is_drive_root_like(arg: &str) -> bool {
    let b = arg.as_bytes();
    match b {
        [d, b':'] if d.is_ascii_alphabetic() => true,
        [d, b':', sep] if d.is_ascii_alphabetic() && (*sep == b'\\' || *sep == b'/') => true,
        _ => false,
    }
}

/// Resolve a cd argument (already unquoted) against cwd.
pub fn resolve_cd(arg: &str, cwd: &Path) -> Result<PathBuf, String> {
    let arg = arg.trim();
    if arg.is_empty() {
        return clean_existing_dir(&home_dir(), "~");
    }
    let expanded = expand_tilde(arg);
    let candidate = if is_drive_root_like(&expanded) {
        let b = expanded.as_bytes();
        let drive = (b[0] as char).to_ascii_uppercase();
        let rest = if expanded.len() > 3 {
            &expanded[3..]
        } else {
            ""
        };
        let rest = rest.replace('/', "\\");
        let root = format!("{drive}:\\");
        if rest.is_empty() {
            PathBuf::from(root)
        } else {
            PathBuf::from(root).join(rest)
        }
    } else {
        let path = PathBuf::from(&expanded);
        // Drive-relative forms such as D:folder are treated as root-relative.
        let bytes = expanded.as_bytes();
        if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
            let drive = (bytes[0] as char).to_ascii_uppercase();
            let rest = expanded[2..]
                .trim_start_matches(['\\', '/'])
                .replace('/', "\\");
            PathBuf::from(format!("{drive}:\\")).join(rest)
        } else if path.is_absolute() || path.has_root() {
            path
        } else {
            cwd.join(path)
        }
    };
    clean_existing_dir(&candidate, arg)
}

fn clean_existing_dir(candidate: &Path, shown: &str) -> Result<PathBuf, String> {
    let meta = fs::metadata(candidate).map_err(|_| format!("cd: no such directory: {shown}"))?;
    if !meta.is_dir() {
        return Err(format!("cd: not a directory: {shown}"));
    }
    let canon = fs::canonicalize(candidate).unwrap_or_else(|_| candidate.to_path_buf());
    let text = display_path(&canon);
    Ok(PathBuf::from(text))
}

/// Split a typed path into (directory-prefix-including-separator, file-prefix).
pub fn split_path_part(value: &str) -> (&str, &str) {
    match value.rfind(['\\', '/']) {
        Some(idx) => (&value[..=idx], &value[idx + 1..]),
        None => ("", value),
    }
}

/// Whether an argument should be quoted when inserted at the prompt.
pub fn needs_quotes(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            ' ' | '\t' | '&' | '|' | '<' | '>' | '(' | ')' | '^' | ';' | ',' | '=' | '%'
        )
    })
}

/// Quote a token with double quotes for the line editor (backslashes stay literal).
pub fn quote_for_line(s: &str, quote: Option<char>) -> String {
    if let Some(q) = quote {
        return if q == '\'' {
            format!("'{s}'")
        } else {
            format!("\"{s}\"")
        };
    }
    if needs_quotes(s) {
        format!("\"{s}\"")
    } else {
        s.to_owned()
    }
}

pub fn executable_extensions() -> Vec<String> {
    let raw = env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".to_owned());
    raw.split(';')
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
        .collect()
}

/// Whether a file path looks like a runnable Windows executable/script.
pub fn is_executable_file(name: &str) -> bool {
    let Some(ext) = Path::new(name).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    executable_extensions().iter().any(|x| *x == ext)
}

/// Locate an executable the way Windows command lookup does (current dir + PATH).
pub fn find_executable(name: &str) -> Option<PathBuf> {
    find_executable_in(name, &current_dir_clean())
}

pub fn find_executable_in(name: &str, cwd: &Path) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let has_sep = name.contains('\\') || name.contains('/') || name.contains(':');
    let has_ext = Path::new(name).extension().is_some();
    let names: Vec<String> = if has_ext {
        vec![name.to_owned()]
    } else {
        let mut v: Vec<String> = executable_extensions()
            .iter()
            .map(|e| format!("{name}.{e}"))
            .collect();
        v.push(name.to_owned());
        v
    };
    if has_sep {
        let base = Path::new(name);
        let dir = if base.is_absolute() || base.has_root() {
            PathBuf::new()
        } else {
            cwd.to_path_buf()
        };
        for n in &names {
            let p = if dir.as_os_str().is_empty() {
                PathBuf::from(n)
            } else {
                dir.join(n)
            };
            if p.is_file() {
                return Some(p);
            }
        }
        return None;
    }
    let mut dirs = vec![cwd.to_path_buf()];
    if let Some(path) = env::var_os("PATH") {
        for part in env::split_paths(&path) {
            if !part.as_os_str().is_empty() {
                dirs.push(part);
            }
        }
    }
    for d in dirs {
        for n in &names {
            let p = d.join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_prefixes() {
        assert_eq!(strip_verbatim(r"\\?\C:\Users\me"), r"C:\Users\me");
        assert_eq!(strip_verbatim(r"\\?\UNC\server\share"), r"\\server\share");
        assert_eq!(display_path(Path::new(r"C:\")), r"C:\");
        assert_eq!(display_path(Path::new(r"C:\Users\me\")), r"C:\Users\me");
    }

    #[test]
    fn split_parts() {
        assert_eq!(split_path_part(r"C:\Users\me\fi"), (r"C:\Users\me\", "fi"));
        assert_eq!(split_path_part("fo"), ("", "fo"));
        assert_eq!(split_path_part(r"C:\Users\"), (r"C:\Users\", ""));
    }

    #[test]
    fn quoting() {
        assert!(!needs_quotes("simple.txt"));
        assert!(needs_quotes("Program Files"));
        assert_eq!(quote_for_line("Program Files", None), "\"Program Files\"");
        assert_eq!(quote_for_line("abc", None), "abc");
    }
}
