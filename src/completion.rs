//! Tab completion, syntax highlighting, and history hints for fish-native.

use crate::git;
use crate::pathutil::{
    current_dir_clean, display_path, executable_extensions, expand_tilde, is_executable_file,
    quote_for_line, split_path_part,
};
use crate::prompt::{
    BUILTIN_STYLE, COMMAND_STYLE, DIR_STYLE, EXE_STYLE, HINT_STYLE, OPERATOR_STYLE, OPTION_STYLE,
    QUOTE_STYLE, RESET,
};
use crate::shell::{BUILTINS, is_builtin};
use rustyline::completion::{Completer, Pair};
use rustyline::highlight::Highlighter;
use rustyline::hint::{Hinter, HistoryHinter};
use rustyline::validate::{ValidationContext, ValidationResult, Validator};
use rustyline::{Context, Helper};
use std::borrow::Cow;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
struct Cand {
    replacement: String,
    display: String,
    append_space_on_unique: bool,
}

#[derive(Debug, Clone)]
struct PrefixAnalysis {
    start: usize,
    value: String,
    quote: Option<char>,
    words: Vec<String>,
    redirect_target: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpKind {
    Connector,
    RedirTarget,
    RedirDup,
}

fn op_at(input: &str, i: usize) -> Option<(usize, OpKind)> {
    let rest = &input[i..];
    let pairs: [(&str, OpKind); 15] = [
        ("2>&1", OpKind::RedirDup),
        ("1>&2", OpKind::RedirDup),
        ("2>>", OpKind::RedirTarget),
        ("2>", OpKind::RedirTarget),
        ("1>>", OpKind::RedirTarget),
        ("1>", OpKind::RedirTarget),
        ("&&", OpKind::Connector),
        ("||", OpKind::Connector),
        (">>", OpKind::RedirTarget),
        (">", OpKind::RedirTarget),
        ("<", OpKind::RedirTarget),
        ("|", OpKind::Connector),
        (";", OpKind::Connector),
        ("&", OpKind::Connector),
        ("\n", OpKind::Connector),
    ];
    for (p, kind) in pairs {
        if rest.starts_with(p) {
            return Some((p.len(), kind));
        }
    }
    None
}

fn flush_token(
    token_start: &mut Option<usize>,
    token_buf: &mut String,
    token_quote: &mut Option<char>,
    words: &mut Vec<String>,
    pending_redirect: &mut bool,
) {
    if token_start.take().is_some() {
        let w = std::mem::take(token_buf);
        *token_quote = None;
        if *pending_redirect {
            *pending_redirect = false;
        } else {
            words.push(w);
        }
    }
}

fn analyze_prefix(line: &str, pos: usize) -> PrefixAnalysis {
    let prefix = &line[..pos.min(line.len())];
    let mut i = 0;
    let mut quote: Option<char> = None;
    let mut token_start: Option<usize> = None;
    let mut token_quote: Option<char> = None;
    let mut token_buf = String::new();
    let mut words: Vec<String> = Vec::new();
    let mut pending_redirect = false;

    while i < prefix.len() {
        let c = prefix[i..].chars().next().unwrap();
        if let Some(q) = quote {
            if c == q {
                quote = None;
            } else {
                token_buf.push(c);
            }
            i += c.len_utf8();
            continue;
        }
        if c == '"' || c == '\'' {
            if token_start.is_none() {
                token_start = Some(i);
                token_quote = Some(c);
            }
            quote = Some(c);
            i += c.len_utf8();
            continue;
        }
        if c == ' ' || c == '\t' || c == '\r' {
            flush_token(
                &mut token_start,
                &mut token_buf,
                &mut token_quote,
                &mut words,
                &mut pending_redirect,
            );
            i += c.len_utf8();
            continue;
        }
        if token_start.is_none() {
            if let Some((n, kind)) = op_at(prefix, i) {
                match kind {
                    OpKind::Connector => {
                        words.clear();
                        pending_redirect = false;
                    }
                    OpKind::RedirTarget => pending_redirect = true,
                    OpKind::RedirDup => pending_redirect = false,
                }
                i += n;
                continue;
            }
        } else if matches!(c, '|' | '&' | ';' | '>' | '<' | '\n') {
            flush_token(
                &mut token_start,
                &mut token_buf,
                &mut token_quote,
                &mut words,
                &mut pending_redirect,
            );
            if let Some((n, kind)) = op_at(prefix, i) {
                match kind {
                    OpKind::Connector => {
                        words.clear();
                        pending_redirect = false;
                    }
                    OpKind::RedirTarget => pending_redirect = true,
                    OpKind::RedirDup => pending_redirect = false,
                }
                i += n;
                continue;
            }
        }
        if token_start.is_none() {
            token_start = Some(i);
            token_quote = None;
        }
        token_buf.push(c);
        i += c.len_utf8();
    }

    let (start, value, quote_out) = if token_start.is_some() {
        (token_start.unwrap(), token_buf, quote.or(token_quote))
    } else {
        (pos, String::new(), None)
    };
    PrefixAnalysis {
        start,
        value,
        quote: quote_out,
        words,
        redirect_target: pending_redirect,
    }
}

fn normalize_command_word(word: &str) -> String {
    let base = word.rsplit(['\\', '/']).next().unwrap_or(word);
    let lower = base.to_ascii_lowercase();
    for ext in [".exe", ".cmd", ".bat", ".com"] {
        if let Some(s) = lower.strip_suffix(ext) {
            return s.to_owned();
        }
    }
    lower
}

fn sanitize_cwd(cwd: &Path) -> String {
    display_path(cwd)
}

fn expand_path_for_lookup(s: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '%' {
            let mut j = i + 1;
            if j < chars.len() && (chars[j].is_ascii_alphabetic() || chars[j] == '_') {
                j += 1;
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                if j < chars.len() && chars[j] == '%' {
                    let name: String = chars[i + 1..j].iter().collect();
                    if let Ok(val) = env::var(&name) {
                        out.push_str(&val);
                        i = j + 1;
                        continue;
                    }
                }
            }
        } else if c == '$' {
            let mut j = i + 1;
            let braced = j < chars.len() && chars[j] == '{';
            if braced {
                j += 1;
            }
            let start_name = j;
            if j < chars.len() && (chars[j].is_ascii_alphabetic() || chars[j] == '_') {
                j += 1;
                while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
                    j += 1;
                }
                let raw_name: String = chars[start_name..j].iter().collect();
                let name = raw_name
                    .strip_prefix("env:")
                    .unwrap_or(&raw_name)
                    .to_owned();
                let end = if braced {
                    if j < chars.len() && chars[j] == '}' {
                        Some(j + 1)
                    } else {
                        None
                    }
                } else {
                    Some(j)
                };
                if !name.is_empty() {
                    if let Some(e) = end {
                        if let Ok(val) = env::var(&name) {
                            out.push_str(&val);
                            i = e;
                            continue;
                        }
                    }
                }
            }
        }
        out.push(c);
        i += 1;
    }
    expand_tilde(&out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PathMode {
    Any,
    Dirs,
    Executables,
}

/// Case-insensitive ordered-character (subsequence) match: every character of
/// query appears in candidate in the same order. For example "orm" matches
/// "origin/main". An empty query matches everything.
fn fuzzy_matches(candidate: &str, query: &str) -> bool {
    let mut wanted = query.chars().flat_map(char::to_lowercase).peekable();
    if wanted.peek().is_none() {
        return true;
    }
    for ch in candidate.chars().flat_map(char::to_lowercase) {
        if Some(ch) == wanted.peek().copied() {
            wanted.next();
            if wanted.peek().is_none() {
                return true;
            }
        }
    }
    false
}

/// True when the lowercase candidate starts with the lowercase query (those matches
/// are shown before the other ordered-character matches).
fn has_prefix(candidate: &str, query_lower: &str) -> bool {
    candidate
        .chars()
        .take(query_lower.chars().count())
        .flat_map(char::to_lowercase)
        .collect::<String>()
        .starts_with(query_lower)
}

fn complete_paths(value: &str, quote: Option<char>, mode: PathMode) -> Vec<Cand> {
    let cwd = current_dir_clean();
    let (dir_part, name_prefix) = split_path_part(value);
    let expanded_dir = expand_path_for_lookup(dir_part);
    let lookup_dir = if dir_part.is_empty() {
        cwd.clone()
    } else {
        let p = PathBuf::from(&expanded_dir);
        if p.is_absolute() || p.has_root() {
            p
        } else {
            cwd.join(p)
        }
    };
    let rd = match fs::read_dir(&lookup_dir) {
        Ok(r) => r,
        Err(_) => return Vec::new(),
    };
    let prefix_lower = name_prefix.to_lowercase();
    let typed_dir = dir_part.replace('/', "\\");
    let mut cands: Vec<(bool, Cand)> = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !fuzzy_matches(&name, &prefix_lower) {
            continue;
        }
        let pref = has_prefix(&name, &prefix_lower);
        let path = entry.path();
        let meta = match fs::metadata(&path) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let is_dir = meta.is_dir();
        if mode == PathMode::Dirs && !is_dir {
            continue;
        }
        if mode == PathMode::Executables && !is_dir && !is_executable_file(&name) {
            continue;
        }
        let mut display_text = format!("{typed_dir}{name}");
        if is_dir {
            display_text.push('\\');
        }
        let replacement = quote_for_line(&display_text, quote);
        cands.push((
            pref,
            Cand {
                replacement,
                display: display_text,
                append_space_on_unique: !is_dir,
            },
        ));
    }
    cands.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.display.to_lowercase().cmp(&b.1.display.to_lowercase()))
    });
    cands.into_iter().map(|(_, c)| c).collect()
}

