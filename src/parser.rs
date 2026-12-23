//! Command line lexer/parser for fish-native.
//! Backslashes are ordinary literal characters (Windows paths); whitespace
//! separates arguments and single/double quotes group text.

use crate::pathutil::expand_tilde;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connector {
    Always,
    And,
    Or,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Redirect {
    pub path: String,
    pub append: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SimpleCommand {
    pub args: Vec<String>,
    pub stdin: Option<String>,
    pub stdout: Option<Redirect>,
    pub stderr: Option<Redirect>,
    pub stderr_to_stdout: bool,
    pub stdout_to_stderr: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pipeline {
    pub commands: Vec<SimpleCommand>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub connector: Connector,
    pub pipeline: Pipeline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Tok {
    Word(String),
    Pipe,
    And,
    Or,
    Semi,
    In,
    Out,
    Append,
    ErrOut,
    ErrAppend,
    ErrToOut,
    OutToErr,
}

fn op_at(chars: &[char], i: usize) -> Option<(Tok, usize)> {
    let rest = &chars[i..];
    let starts = |p: &str| -> bool {
        let pc: Vec<char> = p.chars().collect();
        rest.len() >= pc.len() && rest[..pc.len()] == pc[..]
    };
    if starts("2>&1") {
        return Some((Tok::ErrToOut, 4));
    }
    if starts("1>&2") {
        return Some((Tok::OutToErr, 4));
    }
    if starts("2>>") {
        return Some((Tok::ErrAppend, 3));
    }
    if starts("2>") {
        return Some((Tok::ErrOut, 2));
    }
    if starts("1>>") {
        return Some((Tok::Append, 3));
    }
    if starts("1>") {
        return Some((Tok::Out, 2));
    }
    if starts("&&") {
        return Some((Tok::And, 2));
    }
    if starts("||") {
        return Some((Tok::Or, 2));
    }
    if starts(">>") {
        return Some((Tok::Append, 2));
    }
    if starts(">") {
        return Some((Tok::Out, 1));
    }
    if starts("<") {
        return Some((Tok::In, 1));
    }
    if starts("|") {
        return Some((Tok::Pipe, 1));
    }
    if starts(";") {
        return Some((Tok::Semi, 1));
    }
    if starts("&") {
        // Background is not implemented; a single & acts as a command separator.
        return Some((Tok::Semi, 1));
    }
    None
}

fn name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Expand dollar variables (plain, braced, and $env:NAME).
fn make_marker(kind: char, name: &str) -> String {
    format!("\x01{kind}:{name}\x02")
}

/// Turn a variable reference into a deferred marker so expansion happens when
/// the command actually runs (after preceding set/cd commands took effect).
fn dollar_at(chars: &[char], i: usize) -> Option<(String, usize)> {
    if i >= chars.len() {
        return None;
    }
    if chars[i] == '{' {
        if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '}') {
            let end = i + 1 + rel;
            let raw: String = chars[i + 1..end].iter().collect();
            let name = raw.strip_prefix("env:").unwrap_or(&raw);
            if !name.is_empty() {
                return Some((make_marker('D', name), end + 1));
            }
        }
        return None;
    }
    if chars[i] == '?' {
        return Some((make_marker('D', "?"), i + 1));
    }
    let mut j = i;
    if chars.len() >= j + 4 {
        let prefix: String = chars[j..j + 4].iter().collect();
        if prefix.eq_ignore_ascii_case("env:") {
            j += 4;
        }
    }
    let start = j;
    if j < chars.len() && (chars[j].is_ascii_alphabetic() || chars[j] == '_') {
        j += 1;
        while j < chars.len() && name_char(chars[j]) {
            j += 1;
        }
        let name: String = chars[start..j].iter().collect();
        return Some((make_marker('D', &name), j));
    }
    None
}

fn percent_at(chars: &[char], i: usize) -> Option<(String, usize)> {
    let mut j = i + 1;
    if j >= chars.len() {
        return None;
    }
    if !(chars[j].is_ascii_alphabetic() || chars[j] == '_') {
        return None;
    }
    j += 1;
    while j < chars.len() && name_char(chars[j]) {
        j += 1;
    }
    if j < chars.len() && chars[j] == '%' {
        let name: String = chars[i + 1..j].iter().collect();
        return Some((make_marker('P', &name), j + 1));
    }
    None
}

fn lex(line: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = line.chars().collect();
    let len = chars.len();
    let mut toks = Vec::new();
    let mut i = 0;
    while i < len {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '\n' {
            toks.push(Tok::Semi);
            i += 1;
            continue;
        }
        if c == '#' {
            // A comment starts at the beginning of a word and runs to end of line.
            while i < len && chars[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if let Some((tok, n)) = op_at(&chars, i) {
            toks.push(tok);
            i += n;
            continue;
        }
        let mut buf = String::new();
        let mut in_token = false;
        while i < len {
            let c = chars[i];
            if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
                break;
            }
            if c == '|' || c == '&' || c == ';' || c == '>' || c == '<' {
                break;
            }
            if c == '\'' {
                in_token = true;
                i += 1;
                let mut closed = false;
                while i < len {
                    if chars[i] == '\'' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    buf.push(chars[i]);
                    i += 1;
                }
                if !closed {
                    return Err("unclosed single quote".to_owned());
                }
                continue;
            }
            if c == '"' {
                in_token = true;
                i += 1;
                let mut closed = false;
                while i < len {
                    let d = chars[i];
                    if d == '"' {
                        i += 1;
                        closed = true;
                        break;
                    }
                    if d == '$' {
                        if let Some((val, next)) = dollar_at(&chars, i + 1) {
                            buf.push_str(&val);
                            i = next;
                            continue;
                        }
                        buf.push('$');
                        i += 1;
                        continue;
                    }
                    if d == '%' {
                        if let Some((val, next)) = percent_at(&chars, i) {
                            buf.push_str(&val);
                            i = next;
                            continue;
                        }
                        buf.push('%');
                        i += 1;
                        continue;
                    }
                    buf.push(d);
                    i += 1;
                }
                if !closed {
                    return Err("unclosed double quote".to_owned());
                }
                continue;
            }
            if c == '$' {
                in_token = true;
                if let Some((val, next)) = dollar_at(&chars, i + 1) {
                    buf.push_str(&val);
                    i = next;
                    continue;
                }
                buf.push('$');
                i += 1;
                continue;
            }
            if c == '%' {
                in_token = true;
                if let Some((val, next)) = percent_at(&chars, i) {
                    buf.push_str(&val);
                    i = next;
                    continue;
                }
                buf.push('%');
                i += 1;
                continue;
            }
            if c == '~' && !in_token {
                let next = chars.get(i + 1).copied();
                if next.is_none()
                    || next.is_some_and(|x| {
                        x == '\\' || x == '/' || x == ' ' || x == '\t' || x == '\n' || x == '\r'
                    })
                {
                    buf.push_str(&expand_tilde("~"));
                    in_token = true;
                    i += 1;
                    continue;
                }
            }
            buf.push(c);
            in_token = true;
            i += 1;
        }
        if in_token {
            toks.push(Tok::Word(buf));
        }
    }
    Ok(toks)
}

fn take_redirect_target(toks: &[Tok], i: &mut usize, op: &str) -> Result<String, String> {
    match toks.get(*i) {
        Some(Tok::Word(w)) => {
            let w = w.clone();
            *i += 1;
            Ok(w)
        }
        _ => Err(format!(
            "expected file name after redirection operator {op}"
        )),
    }
}

pub fn parse(line: &str) -> Result<Vec<Item>, String> {
    let toks = lex(line)?;
    let mut i = 0;
    let mut items: Vec<Item> = Vec::new();
    let mut connector = Connector::Always;
    let len = toks.len();
    while i < len {
        // Skip extra separators (blank commands between ; or newlines).
        while i < len && matches!(toks[i], Tok::Semi) {
            i += 1;
        }
        if i >= len {
            break;
        }
        let mut commands: Vec<SimpleCommand> = Vec::new();
        loop {
            let mut cmd = SimpleCommand::default();
            while i < len {
                match &toks[i] {
                    Tok::Word(w) => {
                        cmd.args.push(w.clone());
                        i += 1;
                    }
                    Tok::In => {
                        i += 1;
                        let target = take_redirect_target(&toks, &mut i, "<")?;
                        cmd.stdin = Some(target);
                    }
                    Tok::Out => {
                        i += 1;
                        let target = take_redirect_target(&toks, &mut i, ">")?;
                        cmd.stdout = Some(Redirect {
                            path: target,
                            append: false,
                        });
                    }
                    Tok::Append => {
                        i += 1;
                        let target = take_redirect_target(&toks, &mut i, ">>")?;
                        cmd.stdout = Some(Redirect {
                            path: target,
                            append: true,
                        });
                    }
                    Tok::ErrOut => {
                        i += 1;
                        let target = take_redirect_target(&toks, &mut i, "2>")?;
                        cmd.stderr = Some(Redirect {
                            path: target,
                            append: false,
                        });
                    }
                    Tok::ErrAppend => {
                        i += 1;
                        let target = take_redirect_target(&toks, &mut i, "2>>")?;
                        cmd.stderr = Some(Redirect {
                            path: target,
                            append: true,
                        });
                    }
                    Tok::ErrToOut => {
                        cmd.stderr_to_stdout = true;
                        i += 1;
                    }
                    Tok::OutToErr => {
                        cmd.stdout_to_stderr = true;
                        i += 1;
                    }
                    Tok::Pipe | Tok::And | Tok::Or | Tok::Semi => break,
                }
            }
            if cmd.args.is_empty() {
                if commands.is_empty() && i >= len {
                    break;
                }
                return Err("expected command".to_owned());
            }
            commands.push(cmd);
            if i < len && matches!(toks[i], Tok::Pipe) {
                i += 1;
                if i >= len {
                    return Err("expected command after |".to_owned());
                }
                continue;
            }
            break;
        }
        if !commands.is_empty() {
            items.push(Item {
                connector,
                pipeline: Pipeline { commands },
            });
        }
        if i >= len {
            break;
        }
        match toks[i] {
            Tok::And => {
                connector = Connector::And;
                i += 1;
            }
            Tok::Or => {
                connector = Connector::Or;
                i += 1;
            }
            Tok::Semi => {
                connector = Connector::Always;
                i += 1;
            }
            _ => return Err("unexpected operator".to_owned()),
        }
        if i >= len && connector != Connector::Always {
            return Err("expected command after logical operator".to_owned());
        }
    }
    Ok(items)
}

/// Expand deferred variable markers in a token, using the current environment.
pub fn expand_token(text: &str, lookup: &dyn Fn(&str) -> Option<String>) -> String {
    if !text.contains('\x01') {
        return text.to_owned();
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '\x01' {
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == '\x02') {
                let end = i + 1 + rel;
                let body: String = chars[i + 1..end].iter().collect();
                if let Some((kind, name)) = body.split_once(':') {
                    let value = lookup(name);
                    match kind {
                        "D" => {
                            if let Some(v) = value {
                                out.push_str(&v);
                            }
                        }
                        "P" => match value {
                            Some(v) => out.push_str(&v),
                            None => {
                                out.push('%');
                                out.push_str(name);
                                out.push('%');
                            }
                        },
                        _ => {}
                    }
                    i = end + 1;
                    continue;
                }
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(name: &str) -> Option<String> {
        match name {
            "NAME" => Some("world".into()),
            "EMPTY" => Some(String::new()),
            "OTHER" => Some("ok".into()),
            _ => None,
        }
    }

    #[test]
    fn quoted_and_backslashes() {
        let items = parse(r#"echo hello "C:\Program Files\Git" 'a b' C:\temp\x"#).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0].pipeline.commands[0].args,
            vec![
                "echo",
                "hello",
                r"C:\Program Files\Git",
                "a b",
                r"C:\temp\x"
            ]
        );
    }

    #[test]
    fn git_commit_message() {
        let items = parse(r#"git commit -m "fix: handle C:\a b" --author "A B <a@b.c>""#).unwrap();
        assert_eq!(
            items[0].pipeline.commands[0].args,
            vec![
                "git",
                "commit",
                "-m",
                r"fix: handle C:\a b",
                "--author",
                "A B <a@b.c>"
            ]
        );
    }

    #[test]
    fn connectors_and_pipeline() {
        let items = parse("git status && echo ok || echo fail; echo done").unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0].connector, Connector::Always);
        assert_eq!(items[1].connector, Connector::And);
        assert_eq!(items[2].connector, Connector::Or);
        assert_eq!(items[3].connector, Connector::Always);
        let items = parse("git log --oneline | findstr foo").unwrap();
        assert_eq!(items[0].pipeline.commands.len(), 2);
        assert_eq!(items[0].pipeline.commands[1].args, vec!["findstr", "foo"]);
    }

    #[test]
    fn redirections() {
        let items = parse("echo hi > out.txt 2>&1 < in.txt").unwrap();
        let c = &items[0].pipeline.commands[0];
        assert_eq!(c.stdout.as_ref().unwrap().path, "out.txt");
        assert!(c.stderr_to_stdout);
        assert_eq!(c.stdin.as_deref(), Some("in.txt"));
        let items = parse("echo hi >>out.txt 2>err.txt").unwrap();
        let c = &items[0].pipeline.commands[0];
        assert!(c.stdout.as_ref().unwrap().append);
        assert_eq!(c.stderr.as_ref().unwrap().path, "err.txt");
    }

    #[test]
    fn expansion() {
        let items = parse(r#"echo $NAME %OTHER% "$NAME" '$NAME' %MISSING% $EMPTY"#).unwrap();
        let lookup = |name: &str| vars(name);
        let args: Vec<String> = items[0].pipeline.commands[0]
            .args
            .iter()
            .map(|a| expand_token(a, &lookup))
            .collect();
        assert_eq!(
            args,
            vec!["echo", "world", "ok", "world", "$NAME", "%MISSING%", ""]
        );
    }

    #[test]
    fn trailing_semicolon_and_errors() {
        assert!(parse("echo hi;").is_ok());
        assert!(parse("echo hi &&").is_err());
        assert!(parse("echo \"unclosed").is_err());
        assert!(parse("echo hi >").is_err());
    }

    #[test]
    fn newline_command_separator() {
        let items = parse("echo a\necho b\n").unwrap();
        assert_eq!(items.len(), 2);
    }
}
