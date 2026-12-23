//! The fish-native shell: builtins, pipelines, redirection, and external commands.

use crate::parser::{self, Connector, Pipeline, Redirect, SimpleCommand};
use crate::pathutil::{
    current_dir_clean, display_path, expand_tilde, find_executable, is_executable_file, resolve_cd,
};
use crate::prompt;
use std::env;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

pub const BUILTINS: &[&str] = &[
    "cd", "pwd", "echo", "set", "export", "unset", "exit", "clear", "cls", "help", "ls", "dir",
    "ll", "cat", "type", "which", "mkdir", "true", "false",
];

pub fn is_builtin(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    BUILTINS.iter().any(|b| *b == lower)
}

#[derive(Debug, Default)]
pub struct BuiltinOutput {
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: i32,
}

impl BuiltinOutput {
    pub fn ok(stdout: Vec<u8>) -> Self {
        Self {
            stdout,
            stderr: Vec::new(),
            code: 0,
        }
    }
    pub fn text(s: impl Into<String>) -> Self {
        Self::ok(s.into().into_bytes())
    }
    pub fn error(msg: impl Into<String>) -> Self {
        Self {
            stdout: Vec::new(),
            stderr: msg.into().into_bytes(),
            code: 1,
        }
    }
    pub fn code(code: i32) -> Self {
        Self {
            stdout: Vec::new(),
            stderr: Vec::new(),
            code,
        }
    }
}

pub struct Shell {
    pub last_status: i32,
    pub should_exit: Option<i32>,
    pub color: bool,
    oldpwd: Option<PathBuf>,
}

fn env_get(name: &str) -> Option<String> {
    if let Some(v) = env::var_os(name) {
        return Some(v.to_string_lossy().into_owned());
    }
    for (k, v) in env::vars_os() {
        if k.to_string_lossy().eq_ignore_ascii_case(name) {
            return Some(v.to_string_lossy().into_owned());
        }
    }
    None
}

fn set_env_var(name: &str, value: &str) -> Result<(), String> {
    if name.is_empty() || name.contains('=') || name.contains('\0') {
        return Err(format!("invalid variable name: {name}"));
    }
    unsafe {
        env::set_var(name, value);
    }
    Ok(())
}

fn remove_env_var(name: &str) {
    unsafe {
        env::remove_var(name);
    }
}

fn is_null_path(path: &str) -> bool {
    let p = path.trim();
    p.eq_ignore_ascii_case("nul")
        || p.eq_ignore_ascii_case("nul:")
        || p.eq_ignore_ascii_case("/dev/null")
}

fn write_all_stdout(data: &[u8]) {
    let mut out = io::stdout();
    let _ = out.write_all(data);
    let _ = out.flush();
}

fn write_all_stderr(data: &[u8]) {
    let mut err = io::stderr();
    let _ = err.write_all(data);
    let _ = err.flush();
}

fn open_output_file(r: &Redirect) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.write(true).create(true);
    if r.append {
        opts.append(true);
    } else {
        opts.truncate(true);
    }
    opts.open(&r.path)
}

fn write_redir(r: &Redirect, data: &[u8]) -> Result<(), String> {
    if is_null_path(&r.path) {
        return Ok(());
    }
    let mut f = open_output_file(r).map_err(|e| format!("{}: {}", r.path, e))?;
    f.write_all(data).map_err(|e| format!("{}: {}", r.path, e))
}

fn open_input_stdio(path: &str) -> io::Result<Stdio> {
    if is_null_path(path) {
        return Ok(Stdio::null());
    }
    Ok(Stdio::from(File::open(path)?))
}

fn read_input_all(path: &str) -> io::Result<Vec<u8>> {
    if is_null_path(path) {
        return Ok(Vec::new());
    }
    fs::read(path)
}

fn exit_status_code(status: ExitStatus) -> i32 {
    match status.code() {
        Some(c) => {
            if (c as u32) == 0xC000013A {
                130
            } else {
                c
            }
        }
        None => 1,
    }
}

fn is_hidden(meta: &Metadata, name: &str) -> bool {
    let dot = name.starts_with('.');
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        dot || (meta.file_attributes() & 0x2) != 0
    }
    #[cfg(not(windows))]
    {
        dot
    }
}

fn format_size(n: u64, human: bool) -> String {
    if !human {
        return n.to_string();
    }
    const UNITS: [&str; 5] = ["B", "K", "M", "G", "T"];
    let mut value = n as f64;
    let mut idx = 0;
    while value >= 1024.0 && idx < UNITS.len() - 1 {
        value /= 1024.0;
        idx += 1;
    }
    if idx == 0 {
        format!("{n}B")
    } else {
        format!("{value:.1}{}", UNITS[idx])
    }
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m as u32, d as u32)
}

fn format_time_utc(t: SystemTime) -> String {
    let dur = t.duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        y,
        m,
        d,
        sod / 3600,
        (sod % 3600) / 60
    )
}

fn terminal_width_for_ls() -> usize {
    env::var("COLUMNS")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|n| *n >= 20)
        .unwrap_or(100)
}