fn complete_env_names(value: &str, _quote: Option<char>, strip_dollar: bool) -> Vec<Cand> {
    let mut prefix = value;
    let dollar = value.starts_with('$');
    if dollar {
        prefix = &value[1..];
        if let Some(rest) = prefix.strip_prefix("env:") {
            prefix = rest;
        }
    } else if strip_dollar {
        if let Some(rest) = prefix.strip_prefix('$') {
            prefix = rest;
        }
    }
    let prefix_lower = prefix.to_lowercase();
    let mut names: Vec<String> = env::vars_os()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .filter(|n| fuzzy_matches(n, &prefix_lower))
        .collect();
    names.sort_by(|a, b| {
        let ap = has_prefix(a, &prefix_lower);
        let bp = has_prefix(b, &prefix_lower);
        bp.cmp(&ap)
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
    });
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
        .into_iter()
        .map(|n| {
            let rep = if dollar {
                let mut s = String::from("$");
                s.push_str(&n);
                s
            } else {
                n.clone()
            };
            Cand {
                replacement: rep,
                display: n,
                append_space_on_unique: true,
            }
        })
        .collect()
}

fn build_command_names(path_env: &str, cwd: &Path) -> Vec<String> {
    let mut seen: Vec<String> = Vec::new();
    let mut seen_lower: HashSet<String> = HashSet::new();
    let mut add = |name: String| {
        if name.is_empty() {
            return;
        }
        if seen_lower.insert(name.to_ascii_lowercase()) {
            seen.push(name);
        }
    };
    for b in BUILTINS {
        add((*b).to_owned());
    }
    let exts = executable_extensions();
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    for part in path_env.split(';') {
        let part = part.trim().trim_matches('"');
        if part.is_empty() {
            continue;
        }
        let p = PathBuf::from(part);
        // PATH often contains the same directory twice (System32, Git, ...);
        // only scan each directory once.
        if seen_dirs.insert(p.to_string_lossy().to_ascii_lowercase()) {
            dirs.push(p);
        }
    }
    if let Some(cwd_key) = dirs.iter().position(|p| {
        p.to_string_lossy()
            .eq_ignore_ascii_case(&cwd.to_string_lossy())
    }) {
        dirs.remove(cwd_key);
    }
    dirs.insert(0, cwd.to_path_buf());
    for d in dirs {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for entry in rd.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let lower = name.to_ascii_lowercase();
            // Filter by filename/extension BEFORE asking for the file type:
            // most entries in system directories are .dll/.dat/.mui etc.
            let command_name = if let Some(dot) = lower.rfind('.') {
                let ext = &lower[dot + 1..];
                if exts.iter().any(|x| x == ext) {
                    Some(name[..dot].to_owned())
                } else {
                    None
                }
            } else if lower.contains('.') {
                None
            } else {
                Some(name)
            };
            let Some(command_name) = command_name else {
                continue;
            };
            if entry.file_type().map(|t| t.is_file()).unwrap_or(false) {
                add(command_name);
            }
        }
    }
    seen.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    seen
}

