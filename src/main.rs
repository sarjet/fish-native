mod completion;
mod config;
mod git;
mod parser;
mod pathutil;
mod picker;
mod prompt;
mod shell;
mod term;

use completion::ShellHelper;
use rustyline::config::{ColorMode, CompletionType, Config};
use rustyline::error::ReadlineError;
use rustyline::{
    Cmd, ConditionalEventHandler, Editor, Event, EventContext, EventHandler, KeyCode, KeyEvent,
    Modifiers, RepeatCount,
};
use shell::Shell;
use std::collections::HashSet;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() {
    let code = run();
    std::process::exit(code);
}

fn print_help() {
    let text = r#"fish-native - a lightweight native Windows fish-style shell (no MSYS needed)

Usage:
  fish-native [options] [script-file]
  fish-native -c "command"

Options:
  -c, --command <command>   Run a command and exit (may be repeated)
  -h, --help                Show this help
  -V, --version             Show version
      --no-color            Disable ANSI colors

Interactive keys:
  Tab             open the completion panel (multi-candidate completions)
  Shift+Tab       previous candidate in the panel
  Right / Ctrl+F  accept the gray autosuggestion at the end of the line
  Up / Down       history (outside the panel)
  Ctrl+C          cancel the current line / interrupt a child process
  Ctrl+D          exit an empty line
  Ctrl+L          clear screen

Idle auto-completion (setting.yaml beside the exe, or in the current directory):
  local:
    autocomplete: 2 #sec
  After that pause the candidate panel opens below the line by itself. The file or key
  missing means 2s; 0 disables it. The typed line and cursor are never changed by the
  popup: type, Backspace/Delete edit the line at its cursor and refresh the candidates.

Completion panel (several candidates per row; line is untouched until Tab):
  arrows          choose a candidate (Right/Left next/previous, Up/Down by row)
  PgUp / PgDn     jump a page
  Tab             accept the highlighted candidate: fill the line and close the panel
  Shift+Tab       previous candidate
  typing          insert at the actual cursor position; Backspace/Delete remove characters
  Space           an ordinary space (it edits the line, it is not an accept key)
  Enter           execute the line exactly as typed; only Tab replaces it with a candidate
  Esc             close the panel, keeping the typed line and cursor position

Builtins:
  cd pwd echo set export unset exit clear cls help ls dir ll cat type which mkdir true false

Examples:
  git status
  git add .
  git commit -m "message"
  git checkout <Tab>          complete branches
  git switch <Tab>
  cd C:\Users\Administrator\Desktop
  d:
  echo hello | findstr hello
"#;
    print!("{text}");
}

fn history_path() -> Option<PathBuf> {
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        return Some(PathBuf::from(local).join("fish-native").join("history"));
    }
    env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".fish-native").join("history"))
}

/// Shared idle state for auto-completion: whether we are at a prompt, whether the timer
/// already fired for this idle period, and when the last user key arrived.
#[derive(Debug)]
struct AutoCompletionState {
    last_activity: Instant,
    armed: bool,
    fired: bool,
    delay: Option<Duration>,
}
type AutoShared = Arc<Mutex<AutoCompletionState>>;

fn auto_touch(auto: &AutoShared) {
    if let Ok(mut state) = auto.lock() {
        state.last_activity = Instant::now();
        state.fired = false;
    }
}

/// A tiny watcher thread wakes Rustyline with a synthetic Ctrl+Shift+F12 after the
/// configured idle delay. The key handler below turns that into a picker request.
fn spawn_idle_watcher(auto: AutoShared) {
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(25));
            let fire = match auto.lock() {
                Ok(mut state) => {
                    let Some(delay) = state.delay else {
                        return;
                    };
                    if state.armed && !state.fired && state.last_activity.elapsed() >= delay {
                        state.fired = true;
                        true
                    } else {
                        false
                    }
                }
                Err(_) => return,
            };
            if fire {
                let _ = term::inject_idle_trigger();
            }
        }
    });
}

/// Tab handler: any completion with more than one candidate is handed to our
/// interactive picker. Unique/zero-candidate completions keep rustyline's normal
/// behavior. Every key also counts as activity for the idle auto-completion timer.
#[derive(Clone)]
struct CompletionTabHandler {
    helper: ShellHelper,
    pending: Arc<Mutex<Option<completion::PickRequest>>>,
    auto: AutoShared,
}