fn styled_name(name: &str, meta: &Metadata, symlink: bool, color: bool) -> String {
    if !color {
        return name.to_owned();
    }
    let style = if meta.is_dir() {
        prompt::DIR_STYLE
    } else if symlink {
        "\x1b[36m"
    } else if is_executable_file(name) {
        prompt::EXE_STYLE
    } else {
        ""
    };
    if style.is_empty() {
        name.to_owned()
    } else {
        format!("{style}{name}{}", prompt::RESET)
    }
}

fn column_layout(plain: &[String], rendered: &[String], width: usize) -> String {
    let n = plain.len();
    if n == 0 {
        return String::new();
    }
    let maxw = plain
        .iter()
        .map(|s| s.chars().count())
        .max()
        .unwrap_or(1)
        .max(1);
    let colw = maxw + 2;
    let cols = (width / colw).max(1).min(n);
    let rows = (n + cols - 1) / cols;
    let mut out = String::new();
    for r in 0..rows {
        let mut line = String::new();
        for c in 0..cols {
            let idx = c * rows + r;
            if idx >= n {
                continue;
            }
            let w = plain[idx].chars().count();
            if c + 1 < cols && idx + rows < n {
                line.push_str(&rendered[idx]);
                line.push_str(&" ".repeat(colw.saturating_sub(w)));
            } else {
                line.push_str(&rendered[idx]);
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

fn unescape_echo(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('a') => out.push('\x07'),
            Some('b') => out.push('\x08'),
            Some('e') | Some('E') => out.push('\x1b'),
            Some('f') => out.push('\x0c'),
            Some('v') => out.push('\x0b'),
            Some('\\') => out.push('\\'),
            Some('x') => {
                let mut hex = String::new();
                for _ in 0..2 {
                    if let Some(&c) = chars.peek() {
                        if c.is_ascii_hexdigit() {
                            hex.push(c);
                            chars.next();
                        } else {
                            break;
                        }
                    }
                }
                if let Ok(v) = u32::from_str_radix(&hex, 16) {
                    if let Some(ch) = char::from_u32(v) {
                        out.push(ch);
                    }
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

impl Shell {
    pub fn new(color: bool) -> Self {
        Self {
            last_status: 0,
            should_exit: None,
            color,
            oldpwd: None,
        }
    }

    pub fn lookup_var(&self, name: &str) -> Option<String> {
        let upper = name.to_ascii_uppercase();
        match upper.as_str() {
            "PWD" => Some(display_path(&current_dir_clean())),
            "OLDPWD" => self.oldpwd.as_ref().map(|p| display_path(p)),
            "?" | "STATUS" | "LASTEXITCODE" => Some(self.last_status.to_string()),
            "PID" => Some(std::process::id().to_string()),
            "HOME" => Some(display_path(&crate::pathutil::home_dir())),
            "USERNAME" | "USER" => Some(prompt::user_name()),
            "COMPUTERNAME" | "HOSTNAME" => Some(prompt::host_name()),
            _ => env_get(name),
        }
    }

    pub fn execute_line(&mut self, line: &str) -> i32 {
        let parsed = match parser::parse(line) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("fish-native: {e}");
                self.last_status = 2;
                return 2;
            }
        };
        let mut status = self.last_status;
        for item in parsed {
            let run = match item.connector {
                Connector::Always => true,
                Connector::And => status == 0,
                Connector::Or => status != 0,
            };
            if !run {
                continue;
            }
            // Expand variables only when the command is actually about to run,
            // so that values set by earlier commands on the same line/script work.
            let expanded = self.expand_pipeline(&item.pipeline);
            status = self.run_pipeline(&expanded);
            self.last_status = status;
            if self.should_exit.is_some() {
                break;
            }
        }
        self.last_status = status;
        status
    }

    fn expand_pipeline(&self, pipeline: &Pipeline) -> Pipeline {
        let lookup = |name: &str| self.lookup_var(name);
        let expand = |s: &str| parser::expand_token(s, &lookup);
        let commands = pipeline
            .commands
            .iter()
            .map(|c| SimpleCommand {
                args: c.args.iter().map(|a| expand(a.as_str())).collect(),
                stdin: c.stdin.as_ref().map(|s| expand(s.as_str())),
                stdout: c.stdout.as_ref().map(|r| Redirect {
                    path: expand(r.path.as_str()),
                    append: r.append,
                }),
                stderr: c.stderr.as_ref().map(|r| Redirect {
                    path: expand(r.path.as_str()),
                    append: r.append,
                }),
                stderr_to_stdout: c.stderr_to_stdout,
                stdout_to_stderr: c.stdout_to_stderr,
            })
            .collect();
        Pipeline { commands }
    }

    fn run_pipeline(&mut self, pipeline: &Pipeline) -> i32 {
        if pipeline.commands.len() == 1 {
            let cmd = &pipeline.commands[0];
            if cmd.args.len() == 1 && is_drive_root_token(&cmd.args[0]) {
                let cwd = current_dir_clean();
                match resolve_cd(&cmd.args[0], &cwd) {
                    Ok(target) => match env::set_current_dir(&target) {
                        Ok(()) => {
                            self.oldpwd = Some(cwd);
                            return 0;
                        }
                        Err(e) => {
                            eprintln!("fish-native: {}: {}", cmd.args[0], e);
                            return 1;
                        }
                    },
                    Err(e) => {
                        eprintln!("fish-native: {e}");
                        return 1;
                    }
                }
            }
            if is_builtin(&cmd.args[0]) {
                return self.run_builtin_single(cmd);
            }
            return self.run_external_single(cmd);
        }
        self.run_pipeline_multi(pipeline)
    }

    fn run_builtin_single(&mut self, cmd: &SimpleCommand) -> i32 {
        let stdin_data = if let Some(p) = &cmd.stdin {
            match read_input_all(p) {
                Ok(d) => Some(d),
                Err(e) => {
                    eprintln!("fish-native: {p}: {e}");
                    return 1;
                }
            }
        } else {
            None
        };
        let out = self.run_builtin(&cmd.args, stdin_data.as_deref());
        match self.route_builtin_output(cmd, out, false) {
            Ok((_, code)) => code,
            Err(msg) => {
                eprintln!("fish-native: {msg}");
                1
            }
        }
    }

    /// Write builtin output according to redirects. When capture is true, return stdout bytes.
    fn route_builtin_output(
        &self,
        cmd: &SimpleCommand,
        mut out: BuiltinOutput,
        capture: bool,
    ) -> Result<(Option<Vec<u8>>, i32), String> {
        let mut stdout = out.stdout;
        if cmd.stderr_to_stdout {
            stdout.extend_from_slice(&out.stderr);
            out.stderr.clear();
        }
        if cmd.stdout_to_stderr && cmd.stdout.is_none() && !cmd.stderr_to_stdout {
            out.stderr.extend_from_slice(&stdout);
            stdout.clear();
        }
        if let Some(r) = &cmd.stdout {
            write_redir(r, &stdout)?;
            stdout.clear();
        }
        if let Some(r) = &cmd.stderr {
            write_redir(r, &out.stderr)?;
        } else if !out.stderr.is_empty() {
            write_all_stderr(&out.stderr);
        }
        if capture {
            Ok((Some(stdout), out.code))
        } else {
            if !stdout.is_empty() {
                write_all_stdout(&stdout);
            }
            Ok((None, out.code))
        }
    }

    fn run_external_single(&self, cmd: &SimpleCommand) -> i32 {
        let mut command = Command::new(program_for_command(&cmd.args[0]));
        command.args(&cmd.args[1..]);

        if let Some(p) = &cmd.stdin {
            match open_input_stdio(p) {
                Ok(s) => {
                    command.stdin(s);
                }
                Err(e) => {
                    eprintln!("fish-native: {p}: {e}");
                    return 1;
                }
            }
        }

        let mut stdout_null = false;
        let mut stdout_file: Option<File> = None;
        if let Some(r) = &cmd.stdout {
            if is_null_path(&r.path) {
                command.stdout(Stdio::null());
                stdout_null = true;
            } else {
                match open_output_file(r) {
                    Ok(f) => stdout_file = Some(f),
                    Err(e) => {
                        eprintln!("fish-native: {}: {}", r.path, e);
                        return 1;
                    }
                }
            }
        }
        let mut stderr_null = false;
        let mut stderr_file: Option<File> = None;
        if let Some(r) = &cmd.stderr {
            if is_null_path(&r.path) {
                command.stderr(Stdio::null());
                stderr_null = true;
            } else {
                match open_output_file(r) {
                    Ok(f) => stderr_file = Some(f),
                    Err(e) => {
                        eprintln!("fish-native: {}: {}", r.path, e);
                        return 1;
                    }
                }
            }
        }

        if cmd.stderr_to_stdout && !stderr_null && stderr_file.is_none() {
            if let Some(f) = stdout_file.as_ref() {
                match f.try_clone() {
                    Ok(c) => {
                        command.stderr(Stdio::from(c));
                    }
                    Err(e) => {
                        eprintln!("fish-native: redirect error: {e}");
                        return 1;
                    }
                }
            } else if stdout_null {
                command.stderr(Stdio::null());
            }
        }
        if cmd.stdout_to_stderr && !stdout_null && stdout_file.is_none() {
            if let Some(f) = stderr_file.as_ref() {
                match f.try_clone() {
                    Ok(c) => {
                        command.stdout(Stdio::from(c));
                    }
                    Err(e) => {
                        eprintln!("fish-native: redirect error: {e}");
                        return 1;
                    }
                }
            } else if stderr_null {
                command.stdout(Stdio::null());
            }
        }
        if let Some(f) = stdout_file {
            command.stdout(Stdio::from(f));
        }
        if let Some(f) = stderr_file {
            command.stderr(Stdio::from(f));
        }

        match command.status() {
            Ok(status) => exit_status_code(status),
            Err(e) => {
                report_spawn_error(&cmd.args[0], &e);
                spawn_error_code(&e)
            }
        }
    }

    fn run_pipeline_multi(&mut self, pipeline: &Pipeline) -> i32 {
        let cmds = &pipeline.commands;
        let n = cmds.len();
        let mut prev: Option<Vec<u8>> = None;
        let mut last_status = 0;
        for (idx, cmd) in cmds.iter().enumerate() {
            let is_last = idx + 1 == n;
            if is_builtin(&cmd.args[0]) {
                let stdin_data: Option<Vec<u8>> = if let Some(p) = &cmd.stdin {
                    match read_input_all(p) {
                        Ok(d) => Some(d),
                        Err(e) => {
                            eprintln!("fish-native: {p}: {e}");
                            return 1;
                        }
                    }
                } else if idx > 0 {
                    Some(prev.take().unwrap_or_default())
                } else {
                    None
                };
                let out = self.run_builtin(&cmd.args, stdin_data.as_deref());
                match self.route_builtin_output(cmd, out, !is_last) {
                    Ok((captured, code)) => {
                        last_status = code;
                        if !is_last {
                            prev = Some(captured.unwrap_or_default());
                        }
                    }
                    Err(msg) => {
                        eprintln!("fish-native: {msg}");
                        last_status = 1;
                        break;
                    }
                }
            } else {
                let (captured, code) =
                    self.run_external_pipeline(cmd, idx == 0, is_last, prev.take());
                last_status = code;
                if !is_last {
                    prev = Some(captured.unwrap_or_default());
                }
            }
            if self.should_exit.is_some() {
                break;
            }
        }
        last_status
    }

    /// Run one external command inside a pipeline. Non-last stdout is captured.
    /// The last command inherits stdout so interactive programs (git pager, less) work.
    fn run_external_pipeline(
        &self,
        cmd: &SimpleCommand,
        first: bool,
        is_last: bool,
        mut prev: Option<Vec<u8>>,
    ) -> (Option<Vec<u8>>, i32) {
        let mut command = Command::new(program_for_command(&cmd.args[0]));
        command.args(&cmd.args[1..]);

        let mut stdin_to_write: Option<Vec<u8>> = None;
        if let Some(p) = &cmd.stdin {
            match open_input_stdio(p) {
                Ok(s) => {
                    command.stdin(s);
                }
                Err(e) => {
                    eprintln!("fish-native: {p}: {e}");
                    return (None, 1);
                }
            }
        } else if first {
            command.stdin(Stdio::inherit());
        } else {
            command.stdin(Stdio::piped());
            stdin_to_write = Some(prev.take().unwrap_or_default());
        }

        let mut stdout_null = false;
        let mut stdout_file: Option<File> = None;
        let mut capture_stdout = false;
        if let Some(r) = &cmd.stdout {
            if is_null_path(&r.path) {
                command.stdout(Stdio::null());
                stdout_null = true;
            } else {
                match open_output_file(r) {
                    Ok(f) => stdout_file = Some(f),
                    Err(e) => {
                        eprintln!("fish-native: {}: {}", r.path, e);
                        return (None, 1);
                    }
                }
            }
        } else if !is_last {
            command.stdout(Stdio::piped());
            capture_stdout = true;
        }

        let mut stderr_null = false;
        let mut stderr_file: Option<File> = None;
        let mut capture_stderr = false;
        if let Some(r) = &cmd.stderr {
            if is_null_path(&r.path) {
                command.stderr(Stdio::null());
                stderr_null = true;
            } else {
                match open_output_file(r) {
                    Ok(f) => stderr_file = Some(f),
                    Err(e) => {
                        eprintln!("fish-native: {}: {}", r.path, e);
                        return (None, 1);
                    }
                }
            }
        } else if cmd.stderr_to_stdout && !stderr_null && stderr_file.is_none() {
            if capture_stdout {
                command.stderr(Stdio::piped());
                capture_stderr = true;
            } else if let Some(f) = stdout_file.as_ref() {
                match f.try_clone() {
                    Ok(c) => {
                        command.stderr(Stdio::from(c));
                    }
                    Err(e) => {
                        eprintln!("fish-native: redirect error: {e}");
                        return (None, 1);
                    }
                }
            } else if stdout_null {
                command.stderr(Stdio::null());
            }
        }

        if cmd.stdout_to_stderr && !stdout_null && stdout_file.is_none() {
            if let Some(f) = stderr_file.as_ref() {
                match f.try_clone() {
                    Ok(c) => {
                        command.stdout(Stdio::from(c));
                    }
                    Err(e) => {
                        eprintln!("fish-native: redirect error: {e}");
                        return (None, 1);
                    }
                }
            } else if stderr_null {
                command.stdout(Stdio::null());
            }
        }
        if let Some(f) = stdout_file {
            command.stdout(Stdio::from(f));
        }
        if let Some(f) = stderr_file {
            command.stderr(Stdio::from(f));
        }

        let mut child = match command.spawn() {
            Ok(c) => c,
            Err(e) => {
                report_spawn_error(&cmd.args[0], &e);
                return (None, spawn_error_code(&e));
            }
        };

        let writer = if let Some(data) = stdin_to_write {
            if let Some(mut si) = child.stdin.take() {
                Some(std::thread::spawn(move || {
                    let _ = si.write_all(&data);
                }))
            } else {
                None
            }
        } else {
            None
        };

        if capture_stdout {
            let output = match child.wait_with_output() {
                Ok(o) => o,
                Err(e) => {
                    eprintln!("fish-native: {}", e);
                    return (None, 1);
                }
            };
            if let Some(h) = writer {
                let _ = h.join();
            }
            let mut out = output.stdout;
            if capture_stderr {
                out.extend_from_slice(&output.stderr);
            }
            (Some(out), exit_status_code(output.status))
        } else {
            let status = match child.wait() {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("fish-native: {}", e);
                    return (None, 1);
                }
            };
            if let Some(h) = writer {
                let _ = h.join();
            }
            (None, exit_status_code(status))
        }
    }

    fn run_builtin(&mut self, args: &[String], stdin: Option<&[u8]>) -> BuiltinOutput {
        let name = args[0].to_ascii_lowercase();
        match name.as_str() {
            "cd" => self.builtin_cd(args),
            "pwd" => self.builtin_pwd(args),
            "echo" => self.builtin_echo(args),
            "set" => self.builtin_set(args),
            "export" => self.builtin_export(args),
            "unset" => self.builtin_unset(args),
            "exit" => self.builtin_exit(args),
            "clear" | "cls" => BuiltinOutput::ok(b"\x1b[2J\x1b[H".to_vec()),
            "help" => self.builtin_help(),
            "ls" | "dir" => self.builtin_ls(args, false),
            "ll" => self.builtin_ls(args, true),
            "cat" => self.builtin_cat(args, stdin),
            "type" => self.builtin_type(args, true),
            "which" => self.builtin_type(args, false),
            "mkdir" => self.builtin_mkdir(args),
            "true" => BuiltinOutput::code(0),
            "false" => BuiltinOutput::code(1),
            _ => BuiltinOutput::error(format!("fish-native: unknown builtin: {name}\n")),
        }
    }

    fn builtin_cd(&mut self, args: &[String]) -> BuiltinOutput {
        let rest: Vec<&String> = args[1..]
            .iter()
            .filter(|a| a.as_str() != "/d" && a.as_str() != "-d")
            .collect();
        let current = current_dir_clean();
        let target = if rest.is_empty() {
            match resolve_cd("", &current) {
                Ok(p) => p,
                Err(e) => return BuiltinOutput::error(format!("{e}\n")),
            }
        } else if rest.len() == 1 && rest[0] == "-" {
            match &self.oldpwd {
                Some(p) => p.clone(),
                None => return BuiltinOutput::error("cd: OLDPWD is not set\n"),
            }
        } else {
            let joined = rest
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            match resolve_cd(&joined, &current) {
                Ok(p) => p,
                Err(e) => return BuiltinOutput::error(format!("{e}\n")),
            }
        };
        match env::set_current_dir(&target) {
            Ok(()) => {
                self.oldpwd = Some(current);
                BuiltinOutput::ok(Vec::new())
            }
            Err(e) => BuiltinOutput::error(format!("cd: {}: {}\n", display_path(&target), e)),
        }
    }

    fn builtin_pwd(&self, _args: &[String]) -> BuiltinOutput {
        BuiltinOutput::text(format!("{}\n", display_path(&current_dir_clean())))
    }

    fn builtin_echo(&self, args: &[String]) -> BuiltinOutput {
        let mut newline = true;
        let mut spaces = true;
        let mut escapes = false;
        let mut idx = 1;
        while idx < args.len() {
            let a = &args[idx];
            if a == "--" {
                idx += 1;
                break;
            }
            if a.starts_with('-') && a.len() > 1 {
                let mut ok = true;
                for ch in a[1..].chars() {
                    match ch {
                        'n' => newline = false,
                        's' => spaces = false,
                        'e' => escapes = true,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if !ok {
                    break;
                }
                idx += 1;
                continue;
            }
            break;
        }
        let mut out = String::new();
        for (i, arg) in args[idx..].iter().enumerate() {
            if i > 0 && spaces {
                out.push(' ');
            }
            if escapes {
                out.push_str(&unescape_echo(arg));
            } else {
                out.push_str(arg);
            }
        }
        if newline {
            out.push('\n');
        }
        BuiltinOutput::ok(out.into_bytes())
    }

    fn builtin_set(&self, args: &[String]) -> BuiltinOutput {
        let mut erase = false;
        let mut append = false;
        let mut query = false;
        let mut i = 1;
        while i < args.len() {
            match args[i].as_str() {
                "-e" | "--erase" => erase = true,
                "-q" | "--query" => query = true,
                "-a" | "--append" => append = true,
                "-g" | "-x" | "-gx" | "-xg" | "-U" | "-u" | "--global" | "--export"
                | "--universal" => {}
                "--" => {
                    i += 1;
                    break;
                }
                s if s.starts_with('-') && s.len() > 1 => break,
                _ => break,
            }
            i += 1;
        }
        let rest = &args[i..];
        if rest.is_empty() {
            if query {
                return BuiltinOutput::code(0);
            }
            let mut lines = String::new();
            let mut vars: Vec<(String, String)> = env::vars_os()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.to_string_lossy().into_owned(),
                    )
                })
                .collect();
            vars.sort_by(|a, b| a.0.to_ascii_lowercase().cmp(&b.0.to_ascii_lowercase()));
            for (k, v) in vars {
                lines.push_str(&format!("{k}={v}\n"));
            }
            return BuiltinOutput::text(lines);
        }
        if query {
            let all = rest.iter().all(|n| env_get(n).is_some());
            return BuiltinOutput::code(if all { 0 } else { 1 });
        }
        if erase {
            for name in rest {
                remove_env_var(name);
            }
            return BuiltinOutput::code(0);
        }
        let name = &rest[0];
        let values = &rest[1..];
        let sep = if name.eq_ignore_ascii_case("PATH") {
            ";"
        } else {
            " "
        };
        let joined = values.join(sep);
        let value = if append {
            let old = env_get(name).unwrap_or_default();
            if old.is_empty() {
                joined
            } else {
                format!("{old}{sep}{joined}")
            }
        } else {
            joined
        };
        match set_env_var(name, &value) {
            Ok(()) => BuiltinOutput::code(0),
            Err(e) => BuiltinOutput::error(format!("set: {e}\n")),
        }
    }

    fn builtin_export(&self, args: &[String]) -> BuiltinOutput {
        if args.len() == 1 {
            return self.builtin_set(&["set".to_owned()]);
        }
        for arg in &args[1..] {
            if let Some((name, value)) = arg.split_once('=') {
                if let Err(e) = set_env_var(name, value) {
                    return BuiltinOutput::error(format!("export: {e}\n"));
                }
            } else if env_get(arg).is_none() {
                if let Err(e) = set_env_var(arg, "") {
                    return BuiltinOutput::error(format!("export: {e}\n"));
                }
            }
        }
        BuiltinOutput::code(0)
    }

    fn builtin_unset(&self, args: &[String]) -> BuiltinOutput {
        for arg in &args[1..] {
            remove_env_var(arg);
        }
        BuiltinOutput::code(0)
    }

    fn builtin_exit(&mut self, args: &[String]) -> BuiltinOutput {
        let code = if args.len() >= 2 {
            match args[1].trim().parse::<i32>() {
                Ok(v) => v,
                Err(_) => {
                    let msg = format!("exit: {}: numeric argument required\n", args[1]);
                    self.should_exit = Some(2);
                    return BuiltinOutput {
                        stdout: Vec::new(),
                        stderr: msg.into_bytes(),
                        code: 2,
                    };
                }
            }
        } else {
            self.last_status
        };
        self.should_exit = Some(code);
        BuiltinOutput::code(code)
    }

    fn builtin_type(&self, args: &[String], is_type: bool) -> BuiltinOutput {
        let mut out = String::new();
        let mut err = String::new();
        let mut code = 0;
        for name in &args[1..] {
            if is_builtin(name) {
                if is_type {
                    out.push_str(&format!("{name} is a shell builtin\n"));
                } else {
                    out.push_str(&format!("{name}\n"));
                }
                continue;
            }
            match find_executable(name) {
                Some(p) => {
                    if is_type {
                        out.push_str(&format!("{name} is {}\n", display_path(&p)));
                    } else {
                        out.push_str(&format!("{}\n", display_path(&p)));
                    }
                }
                None => {
                    if is_type {
                        err.push_str(&format!("type: {name} not found\n"));
                    } else {
                        err.push_str(&format!("{name} not found\n"));
                    }
                    code = 1;
                }
            }
        }
        BuiltinOutput {
            stdout: out.into_bytes(),
            stderr: err.into_bytes(),
            code,
        }
    }

    fn builtin_mkdir(&self, args: &[String]) -> BuiltinOutput {
        let cwd = current_dir_clean();
        let mut err = String::new();
        let mut code = 0;
        let mut saw = false;
        for arg in &args[1..] {
            if arg == "-p" || arg == "--parents" {
                continue;
            }
            saw = true;
            let expanded = expand_tilde(arg);
            let p = PathBuf::from(&expanded);
            let p = if p.is_absolute() || p.has_root() {
                p
            } else {
                cwd.join(p)
            };
            if let Err(e) = fs::create_dir_all(&p) {
                err.push_str(&format!("mkdir: {arg}: {e}\n"));
                code = 1;
            }
        }
        if !saw {
            err.push_str("mkdir: missing operand\n");
            code = 1;
        }
        BuiltinOutput {
            stdout: Vec::new(),
            stderr: err.into_bytes(),
            code,
        }
    }

    fn builtin_cat(&self, args: &[String], stdin: Option<&[u8]>) -> BuiltinOutput {
        let mut out = Vec::new();
        let mut err = Vec::new();
        let mut code = 0;
        let files: Vec<&String> = args[1..].iter().filter(|a| a.as_str() != "--").collect();
        if files.is_empty() {
            if let Some(data) = stdin {
                out.extend_from_slice(data);
            } else {
                let mut buf = Vec::new();
                match io::stdin().read_to_end(&mut buf) {
                    Ok(_) => out.extend_from_slice(&buf),
                    Err(e) => {
                        err.extend_from_slice(format!("cat: {e}\n").as_bytes());
                        code = 1;
                    }
                }
            }
        } else {
            for f in files {
                match fs::read(f) {
                    Ok(data) => out.extend_from_slice(&data),
                    Err(e) => {
                        err.extend_from_slice(format!("cat: {f}: {e}\n").as_bytes());
                        code = 1;
                    }
                }
            }
        }
        BuiltinOutput {
            stdout: out,
            stderr: err,
            code,
        }
    }

    fn builtin_ls(&self, args: &[String], default_long: bool) -> BuiltinOutput {
        let mut all = false;
        let mut long = default_long;
        let mut human = false;
        let mut one = false;
        let mut targets: Vec<String> = Vec::new();
        let mut opts = true;
        for a in &args[1..] {
            if opts && a == "--" {
                opts = false;
                continue;
            }
            if opts && a.starts_with('-') && a.len() > 1 {
                let mut ok = true;
                for ch in a[1..].chars() {
                    match ch {
                        'a' => all = true,
                        'l' => long = true,
                        'h' => human = true,
                        '1' => one = true,
                        _ => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok {
                    continue;
                }
            }
            targets.push(a.clone());
        }
        if targets.is_empty() {
            targets.push(".".to_owned());
        }
        let cwd = current_dir_clean();
        let mut out = String::new();
        let mut err = String::new();
        let mut code = 0;
        let multiple = targets.len() > 1;
        let width = terminal_width_for_ls();

        for (ti, target) in targets.iter().enumerate() {
            let expanded = expand_tilde(target);
            let raw = PathBuf::from(&expanded);
            let path = if raw.is_absolute() || raw.has_root() {
                raw
            } else {
                cwd.join(&raw)
            };
            let smeta = match fs::symlink_metadata(&path) {
                Ok(m) => m,
                Err(e) => {
                    err.push_str(&format!("ls: {target}: {e}\n"));
                    code = 1;
                    continue;
                }
            };
            if smeta.is_dir() {
                if multiple {
                    if !out.is_empty() {
                        out.push('\n');
                    }
                    out.push_str(&format!("{target}:\n"));
                }
                let rd = match fs::read_dir(&path) {
                    Ok(r) => r,
                    Err(e) => {
                        err.push_str(&format!("ls: {target}: {e}\n"));
                        code = 1;
                        continue;
                    }
                };
                let mut entries: Vec<(String, Metadata, bool)> = Vec::new();
                for ent in rd {
                    let ent = match ent {
                        Ok(e) => e,
                        Err(_) => continue,
                    };
                    let name = ent.file_name().to_string_lossy().into_owned();
                    let sm = match fs::symlink_metadata(ent.path()) {
                        Ok(m) => m,
                        Err(_) => continue,
                    };
                    if !all && is_hidden(&sm, &name) {
                        continue;
                    }
                    let is_link = ent.file_type().map(|t| t.is_symlink()).unwrap_or(false);
                    entries.push((name, sm, is_link));
                }
                entries.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                if entries.is_empty() {
                    continue;
                }
                if long {
                    for (name, meta, is_link) in &entries {
                        let kind = if meta.is_dir() {
                            'd'
                        } else if *is_link {
                            'l'
                        } else {
                            '-'
                        };
                        let size = if meta.is_dir() { 0 } else { meta.len() };
                        let tm = meta
                            .modified()
                            .map(format_time_utc)
                            .unwrap_or_else(|_| "0000-00-00 00:00".to_owned());
                        let rendered = styled_name(name, meta, *is_link, self.color);
                        out.push_str(&format!(
                            "{kind} {:>8} {tm} {rendered}\n",
                            format_size(size, human)
                        ));
                    }
                } else {
                    let mut plain = Vec::new();
                    let mut rendered = Vec::new();
                    for (name, meta, is_link) in &entries {
                        plain.push(name.clone());
                        rendered.push(styled_name(name, meta, *is_link, self.color));
                    }
                    if one || plain.len() == 1 {
                        for r in &rendered {
                            out.push_str(r);
                            out.push('\n');
                        }
                    } else {
                        out.push_str(&column_layout(&plain, &rendered, width));
                    }
                }
            } else {
                let is_link = smeta.file_type().is_symlink();
                if long {
                    let kind = if is_link { 'l' } else { '-' };
                    let tm = smeta
                        .modified()
                        .map(format_time_utc)
                        .unwrap_or_else(|_| "0000-00-00 00:00".to_owned());
                    let rendered = styled_name(target, &smeta, is_link, self.color);
                    out.push_str(&format!(
                        "{kind} {:>8} {tm} {rendered}\n",
                        format_size(smeta.len(), human)
                    ));
                } else {
                    out.push_str(&styled_name(target, &smeta, is_link, self.color));
                    out.push('\n');
                }
                let _ = ti;
            }
        }
        BuiltinOutput {
            stdout: out.into_bytes(),
            stderr: err.into_bytes(),
            code,
        }
    }

    fn builtin_help(&self) -> BuiltinOutput {
        let text = r#"fish-native - a lightweight native Windows fish-style shell (no MSYS needed)

Usage:
  fish-native [options] [script]
  fish-native -c <command>

Options:
  -c <command>     Run a command and exit
  -h, --help       Show this help
  -V, --version    Show version
  --no-color       Disable colors

Builtins:
  cd pwd echo set export unset exit clear cls help ls dir ll cat type which mkdir true false

Prompt:
  user@host C:\full\path\here (branch) >
  * full Windows-style path
  * git branch and in-progress git operation read directly from .git
  * colors for path, branch, errors, and command line syntax
  * d: or D:\ switches to D:\

Tab completion:
  Tab        commands, files/directories, git subcommands, git branches
  Tab Tab    list multiple candidates
  Up/Down    history (saved in %LOCALAPPDATA%\fish-native\history)
  Ctrl+C     cancel line / stop child command
  Ctrl+D     exit on an empty line
  Ctrl+L     clear screen

Git examples:
  git status
  git add .
  git commit -m "message"
  git branch
  git checkout <Tab>
  git switch <Tab>

Notes:
  * Backslash in paths is literal; use single or double quotes for spaces.
  * $NAME, %NAME%, and $env:NAME expand environment variables.
  * Supports | pipes, > >> < 2> 2>> 2>&1, &&, ||, and ;.
  * External commands are ordinary Windows processes; git is invoked normally.
"#;
        BuiltinOutput::text(text)
    }
}

fn report_spawn_error(program: &str, err: &io::Error) {
    if err.kind() == io::ErrorKind::NotFound {
        eprintln!("fish-native: command not found: {program}");
    } else if err.kind() == io::ErrorKind::PermissionDenied {
        eprintln!("fish-native: cannot execute {program}: {err}");
    } else {
        eprintln!("fish-native: failed to start {program}: {err}");
    }
}

/// Resolve PATH/PATHEXT the way cmd does, so bare names such as npm (npm.cmd)
/// also work, not only names ending in .exe.
fn program_for_command(arg: &str) -> PathBuf {
    find_executable(arg).unwrap_or_else(|| PathBuf::from(arg))
}

fn is_drive_root_token(token: &str) -> bool {
    let b = token.as_bytes();
    match b {
        [d, b':'] if d.is_ascii_alphabetic() => true,
        [d, b':', sep] if d.is_ascii_alphabetic() && (*sep == b'\\' || *sep == b'/') => true,
        _ => false,
    }
}

fn spawn_error_code(err: &io::Error) -> i32 {
    match err.kind() {
        io::ErrorKind::NotFound => 127,
        io::ErrorKind::PermissionDenied => 126,
        _ => 1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_and_size() {
        let t = UNIX_EPOCH + std::time::Duration::from_secs(0);
        assert_eq!(format_time_utc(t), "1970-01-01 00:00");
        assert_eq!(format_size(512, false), "512");
        assert_eq!(format_size(2048, true), "2.0K");
    }

    #[test]
    fn echo_flags() {
        let mut sh = Shell::new(false);
        let out = sh.run_builtin(&["echo".into(), "-n".into(), "hi".into()], None);
        assert_eq!(out.stdout, b"hi");
        let out = sh.run_builtin(&["echo".into(), "a".into(), "b".into()], None);
        assert_eq!(out.stdout, b"a b\n");
        let out = sh.run_builtin(&["echo".into(), "-e".into(), r"a\nb".into()], None);
        assert_eq!(out.stdout, b"a\nb\n");
    }

    #[test]
    fn echo_redirect_roundtrip() {
        let sh = Shell::new(false);
        let tmp =
            std::env::temp_dir().join(format!("fish-native-redir-{}.txt", std::process::id()));
        let cmdline = format!("echo REDIR-OK > \"{}\"", display_path(&tmp));
        let mut shell = Shell::new(false);
        let code = shell.execute_line(&cmdline);
        assert_eq!(code, 0);
        let data = fs::read_to_string(&tmp).unwrap();
        assert_eq!(data.trim(), "REDIR-OK");
        let _ = fs::remove_file(&tmp);
        let _ = sh;
    }

    #[test]
    fn pwd_is_windows_style() {
        let sh = Shell::new(false);
        let out = sh.builtin_pwd(&["pwd".into()]);
        assert!(out.code == 0);
        let s = String::from_utf8_lossy(&out.stdout);
        assert!(
            s.contains(':'),
            "expected a drive-qualified Windows path, got {s:?}"
        );
    }
}
