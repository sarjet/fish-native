//! End-to-end CLI tests for the native Windows shell.

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

static SEQ: AtomicU32 = AtomicU32::new(0);

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_fish-native")
}

struct Tmp(PathBuf);
impl Tmp {
    fn new(tag: &str) -> Self {
        let n = SEQ.fetch_add(1, Ordering::SeqCst);
        let p = std::env::temp_dir().join(format!(
            "fish-native-cli-{}-{}-{}",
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

fn run(cwd: &PathBuf, cmd: &str) -> std::process::Output {
    Command::new(bin())
        .args(["-c", cmd])
        .current_dir(cwd)
        .output()
        .expect("run fish-native")
}

fn stdout(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim_end().to_owned()
}
fn stderr(out: &std::process::Output) -> String {
    String::from_utf8_lossy(&out.stderr).trim_end().to_owned()
}

#[test]
fn quotes_backslashes_and_windows_paths() {
    let t = Tmp::new("quotes");
    let out = run(&t.0, r#"echo "C:\Program Files\Git" 'a b' C:\temp\x"#);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), r"C:\Program Files\Git a b C:\temp\x");
}

#[test]
fn dynamic_variables_and_percent_vars() {
    let t = Tmp::new("vars");
    let out = run(
        &t.0,
        r#"set FOO bar; echo A=$FOO B=%FOO%; set -e FOO; echo C=[$FOO]"#,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "A=bar B=bar\nC=[]");
}

#[test]
fn last_status_and_logical_connectors() {
    let t = Tmp::new("status");
    let out = run(
        &t.0,
        "false; echo $?; false && echo NO; false || echo YES; true && echo AND",
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "1\nYES\nAND");
    let out = run(&t.0, "exit 7");
    assert_eq!(out.status.code(), Some(7));
    let out = run(&t.0, "definitely-not-a-command");
    assert_eq!(out.status.code(), Some(127));
    assert!(stderr(&out).contains("command not found"));
}

#[test]
fn redirection_pipe_and_comment() {
    let t = Tmp::new("redir");
    let out = run(
        &t.0,
        r#"echo line1 > rtest.txt; echo line2 >> rtest.txt; cat rtest.txt; echo hi # trailing comment"#,
    );
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "line1\nline2\nhi");
    assert_eq!(
        fs::read_to_string(t.0.join("rtest.txt"))
            .unwrap()
            .replace("\r\n", "\n"),
        "line1\nline2\n"
    );

    let out = run(&t.0, "echo PIPE-OK | findstr PIPE");
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "PIPE-OK");

    let out = run(&t.0, "echo err-demo 1>&2");
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(out.stdout.is_empty());
    assert_eq!(stderr(&out), "err-demo");
}

#[test]
fn cd_with_spaces_and_bare_drive() {
    let t = Tmp::new("cd");
    let sub = t.0.join("dir with space");
    fs::create_dir_all(&sub).unwrap();
    let p = sub.display().to_string();
    let canonical = fs::canonicalize(&sub).unwrap();
    let canonical = canonical.to_string_lossy();
    let canonical = canonical.trim_start_matches(r"\\?\").to_owned();
    let out = run(&t.0, &format!("cd \"{p}\"; pwd"));
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), canonical);
    // Unquoted path with spaces is accepted by cd (joins the arguments).
    let out = run(&t.0, &format!("cd {p}; pwd"));
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), canonical);

    let drive = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    let out = run(&t.0, &format!("{drive}; pwd"));
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), format!("{drive}\\"));
}

#[test]
fn version_and_help() {
    let out = Command::new(bin()).arg("--version").output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("fish-native 0.1.0"));
    let out = Command::new(bin()).arg("--help").output().unwrap();
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("Tab"));
    assert!(help.contains("git"));
}

#[test]
fn script_file_execution() {
    let t = Tmp::new("script");
    let script = t.0.join("run.fish");
    fs::write(&script, "set NAME world\necho hello $NAME\n").unwrap();
    let out = Command::new(bin())
        .arg(&script)
        .current_dir(&t.0)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "hello world");
}

#[test]
fn path_pathext_cmd_resolution() {
    let t = Tmp::new("pathext");
    fs::write(
        t.0.join("ftest-hello.cmd"),
        "@echo off\r\necho CMD-RESOLVED %1\r\n",
    )
    .unwrap();
    let old_path = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![t.0.clone()];
    paths.extend(std::env::split_paths(&old_path));
    let path = std::env::join_paths(paths).unwrap();
    let out = Command::new(bin())
        .args(["-c", "ftest-hello world"])
        .env("PATH", path)
        .current_dir(&t.0)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out), "CMD-RESOLVED world");
}