impl ConditionalEventHandler for CompletionTabHandler {
    fn handle(
        &self,
        _evt: &Event,
        _n: RepeatCount,
        _positive: bool,
        ctx: &EventContext,
    ) -> Option<Cmd> {
        auto_touch(&self.auto);
        if let Some(request) = self.helper.pick_request(ctx.line(), ctx.pos()) {
            if let Ok(mut slot) = self.pending.lock() {
                *slot = Some(request);
                return Some(Cmd::Interrupt);
            }
        }
        None
    }
}

/// Right arrow (and Ctrl+F) accepts a fish-style autosuggestion when the cursor is
/// at the end of the line; otherwise the key keeps its normal cursor movement.
#[derive(Clone)]
struct AcceptHintHandler {
    auto: AutoShared,
}

impl ConditionalEventHandler for AcceptHintHandler {
    fn handle(
        &self,
        _evt: &Event,
        _n: RepeatCount,
        _positive: bool,
        ctx: &EventContext,
    ) -> Option<Cmd> {
        auto_touch(&self.auto);
        if ctx.has_hint() && ctx.pos() == ctx.line().len() {
            Some(Cmd::CompleteHint)
        } else {
            None
        }
    }
}

/// Wildcard binding: every key that is not one of the specific handlers above marks
/// activity and then lets Rustyline's normal keymap handle the key unchanged.
#[derive(Clone)]
struct ActivityHandler {
    auto: AutoShared,
}

impl ConditionalEventHandler for ActivityHandler {
    fn handle(
        &self,
        _evt: &Event,
        _n: RepeatCount,
        _positive: bool,
        _ctx: &EventContext,
    ) -> Option<Cmd> {
        auto_touch(&self.auto);
        None
    }
}

/// Ctrl+Shift+F12 (injected by the idle watcher): open the non-intrusive completion
/// panel for the current line and cursor without changing either.
#[derive(Clone)]
struct IdleTriggerHandler {
    helper: ShellHelper,
    pending: Arc<Mutex<Option<completion::PickRequest>>>,
    auto: AutoShared,
    history: Arc<Mutex<HashSet<String>>>,
}

impl ConditionalEventHandler for IdleTriggerHandler {
    fn handle(
        &self,
        _evt: &Event,
        _n: RepeatCount,
        _positive: bool,
        ctx: &EventContext,
    ) -> Option<Cmd> {
        let allowed = self
            .auto
            .lock()
            .map(|state| state.armed && state.fired)
            .unwrap_or(false);
        if !allowed {
            return Some(Cmd::Noop);
        }
        // A gray history suggestion, or a line recalled/exactly matching a history
        // entry, is already handled by history: do not auto-popup completion for it.
        if ctx.has_hint() {
            return Some(Cmd::Noop);
        }
        if self
            .history
            .lock()
            .map(|entries| entries.contains(ctx.line()))
            .unwrap_or(false)
        {
            return Some(Cmd::Noop);
        }
        if let Some(request) = self.helper.auto_request(ctx.line(), ctx.pos()) {
            if let Ok(mut slot) = self.pending.lock() {
                if slot.is_none() {
                    *slot = Some(request);
                    return Some(Cmd::Interrupt);
                }
            }
        }
        Some(Cmd::Noop)
    }
}

struct Options {
    commands: Vec<String>,
    script: Option<PathBuf>,
    no_color: bool,
    show_help: bool,
    show_version: bool,
}

fn parse_args() -> Result<Options, String> {
    let mut opts = Options {
        commands: Vec::new(),
        script: None,
        no_color: false,
        show_help: false,
        show_version: false,
    };
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let mut i = 0;
    let mut end_opts = false;
    while i < args.len() {
        let a = &args[i];
        if !end_opts && a == "--" {
            end_opts = true;
            i += 1;
            continue;
        }
        if !end_opts {
            match a.as_str() {
                "-c" | "--command" => {
                    i += 1;
                    if i >= args.len() {
                        return Err(format!("option {a} requires an argument"));
                    }
                    opts.commands.push(args[i].clone());
                    i += 1;
                    continue;
                }
                "-h" | "--help" => {
                    opts.show_help = true;
                    i += 1;
                    continue;
                }
                "-V" | "--version" => {
                    opts.show_version = true;
                    i += 1;
                    continue;
                }
                "--no-color" => {
                    opts.no_color = true;
                    i += 1;
                    continue;
                }
                _ => {}
            }
            if a.starts_with('-') && a.len() > 1 {
                return Err(format!("unknown option: {a}"));
            }
        }
        if opts.script.is_none() {
            opts.script = Some(PathBuf::from(a));
        } else {
            return Err(format!("unexpected extra argument: {a}"));
        }
        i += 1;
    }
    Ok(opts)
}