fn git_subcommands() -> &'static [&'static str] {
    &[
        "add",
        "am",
        "archive",
        "bisect",
        "blame",
        "branch",
        "bundle",
        "checkout",
        "cherry-pick",
        "clean",
        "clone",
        "commit",
        "config",
        "describe",
        "diff",
        "fetch",
        "format-patch",
        "fsck",
        "gc",
        "grep",
        "init",
        "log",
        "merge",
        "mv",
        "notes",
        "pull",
        "push",
        "range-diff",
        "rebase",
        "reflog",
        "remote",
        "reset",
        "restore",
        "revert",
        "rm",
        "shortlog",
        "show",
        "show-branch",
        "sparse-checkout",
        "stash",
        "status",
        "submodule",
        "switch",
        "tag",
        "worktree",
    ]
}

fn git_global_options() -> &'static [&'static str] {
    &[
        "--version",
        "--help",
        "--exec-path",
        "--html-path",
        "--man-path",
        "--info-path",
        "-p",
        "--paginate",
        "-P",
        "--no-pager",
        "--no-replace-objects",
        "--bare",
        "--git-dir",
        "--work-tree",
        "--namespace",
        "--super-prefix",
        "--config-env",
        "--literal-pathspecs",
        "--glob-pathspecs",
        "--noglob-pathspecs",
        "--icase-pathspecs",
        "-C",
        "-c",
    ]
}

