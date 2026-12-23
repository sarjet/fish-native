//! Fast, read-only Git metadata for the prompt and Tab completion.
//! Everything here reads .git files directly; no git process is spawned.

use crate::pathutil::strip_verbatim;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitState {
    pub git_dir: Option<PathBuf>,
    pub common_dir: Option<PathBuf>,
    pub branch: Option<String>,
    pub detached: bool,
    pub operation: Option<String>,
}

fn read_text(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let mut s = String::from_utf8_lossy(&bytes).into_owned();
    s = s.trim_start_matches('\u{feff}').to_owned();
    Some(s)
}

fn resolve_gitdir_from_file(gitfile: &Path) -> Option<PathBuf> {
    let text = read_text(gitfile)?;
    let first = text.lines().next()?.trim();
    let rest = first.strip_prefix("gitdir:")?.trim();
    if rest.is_empty() {
        return None;
    }
    let p = PathBuf::from(rest);
    let p = if p.is_absolute() {
        p
    } else {
        gitfile.parent()?.join(p)
    };
    if p.is_dir() {
        let cleaned = strip_verbatim(&p.to_string_lossy());
        Some(PathBuf::from(cleaned))
    } else {
        None
    }
}

fn is_bare_repo_dir(dir: &Path) -> bool {
    dir.join("HEAD").is_file() && dir.join("objects").is_dir() && dir.join("refs").is_dir()
}

/// Walk up from cwd looking for a .git directory, .git file (worktree), or bare repo.
pub fn find_git_dir(cwd: &Path) -> Option<PathBuf> {
    let mut dir = Some(cwd);
    while let Some(d) = dir {
        let dotgit = d.join(".git");
        if dotgit.is_dir() {
            return Some(PathBuf::from(strip_verbatim(&dotgit.to_string_lossy())));
        }
        if dotgit.is_file() {
            if let Some(found) = resolve_gitdir_from_file(&dotgit) {
                return Some(found);
            }
        }
        if is_bare_repo_dir(d) {
            return Some(PathBuf::from(strip_verbatim(&d.to_string_lossy())));
        }
        dir = d.parent();
    }
    None
}

pub fn common_dir(git_dir: &Path) -> PathBuf {
    let marker = git_dir.join("commondir");
    if let Some(text) = read_text(&marker) {
        let rel = text.trim();
        if !rel.is_empty() {
            let p = PathBuf::from(rel);
            let p = if p.is_absolute() { p } else { git_dir.join(p) };
            return PathBuf::from(strip_verbatim(&p.to_string_lossy()));
        }
    }
    git_dir.to_path_buf()
}

fn sanitize_branch(s: &str) -> Option<String> {
    let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
    let cleaned = cleaned.trim().to_owned();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

fn read_head_branch(git_dir: &Path) -> (Option<String>, bool) {
    let Some(text) = read_text(&git_dir.join("HEAD")) else {
        return (None, false);
    };
    let head = text.lines().next().unwrap_or("").trim();
    if let Some(rest) = head.strip_prefix("ref:") {
        let rest = rest.trim();
        if let Some(name) = rest.strip_prefix("refs/heads/") {
            return (sanitize_branch(name), false);
        }
        if let Some(name) = rest.strip_prefix("refs/") {
            return (sanitize_branch(name), false);
        }
        return (sanitize_branch(rest), false);
    }
    if head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit()) {
        return (sanitize_branch(&head[..7]), true);
    }
    (None, false)
}

fn read_op_branch(git_dir: &Path, file: &str) -> Option<String> {
    let text = read_text(&git_dir.join(file))?;
    let line = text.lines().next()?.trim();
    let line = line.trim_start_matches("refs/heads/");
    sanitize_branch(line)
}

/// Read the current branch, detached HEAD, and in-progress git operation.
pub fn read_git_state(cwd: &Path) -> Option<GitState> {
    let git_dir = find_git_dir(cwd)?;
    let common = common_dir(&git_dir);
    let (mut branch, detached) = read_head_branch(&git_dir);
    let mut operation = None;

    let rebase_merge = git_dir.join("rebase-merge");
    let rebase_apply = git_dir.join("rebase-apply");
    if rebase_merge.is_dir() || rebase_apply.is_dir() {
        let interactive = rebase_merge.join("interactive").exists()
            || git_dir.join("rebase-apply").join("interactive").exists();
        operation = Some(if interactive { "REBASE-i" } else { "REBASE" }.to_owned());
        if detached || branch.is_none() {
            if let Some(name) = read_op_branch(&git_dir, "rebase-merge/head-name")
                .or_else(|| read_op_branch(&git_dir, "rebase-apply/head-name"))
            {
                branch = Some(name);
            }
        }
    } else if git_dir.join("MERGE_HEAD").is_file() {
        operation = Some("MERGING".to_owned());
    } else if git_dir.join("CHERRY_PICK_HEAD").is_file() {
        operation = Some("CHERRY-PICKING".to_owned());
    } else if git_dir.join("REVERT_HEAD").is_file() {
        operation = Some("REVERTING".to_owned());
    } else if git_dir.join("BISECT_LOG").is_file() {
        operation = Some("BISECTING".to_owned());
    }

    Some(GitState {
        git_dir: Some(git_dir),
        common_dir: Some(common),
        branch,
        detached,
        operation,
    })
}