fn run() -> i32 {
    let vt_ok = term::init_console();
    let opts = match parse_args() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("fish-native: {e}");
            eprintln!("Try 'fish-native --help' for more information.");
            return 2;
        }
    };
    if opts.show_help {
        print_help();
        return 0;
    }
    if opts.show_version {
        println!("fish-native {VERSION}");
        return 0;
    }
    let color = !opts.no_color && term::colors_available(vt_ok);
    if !opts.commands.is_empty() {
        let mut shell = Shell::new(color);
        let mut status = 0;
        for cmd in &opts.commands {
            status = shell.execute_line(cmd);
            if let Some(code) = shell.should_exit.take() {
                return code;
            }
        }
        return status;
    }
    if let Some(script) = &opts.script {
        let mut content = match fs::read(script) {
            Ok(b) => String::from_utf8_lossy(&b).into_owned(),
            Err(e) => {
                eprintln!("fish-native: {}: {e}", pathutil::display_path(script));
                return 1;
            }
        };
        if content.starts_with('\u{feff}') {
            content = content.trim_start_matches('\u{feff}').to_owned();
        }
        let mut shell = Shell::new(color);
        let status = shell.execute_line(&content);
        return shell.should_exit.unwrap_or(status);
    }
    if !io::stdin().is_terminal() {
        // Allow piping a script on stdin: fish-native < script.fish
        let mut content = String::new();
        if let Err(e) = io::stdin().read_to_string(&mut content) {
            eprintln!("fish-native: stdin: {e}");
            return 1;
        }
        let mut shell = Shell::new(color);
        let status = shell.execute_line(&content);
        return shell.should_exit.unwrap_or(status);
    }
    run_interactive(color)
}