fn git_options_for_subcommand(sub: &str) -> &'static [&'static str] {
    match sub {
        "checkout" => &[
            "-b",
            "-B",
            "--detach",
            "--orphan",
            "--track",
            "--no-track",
            "--force",
            "--quiet",
            "--merge",
            "--conflict=",
            "--patch",
            "--ours",
            "--theirs",
        ],
        "switch" => &[
            "-c",
            "-C",
            "--create",
            "--force-create",
            "--detach",
            "--orphan",
            "--track",
            "--no-track",
            "--guess",
            "--no-guess",
            "--discard-changes",
            "--merge",
            "--quiet",
        ],
        "branch" => &[
            "-a",
            "--all",
            "-r",
            "--remotes",
            "-v",
            "-vv",
            "--verbose",
            "-d",
            "--delete",
            "-D",
            "-m",
            "--move",
            "-M",
            "-c",
            "--copy",
            "-C",
            "--list",
            "--show-current",
            "--contains",
            "--merged",
            "--no-merged",
            "-f",
            "--force",
            "--set-upstream-to=",
            "-u",
            "--unset-upstream",
            "--sort=",
            "--format=",
        ],
        "log" => &[
            "--oneline",
            "--graph",
            "--decorate",
            "--all",
            "--stat",
            "--patch",
            "-p",
            "--name-only",
            "--name-status",
            "--relative-date",
            "--pretty=",
            "--format=",
            "--abbrev-commit",
            "--follow",
            "--first-parent",
            "-n",
            "--max-count=",
            "--since=",
            "--until=",
            "--author=",
            "--grep=",
        ],
        "diff" => &[
            "--staged",
            "--cached",
            "--stat",
            "--name-only",
            "--name-status",
            "--patch",
            "-p",
            "--word-diff",
            "--color",
            "--no-color",
            "--check",
            "--summary",
            "--unified=",
            "-U",
            "--raw",
            "--exit-code",
            "--quiet",
        ],
        "status" => &[
            "--short",
            "-s",
            "--branch",
            "-b",
            "--porcelain",
            "--long",
            "--untracked-files=all",
            "--ignored",
            "--porcelain=v1",
            "--porcelain=v2",
        ],
        "add" => &[
            "-A",
            "--all",
            "-u",
            "--update",
            "-p",
            "--patch",
            "-n",
            "--dry-run",
            "-f",
            "--force",
            "--chmod=",
            "--renormalize",
        ],
        "commit" => &[
            "-a",
            "--all",
            "-m",
            "--message=",
            "--amend",
            "--no-edit",
            "-F",
            "--file=",
            "--allow-empty",
            "--signoff",
            "-s",
            "--verbose",
            "-v",
            "-q",
            "--quiet",
            "--reset-author",
            "--date=",
        ],
        "push" => &[
            "-u",
            "--set-upstream",
            "--force",
            "-f",
            "--force-with-lease",
            "--dry-run",
            "-n",
            "--tags",
            "--delete",
            "-d",
            "--all",
            "--follow-tags",
            "--porcelain",
        ],
        "pull" => &[
            "--rebase",
            "-r",
            "--no-rebase",
            "--ff-only",
            "--no-ff",
            "--squash",
            "--autostash",
            "--all",
            "-q",
            "--quiet",
            "--verbose",
            "-v",
        ],
        "fetch" => &[
            "--all",
            "--prune",
            "-p",
            "--tags",
            "--depth=",
            "--unshallow",
            "--dry-run",
            "-n",
            "-v",
            "--verbose",
        ],
        "stash" => &[
            "push", "pop", "apply", "list", "show", "drop", "clear", "branch", "save",
        ],
        "remote" => &[
            "-v",
            "--verbose",
            "add",
            "remove",
            "rm",
            "rename",
            "set-url",
            "show",
            "prune",
            "update",
        ],
        "reset" => &[
            "--soft", "--mixed", "--hard", "--keep", "--merge", "--quiet", "-q", "--",
        ],
        "restore" => &[
            "--staged",
            "-S",
            "--worktree",
            "-W",
            "--source=",
            "-s",
            "--patch",
            "-p",
            "--ours",
            "--theirs",
        ],
        "grep" => &[
            "-n",
            "-i",
            "-r",
            "-E",
            "-F",
            "-w",
            "-l",
            "--line-number",
            "--ignore-case",
            "--recursive",
            "--color=",
        ],
        _ => &[],
    }
}

fn is_branch_subcommand(sub: &str) -> bool {
    matches!(
        sub,
        "checkout"
            | "switch"
            | "merge"
            | "rebase"
            | "cherry-pick"
            | "revert"
            | "merge-base"
            | "reset"
            | "branch"
            | "show-branch"
            | "rev-parse"
    )
}

fn git_subcommand_index(args: &[String]) -> Option<usize> {
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if matches!(
            a.as_str(),
            "-C" | "-c"
                | "--git-dir"
                | "--work-tree"
                | "--namespace"
                | "--super-prefix"
                | "--config-env"
        ) {
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(i);
    }
    None
}

fn git_option_takes_value(a: &str) -> bool {
    matches!(
        a,
        "-C" | "-c"
            | "--git-dir"
            | "--work-tree"
            | "--namespace"
            | "--super-prefix"
            | "--config-env"
    )
}

fn filter_string_cands(items: &[&str], prefix: &str, append_space: bool) -> Vec<Cand> {
    let p = prefix.to_lowercase();
    let mut out: Vec<Cand> = items
        .iter()
        .filter(|s| fuzzy_matches(s, &p))
        .map(|s| Cand {
            replacement: (*s).to_owned(),
            display: (*s).to_owned(),
            append_space_on_unique: append_space,
        })
        .collect();
    out.sort_by(|a, b| {
        let ap = has_prefix(&a.display, &p);
        let bp = has_prefix(&b.display, &p);
        bp.cmp(&ap).then_with(|| a.replacement.cmp(&b.replacement))
    });
    out
}

