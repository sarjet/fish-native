mod completion;
mod git;
mod parser;
mod pathutil;
mod prompt;
mod shell;
mod term;

use completion::ShellHelper;
use rustyline::Editor;
use rustyline::config::{ColorMode, CompletionType, Config};
use rustyline::error::ReadlineError;
use shell::Shell;
use std::env;
use std::fs;
use std::io::{self, IsTerminal, Read};
use std::path::PathBuf;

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
  Tab / Tab Tab   complete commands, paths, git subcommands and branches
  Up / Down       history
  Ctrl+C          cancel the current line / interrupt a child process
  Ctrl+D          exit an empty line
  Ctrl+L          clear screen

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
    editor.set_helper(Some(ShellHelper::new(color)));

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

    loop {
        let cwd = pathutil::current_dir_clean();
        let prompt = prompt::build_prompt(&cwd, shell.last_status, color);
        match editor.readline(&prompt) {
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
                shell.last_status = 130;
                println!();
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