fn run_interactive(color: bool) -> i32 {
    let config = Config::builder()
        .max_history_size(2000)
        .and_then(|b| b.history_ignore_dups(true))
        .unwrap_or_else(|_| Config::builder())
        .history_ignore_space(true)
        .completion_type(CompletionType::List)
        .completion_show_all_if_ambiguous(true)
        .completion_prompt_limit(200)
        .auto_add_history(false)
        .color_mode(if color {
            ColorMode::Forced
        } else {
            ColorMode::Disabled
        })
        .build();
    let mut editor = match Editor::<ShellHelper, _>::with_config(config) {
        Ok(e) => e,
        Err(e) => {
            eprintln!("fish-native: could not initialize line editor: {e}");
            return 1;
        }
    };
    let helper = ShellHelper::new(color);
    editor.set_helper(Some(helper.clone()));

    // Idle auto-completion: setting.yaml local.autocomplete (seconds). Missing file or
    // value => 2s; 0 disables it.
    let settings = config::load();
    let auto_delay = if settings.autocomplete_seconds > 0.0 {
        Some(Duration::from_secs_f64(
            settings.autocomplete_seconds.min(86_400.0),
        ))
    } else {
        None
    };
    let auto_state: AutoShared = Arc::new(Mutex::new(AutoCompletionState {
        last_activity: Instant::now(),
        armed: false,
        fired: true,
        delay: auto_delay,
    }));
    if auto_delay.is_some() {
        spawn_idle_watcher(auto_state.clone());
    }

    // Tab on any completion with multiple candidates opens the non-intrusive picker.
    let pending_tab: Arc<Mutex<Option<completion::PickRequest>>> = Arc::new(Mutex::new(None));
    let history_entries: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    let tab_handler = CompletionTabHandler {
        helper: helper.clone(),
        pending: pending_tab.clone(),
        auto: auto_state.clone(),
    };
    editor.bind_sequence(
        KeyEvent(KeyCode::Tab, Modifiers::NONE),
        EventHandler::Conditional(Box::new(tab_handler.clone())),
    );
    editor.bind_sequence(
        KeyEvent(KeyCode::Char('I'), Modifiers::CTRL),
        EventHandler::Conditional(Box::new(tab_handler)),
    );

    // fish accepts an autosuggestion with the Right arrow or Ctrl+F when the cursor is at the end.
    editor.bind_sequence(
        KeyEvent(KeyCode::Right, Modifiers::NONE),
        EventHandler::Conditional(Box::new(AcceptHintHandler {
            auto: auto_state.clone(),
        })),
    );
    editor.bind_sequence(
        KeyEvent(KeyCode::Char('F'), Modifiers::CTRL),
        EventHandler::Conditional(Box::new(AcceptHintHandler {
            auto: auto_state.clone(),
        })),
    );

    // Every other key records activity for the idle timer, then falls through to the
    // normal Rustyline binding unchanged.
    editor.bind_sequence(
        Event::Any,
        EventHandler::Conditional(Box::new(ActivityHandler {
            auto: auto_state.clone(),
        })),
    );
    // The idle watcher synthesizes this obscure key to wake readline and open the
    // completion panel without changing the current line.
    editor.bind_sequence(
        KeyEvent(KeyCode::F(12), Modifiers::CTRL | Modifiers::SHIFT),
        EventHandler::Conditional(Box::new(IdleTriggerHandler {
            helper: helper.clone(),
            pending: pending_tab.clone(),
            auto: auto_state.clone(),
            history: history_entries.clone(),
        })),
    );

    let hist = history_path();
    if let Some(p) = &hist {
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = editor.load_history(p);
    }

    let mut shell = Shell::new(color);
    if color {
        println!(
            "\x1b[1;36mfish-native {VERSION}\x1b[0m  native Windows fish-style shell (no MSYS)  \x1b[2m(type 'help' for help)\x1b[0m"
        );
    } else {
        println!(
            "fish-native {VERSION}  native Windows fish-style shell (no MSYS)  (type 'help' for help)"
        );
    }

    let mut pending_initial: Option<(String, usize)> = None;
    loop {
        // Start a fresh idle period for this prompt. The first real key press (or the
        // ActivityHandler) enables the watcher; picker accept/dismiss requires a new key
        // before another auto popup can appear.
        if let Ok(mut state) = auto_state.lock() {
            state.armed = true;
            state.fired = true;
            state.last_activity = Instant::now();
        }
        // Refresh the exact history match set for idle auto-completion suppression.
        if let Ok(mut entries) = history_entries.lock() {
            *entries = editor.history().iter().cloned().collect();
        }
        let cwd = pathutil::current_dir_clean();
        let prompt = prompt::build_prompt(&cwd, shell.last_status, color);
        let read_result = if let Some((initial, pos)) = pending_initial.take() {
            let pos = if pos <= initial.len() && initial.is_char_boundary(pos) {
                pos
            } else {
                initial.len()
            };
            let (left, right) = initial.split_at(pos);
            editor.readline_with_initial(&prompt, (left, right))
        } else {
            editor.readline(&prompt)
        };
        // Never let the idle watcher inject a key while a picker is open or a child
        // command is running (it could steal that key). The next loop iteration arms it.
        if let Ok(mut state) = auto_state.lock() {
            state.armed = false;
        }
        match read_result {
            Ok(line) => {
                if line.trim().is_empty() {
                    continue;
                }
                let _ = editor.add_history_entry(line.as_str());
                if let Some(p) = &hist {
                    let _ = editor.save_history(p);
                }
                shell.execute_line(&line);
                if let Some(code) = shell.should_exit.take() {
                    if let Some(p) = &hist {
                        let _ = editor.save_history(p);
                    }
                    return code;
                }
            }
            Err(ReadlineError::Interrupted) => {
                let request = pending_tab.lock().ok().and_then(|mut slot| slot.take());
                if let Some(request) = request {
                    match picker::run(request, &prompt, color, &helper) {
                        picker::PickerOutcome::Execute(line) => {
                            if line.trim().is_empty() {
                                continue;
                            }
                            let _ = editor.add_history_entry(line.as_str());
                            if let Some(p) = &hist {
                                let _ = editor.save_history(p);
                            }
                            shell.execute_line(&line);
                            if let Some(code) = shell.should_exit.take() {
                                if let Some(p) = &hist {
                                    let _ = editor.save_history(p);
                                }
                                return code;
                            }
                        }
                        picker::PickerOutcome::Edit { line, pos } => {
                            pending_initial = Some((line, pos));
                        }
                        picker::PickerOutcome::Cancelled => {
                            shell.last_status = 130;
                        }
                    }
                } else {
                    shell.last_status = 130;
                    println!();
                }
            }
            Err(ReadlineError::Eof) => {
                println!();
                break;
            }
            Err(ReadlineError::Signal(_)) => {
                // Window resized during readline; just redraw.
                continue;
            }
            Err(err) => {
                eprintln!("fish-native: {err}");
                return 1;
            }
        }
    }

    if let Some(p) = &hist {
        let _ = editor.save_history(p);
    }
    shell.last_status
}