fn filter_names(items: Vec<String>, prefix: &str, append_space: bool) -> Vec<Cand> {
    let p = prefix.to_lowercase();
    let mut out: Vec<Cand> = items
        .into_iter()
        .filter(|s| fuzzy_matches(s, &p))
        .map(|s| Cand {
            replacement: s.clone(),
            display: s,
            append_space_on_unique: append_space,
        })
        .collect();
    out.sort_by(|a, b| {
        let ap = has_prefix(&a.display, &p);
        let bp = has_prefix(&b.display, &p);
        bp.cmp(&ap)
            .then_with(|| a.display.to_lowercase().cmp(&b.display.to_lowercase()))
    });
    out.dedup_by(|a, b| a.replacement.eq_ignore_ascii_case(&b.replacement));
    out
}

fn git_branch_candidates(cwd: &Path, prefix: &str) -> Vec<Cand> {
    let mut names = git::local_branches(cwd);
    names.extend(git::remote_branches(cwd));
    names.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    let p = prefix.to_lowercase();
    let mut out: Vec<Cand> = names
        .into_iter()
        .filter(|b| fuzzy_matches(b, &p))
        .map(|b| Cand {
            replacement: b.clone(),
            display: b,
            append_space_on_unique: true,
        })
        .collect();
    out.sort_by(|a, b| {
        let ap = has_prefix(&a.display, &p);
        let bp = has_prefix(&b.display, &p);
        bp.cmp(&ap)
            .then_with(|| a.display.to_lowercase().cmp(&b.display.to_lowercase()))
    });
    if out.is_empty() {
        let mut tags = git::tags(cwd);
        tags.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
        out = tags
            .into_iter()
            .filter(|t| fuzzy_matches(t, &p))
            .map(|t| Cand {
                replacement: t.clone(),
                display: t,
                append_space_on_unique: true,
            })
            .collect();
        out.sort_by(|a, b| {
            let ap = has_prefix(&a.display, &p);
            let bp = has_prefix(&b.display, &p);
            bp.cmp(&ap)
                .then_with(|| a.display.to_lowercase().cmp(&b.display.to_lowercase()))
        });
    }
    out
}

fn git_complete(a: &PrefixAnalysis, cwd: &Path) -> Vec<Cand> {
    let args = &a.words[1..];
    let prefix = a.value.as_str();
    if let Some(last) = args.last() {
        if git_option_takes_value(last) {
            return complete_paths(prefix, a.quote, PathMode::Dirs);
        }
    }
    let Some(sub_idx) = git_subcommand_index(args) else {
        if prefix.starts_with('-') {
            return filter_string_cands(git_global_options(), prefix, true);
        }
        return filter_string_cands(git_subcommands(), prefix, true);
    };
    let sub = normalize_command_word(&args[sub_idx]);
    if prefix.starts_with('-') {
        return filter_string_cands(git_options_for_subcommand(&sub), prefix, true);
    }
    if is_branch_subcommand(&sub) {
        return git_branch_candidates(cwd, prefix);
    }
    if matches!(sub.as_str(), "log" | "diff" | "show" | "blame") {
        if prefix.contains('\\') || prefix.contains('/') || prefix.starts_with('.') {
            return complete_paths(prefix, a.quote, PathMode::Any);
        }
        let cands = git_branch_candidates(cwd, prefix);
        if !cands.is_empty() {
            return cands;
        }
        return complete_paths(prefix, a.quote, PathMode::Any);
    }
    complete_paths(prefix, a.quote, PathMode::Any)
}

/// Highlighter state plus a small shared cache of command names discovered on PATH.
#[derive(Clone)]
pub struct ShellHelper {
    pub color: bool,
    cmd_cache: Arc<Mutex<Option<(String, Vec<String>)>>>,
}

impl ShellHelper {
    pub fn new(color: bool) -> Self {
        Self {
            color,
            cmd_cache: Arc::new(Mutex::new(None)),
        }
    }

    fn all_commands(&self) -> Vec<String> {
        let path_env = env::var("PATH").unwrap_or_default();
        let cwd = current_dir_clean();
        let key = format!("{}|{}", path_env, sanitize_cwd(&cwd));
        if let Ok(cache) = self.cmd_cache.lock() {
            if let Some((k, v)) = cache.as_ref() {
                if *k == key {
                    return v.clone();
                }
            }
        }
        let list = build_command_names(&path_env, &cwd);
        if let Ok(mut cache) = self.cmd_cache.lock() {
            *cache = Some((key, list.clone()));
        }
        list
    }