/// Collect refs under refs/<kind>/ (for example refs/heads or refs/remotes).
fn collect_loose_refs(root: &Path, prefix_components: usize) -> Vec<String> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, base, out);
            } else if path.is_file() {
                if let Ok(rel) = path.strip_prefix(base) {
                    let name = rel
                        .components()
                        .map(|c| c.as_os_str().to_string_lossy().into_owned())
                        .collect::<Vec<_>>()
                        .join("/");
                    if !name.is_empty() {
                        out.push(name);
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    if root.is_dir() {
        walk(root, root, &mut out);
    }
    let _ = prefix_components;
    out
}

fn collect_packed_refs(common: &Path, kind: &str) -> Vec<String> {
    let mut out = Vec::new();
    let Some(text) = read_text(&common.join("packed-refs")) else {
        return out;
    };
    let prefix = format!("refs/{kind}/");
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('^') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let _sha = parts.next();
        let Some(name) = parts.next() else { continue };
        if let Some(short) = name.strip_prefix(&prefix) {
            out.push(short.to_owned());
        }
    }
    out
}

fn unique_sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));
    names.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    names
}

pub fn local_branches(cwd: &Path) -> Vec<String> {
    let Some(git_dir) = find_git_dir(cwd) else {
        return Vec::new();
    };
    let common = common_dir(&git_dir);
    let mut names = collect_loose_refs(&common.join("refs").join("heads"), 0);
    names.extend(collect_packed_refs(&common, "heads"));
    unique_sorted(names)
}

pub fn remote_branches(cwd: &Path) -> Vec<String> {
    let Some(git_dir) = find_git_dir(cwd) else {
        return Vec::new();
    };
    let common = common_dir(&git_dir);
    let mut names = collect_loose_refs(&common.join("refs").join("remotes"), 0);
    names.extend(collect_packed_refs(&common, "remotes"));
    names.retain(|n| !n.ends_with("/HEAD") && n != "HEAD");
    unique_sorted(names)
}

pub fn tags(cwd: &Path) -> Vec<String> {
    let Some(git_dir) = find_git_dir(cwd) else {
        return Vec::new();
    };
    let common = common_dir(&git_dir);
    let mut names = collect_loose_refs(&common.join("refs").join("tags"), 0);
    names.extend(collect_packed_refs(&common, "tags"));
    unique_sorted(names)
}

/// Human-readable branch part of the prompt, without parentheses.
pub fn prompt_git_label(cwd: &Path) -> Option<String> {
    let state = read_git_state(cwd)?;
    let branch = state.branch?;
    match state.operation {
        Some(op) => Some(format!("{branch}|{op}")),
        None => Some(branch),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::SeqCst);
            let p = std::env::temp_dir().join(format!(
                "fish-native-git-test-{}-{}-{}",
                std::process::id(),
                tag,
                n
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(p: &Path, s: &str) {
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(p, s).unwrap();
    }

    #[test]
    fn branch_and_operation() {
        let t = Tmp::new("basic");
        write(&t.0.join(".git/HEAD"), "ref: refs/heads/feature/login\n");
        write(
            &t.0.join(".git/refs/heads/main"),
            "0123456789012345678901234567890123456789\n",
        );
        write(
            &t.0.join(".git/refs/heads/feature/login"),
            "0123456789012345678901234567890123456789\n",
        );
        let nested = t.0.join("src").join("deep");
        fs::create_dir_all(&nested).unwrap();
        let st = read_git_state(&nested).unwrap();
        assert_eq!(st.branch.as_deref(), Some("feature/login"));
        assert!(!st.detached);
        assert_eq!(local_branches(&nested), vec!["feature/login", "main"]);
        assert_eq!(prompt_git_label(&nested).as_deref(), Some("feature/login"));
    }

    #[test]
    fn packed_refs_and_detached() {
        let t = Tmp::new("packed");
        write(
            &t.0.join(".git/HEAD"),
            "0123456789abcdef0123456789abcdef01234567\n",
        );
        write(
            &t.0.join(".git/packed-refs"),
            "# pack-refs with: peeled fully-peeled\nabcdef0123456789abcdef0123456789abcdef01 refs/heads/main\nabcdef0123456789abcdef0123456789abcdef01 refs/remotes/origin/dev\n",
        );
        let st = read_git_state(&t.0).unwrap();
        assert_eq!(st.branch.as_deref(), Some("0123456"));
        assert!(st.detached);
        assert_eq!(local_branches(&t.0), vec!["main"]);
        assert_eq!(remote_branches(&t.0), vec!["origin/dev"]);
    }

    #[test]
    fn worktree_gitfile_and_rebase() {
        let t = Tmp::new("wt");
        let repo = t.0.join("repo");
        let wt = t.0.join("worktree");
        let gd = repo.join(".git/worktrees/wt");
        fs::create_dir_all(&wt).unwrap();
        write(&wt.join(".git"), "gitdir: ../repo/.git/worktrees/wt\n");
        write(&gd.join("HEAD"), "ref: refs/heads/wt-branch\n");
        write(&gd.join("commondir"), "../..\n");
        write(&gd.join("rebase-merge/head-name"), "refs/heads/wt-branch\n");
        write(&gd.join("rebase-merge/interactive"), "");
        let st = read_git_state(&wt).unwrap();
        assert_eq!(st.branch.as_deref(), Some("wt-branch"));
        assert_eq!(st.operation.as_deref(), Some("REBASE-i"));
        assert_eq!(prompt_git_label(&wt).as_deref(), Some("wt-branch|REBASE-i"));
    }
}