    fn completion_candidates(&self, line: &str, pos: usize) -> (usize, Vec<Cand>) {
        let a = analyze_prefix(line, pos);
        let cwd = current_dir_clean();
        let cands: Vec<Cand> = if a.redirect_target {
            complete_paths(&a.value, a.quote, PathMode::Any)
        } else if a.words.is_empty() {
            if a.value.starts_with('$') {
                complete_env_names(&a.value, a.quote, true)
            } else if a.value.contains('\\') || a.value.contains('/') || a.value.starts_with('.') {
                complete_paths(&a.value, a.quote, PathMode::Executables)
            } else {
                let names = self.all_commands();
                filter_names(names, &a.value, true)
            }
        } else {
            let cmd = normalize_command_word(&a.words[0]);
            if cmd == "git" {
                git_complete(&a, &cwd)
            } else if cmd == "cd" {
                complete_paths(&a.value, a.quote, PathMode::Dirs)
            } else if matches!(cmd.as_str(), "set" | "export" | "unset") {
                if a.value.starts_with('$') {
                    complete_env_names(&a.value, a.quote, true)
                } else if a.value.starts_with('-') {
                    Vec::new()
                } else {
                    complete_env_names(&a.value, a.quote, false)
                }
            } else if (cmd == "type" || cmd == "which") && a.words.len() == 1 {
                let names = self.all_commands();
                filter_names(names, &a.value, true)
            } else if a.value.starts_with('$') {
                complete_env_names(&a.value, a.quote, true)
            } else {
                complete_paths(&a.value, a.quote, PathMode::Any)
            }
        };
        (a.start, cands)
    }

    /// Candidate list for an interactive completion query. Unlike pick_request
    /// this also returns a zero/one-item list, which is needed while the user
    /// keeps typing letters inside the picker to narrow the list.
    ///
    /// At end of line, candidates that normally get a trailing space on a unique
    /// completion also get one here (commands, branches, files, options, ...).
    /// Directories keep their trailing directory slash.
    pub fn pick_candidates(&self, line: &str, pos: usize) -> (usize, Vec<PickCandidate>) {
        let (start, cands) = self.completion_candidates(line, pos);
        let at_end = pos == line.len();
        let candidates = cands
            .into_iter()
            .map(|c| {
                let mut replacement = c.replacement;
                if at_end && c.append_space_on_unique && !replacement.ends_with(' ') {
                    replacement.push(' ');
                }
                PickCandidate {
                    replacement,
                    display: c.display,
                }
            })
            .collect();
        (start, candidates)
    }

    /// Turn a multi-candidate completion into an interactive picker request.
    /// The selected candidate is used as the full replacement token.
    pub fn pick_request(&self, line: &str, pos: usize) -> Option<PickRequest> {
        let (start, candidates) = self.pick_candidates(line, pos);
        if candidates.len() <= 1 {
            return None;
        }
        Some(PickRequest {
            line: line.to_owned(),
            start,
            pos,
            candidates,
        })
    }

    /// Candidates for the idle auto-completion popup. Unlike a manual Tab this may contain a
    /// single candidate (and the line is never changed until the user presses Tab to accept).
    pub fn auto_request(&self, line: &str, pos: usize) -> Option<PickRequest> {
        if line.trim().is_empty() {
            return None;
        }
        let (start, candidates) = self.pick_candidates(line, pos);
        if candidates.is_empty() {
            return None;
        }
        Some(PickRequest {
            line: line.to_owned(),
            start,
            pos,
            candidates,
        })
    }
}

/// One candidate shown by the interactive completion picker.
#[derive(Debug, Clone)]
pub struct PickCandidate {
    pub replacement: String,
    pub display: String,
}

/// State needed by the interactive completion picker.
#[derive(Debug, Clone)]
pub struct PickRequest {
    pub line: String,
    pub start: usize,
    pub pos: usize,
    pub candidates: Vec<PickCandidate>,
}

fn finish(cands: Vec<Cand>) -> Vec<Pair> {
    let unique = cands.len() == 1;
    cands
        .into_iter()
        .map(|mut c| {
            if unique && c.append_space_on_unique {
                c.replacement.push(' ');
            }
            Pair {
                display: c.display,
                replacement: c.replacement,
            }
        })
        .collect()
}

impl Completer for ShellHelper {
    type Candidate = Pair;

    fn complete(
        &self,
        line: &str,
        pos: usize,
        _ctx: &Context<'_>,
    ) -> rustyline::Result<(usize, Vec<Pair>)> {
        let (start, cands) = self.completion_candidates(line, pos);
        Ok((start, finish(cands)))
    }
}

fn operator_highlight_at(chars: &[char], i: usize) -> Option<(usize, bool)> {
    let rest: String = chars[i..].iter().take(4).collect();
    let ops: [(&str, bool); 15] = [
        ("2>&1", false),
        ("1>&2", false),
        ("2>>", false),
        ("2>", false),
        ("1>>", false),
        ("1>", false),
        ("&&", true),
        ("||", true),
        (">>", false),
        (">", false),
        ("<", false),
        ("|", true),
        (";", true),
        ("&", true),
        ("\n", true),
    ];
    for (op, conn) in ops {
        if rest.starts_with(op) {
            return Some((op.chars().count(), conn));
        }
    }
    None
}

/// Syntax highlight a single line; returned string must have the same visible width.
pub fn highlight_line(line: &str, color: bool) -> String {
    if !color || line.is_empty() {
        return line.to_owned();
    }
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut out = String::new();
    let mut i = 0;
    let mut expect_command = true;
    while i < len {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' {
            out.push(c);
            i += 1;
            continue;
        }
        if c == '\n' {
            out.push('\n');
            expect_command = true;
            i += 1;
            continue;
        }
        if c == '\'' || c == '"' {
            let start = i;
            i += 1;
            while i < len && chars[i] != c {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            out.push_str(QUOTE_STYLE);
            for ch in &chars[start..i] {
                out.push(*ch);
            }
            out.push_str(RESET);
            expect_command = false;
            continue;
        }
        if let Some((n, conn)) = operator_highlight_at(&chars, i) {
            out.push_str(OPERATOR_STYLE);
            for ch in &chars[i..i + n] {
                out.push(*ch);
            }
            out.push_str(RESET);
            i += n;
            if conn {
                expect_command = true;
            }
            continue;
        }
        let start = i;
        while i < len
            && !matches!(
                chars[i],
                ' ' | '\t' | '\r' | '\n' | '|' | '&' | ';' | '>' | '<' | '\'' | '"'
            )
        {
            i += 1;
        }
        if i == start {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let word: String = chars[start..i].iter().collect();
        let style = if expect_command {
            if is_builtin(&word) {
                BUILTIN_STYLE
            } else {
                COMMAND_STYLE
            }
        } else if word.starts_with('-') {
            OPTION_STYLE
        } else {
            ""
        };
        if style.is_empty() {
            out.push_str(&word);
        } else {
            out.push_str(style);
            out.push_str(&word);
            out.push_str(RESET);
        }
        expect_command = false;
    }
    out
}

impl Highlighter for ShellHelper {
    fn highlight<'l>(&self, line: &'l str, _pos: usize) -> Cow<'l, str> {
        if self.color {
            Cow::Owned(highlight_line(line, true))
        } else {
            Cow::Borrowed(line)
        }
    }

    fn highlight_candidate<'c>(
        &self,
        candidate: &'c str,
        _completion: rustyline::CompletionType,
    ) -> Cow<'c, str> {
        if self.color && candidate.ends_with('\\') {
            Cow::Owned(format!("{DIR_STYLE}{candidate}{RESET}"))
        } else if self.color && is_executable_file(candidate) {
            Cow::Owned(format!("{EXE_STYLE}{candidate}{RESET}"))
        } else {
            Cow::Borrowed(candidate)
        }
    }

    fn highlight_char(
        &self,
        line: &str,
        _pos: usize,
        _kind: rustyline::highlight::CmdKind,
    ) -> bool {
        self.color && !line.is_empty()
    }

    fn highlight_hint<'h>(&self, hint: &'h str) -> Cow<'h, str> {
        if self.color && !hint.is_empty() {
            Cow::Owned(format!("{HINT_STYLE}{hint}{RESET}"))
        } else {
            Cow::Borrowed(hint)
        }
    }
}

impl Hinter for ShellHelper {
    type Hint = String;
    fn hint(&self, line: &str, pos: usize, ctx: &Context<'_>) -> Option<String> {
        HistoryHinter::new().hint(line, pos, ctx)
    }
}

impl Validator for ShellHelper {
    fn validate(&self, _ctx: &mut ValidationContext) -> rustyline::Result<ValidationResult> {
        Ok(ValidationResult::Valid(None))
    }
}

impl Helper for ShellHelper {}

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
    fn analysis_tokens() {
        let a = analyze_prefix("git checkout ma", 16);
        assert_eq!(a.start, 13);
        assert_eq!(a.value, "ma");
        assert_eq!(a.words, vec!["git", "checkout"]);
        let line = "cd \"C:\\Program Files\\";
        let a = analyze_prefix(line, line.len());
        assert_eq!(a.value, "C:\\Program Files\\");
        assert_eq!(a.quote, Some('"'));
    }

    #[test]
    fn analysis_redirect_target() {
        let a = analyze_prefix("echo hi > out", 13);
        assert_eq!(a.value, "out");
        assert!(a.redirect_target);
        assert_eq!(a.words, vec!["echo", "hi"]);
    }

    #[test]
    fn highlighter_same_width() {
        let line = r#"git commit -m "fix a b" | cat"#;
        let h = highlight_line(line, true);
        assert!(h.contains("\x1b["));
        assert_eq!(strip_ansi(&h), line);
        assert_eq!(highlight_line(line, false), line);
    }

    #[test]
    fn command_name_normalize() {
        assert_eq!(normalize_command_word("git"), "git");
        assert_eq!(
            normalize_command_word(r"C:\Program Files\Git\cmd\git.exe"),
            "git"
        );
        assert_eq!(normalize_command_word("GIT.CMD"), "git");
    }

    #[test]
    fn git_subcommand_skips_global_options() {
        let args = vec!["-C".to_owned(), "repo".to_owned(), "checkout".to_owned()];
        assert_eq!(git_subcommand_index(&args), Some(2));
        let args = vec![
            "-c".to_owned(),
            "user.name=x".to_owned(),
            "status".to_owned(),
        ];
        assert_eq!(git_subcommand_index(&args), Some(2));
        let args = vec!["--no-pager".to_owned(), "log".to_owned()];
        assert_eq!(git_subcommand_index(&args), Some(1));
    }

    #[test]
    fn pick_request_general_completion() {
        let base =
            std::env::temp_dir().join(format!("fish-native-picker-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        for name in ["gamma", "beta", "alpha"] {
            std::fs::create_dir_all(base.join(name)).unwrap();
        }
        let helper = ShellHelper::new(false);

        // cd: only directories, sorted, and no trailing space (keep the backslash).
        let line = format!("cd {}\\", base.display());
        let req = helper
            .pick_request(&line, line.len())
            .expect("cd picker request");
        let names: Vec<&str> = req.candidates.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(names.len(), 3);
        assert!(names[0].ends_with("alpha\\"));
        assert!(names[1].ends_with("beta\\"));
        assert!(names[2].ends_with("gamma\\"));
        assert_eq!(req.start, 3);
        assert_eq!(req.pos, line.len());
        assert!(req.candidates[0].replacement.ends_with("alpha\\"));

        let single = format!("cd {}\\al", base.display());
        assert!(helper.pick_request(&single, single.len()).is_none());

        // General (non-cd) completion also gets the picker: files get the
        // trailing space that a unique completion would add.
        std::fs::write(base.join("note.txt"), "note").unwrap();
        std::fs::write(base.join("novel.txt"), "novel").unwrap();
        let file_line = format!("cat {}\\no", base.display());
        let file_req = helper
            .pick_request(&file_line, file_line.len())
            .expect("file completion picker request");
        assert_eq!(file_req.start, 4);
        assert_eq!(file_req.candidates.len(), 2);
        assert!(file_req.candidates[0].display.ends_with("note.txt"));
        assert!(file_req.candidates[1].display.ends_with("novel.txt"));
        assert!(file_req.candidates[0].replacement.ends_with("note.txt "));
        assert!(file_req.candidates[1].replacement.ends_with("novel.txt "));
        let file_single = format!("cat {}\\novel", base.display());
        assert!(
            helper
                .pick_request(&file_single, file_single.len())
                .is_none()
        );

        // A replacement in the middle of a line keeps the suffix.
        let mid_line = format!("cat {}\\no | findstr x", base.display());
        let mid_pos = "cat ".len() + base.display().to_string().len() + "\\no".len();
        let mid_req = helper
            .pick_request(&mid_line, mid_pos)
            .expect("mid-line request");
        assert_eq!(mid_req.pos, mid_pos);
        // Mid-line completion does not add a trailing space before the suffix.
        assert!(mid_req.candidates[0].replacement.ends_with("note.txt"));
        assert!(!mid_req.candidates[0].replacement.ends_with(' '));
        assert!(mid_req.candidates[1].replacement.ends_with("novel.txt"));

        // git path completion is not cd-only either.
        let add_line = format!("git add {}\\", base.display());
        assert!(helper.pick_request(&add_line, add_line.len()).is_some());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn history_hint_is_gray_when_color_is_on() {
        let color = ShellHelper::new(true);
        let out = <ShellHelper as Highlighter>::highlight_hint(&color, "ello");
        assert_eq!(out.as_ref(), "\x1b[90mello\x1b[0m");
        let plain = ShellHelper::new(false);
        let out = <ShellHelper as Highlighter>::highlight_hint(&plain, "ello");
        assert_eq!(out.as_ref(), "ello");
    }

    #[test]
    fn ordered_characters_match_candidates_and_prefixes_come_first() {
        assert!(fuzzy_matches("origin/main", "orm"));
        assert!(fuzzy_matches("origin/main", "ORM"));
        assert!(fuzzy_matches("origin/main", ""));
        assert!(fuzzy_matches("origin/main", "omn"));
        assert!(!fuzzy_matches("origin/main", "mro"));
        assert!(!fuzzy_matches("origin/main", "orx"));

        let cands = filter_string_cands(
            &["archive", "checkout", "clone", "config", "describe"],
            "c",
            true,
        );
        let names: Vec<&str> = cands.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(
            names,
            ["checkout", "clone", "config", "archive", "describe"],
            "prefix matches stay first"
        );

        let cands = filter_string_cands(
            &["archive", "checkout", "clone", "config", "describe"],
            "ch",
            true,
        );
        let names: Vec<&str> = cands.iter().map(|c| c.display.as_str()).collect();
        assert_eq!(
            names,
            ["checkout", "archive"],
            "ordered characters include non-prefix matches"
        );
    }
}
