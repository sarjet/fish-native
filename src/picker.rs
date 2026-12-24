//! Interactive completion picker: white selected bar, Tab next/Shift+Tab prev,
//! and incremental filtering while the user keeps typing.

use crate::completion::{self, PickRequest, ShellHelper};
use crate::prompt::FishPrompt;
use crate::term::{self, PickerKey};
use rustyline::Prompt;
use std::io::{self, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub enum PickerOutcome {
    /// The user pressed Enter: execute the completed line.
    Execute(String),
    /// The user pressed Esc or space: go back to the line editor with this line
    /// and put the cursor at pos (the remembered Tab position plus typed text).
    Edit { line: String, pos: usize },
    /// The user pressed Ctrl+C: discard the picker and stay at the prompt.
    Cancelled,
}

/// Show an incremental completion menu:
/// - Tab completes the next candidate and moves the white selection there;
/// - Shift+Tab goes back to the previous candidate;
/// - Typing letters edits the remembered part of the line and refreshes the
///   candidate list (it does not append to the completed candidate);
/// - Backspace removes the last typed filter character;
/// - Space accepts the current candidate and returns to normal editing;
/// - Enter accepts the current completed line and executes it;
/// - Esc returns to normal editing, keeping typed letters and the cursor
///   position remembered from before Tab.
pub fn run(
    mut request: PickRequest,
    prompt: &FishPrompt,
    color: bool,
    helper: &ShellHelper,
) -> PickerOutcome {
    if request.candidates.is_empty() {
        return PickerOutcome::Edit {
            line: request.line,
            pos: request.pos,
        };
    }
    let mut input = match term::PickerConsole::new() {
        Some(input) => input,
        None => {
            return PickerOutcome::Edit {
                line: request.line,
                pos: request.pos,
            };
        }
    };
    // Position where the original completion started (before Tab). Typed
    // filter letters are inserted at request.pos, which starts here; Backspace
    // may only remove those newly typed characters.
    let typed_floor = request.pos;
    let mut selected = 0usize;
    let mut current = display_line(&request, selected);
    let mut drawn_rows = 0usize;

    // rustyline prints a newline before returning Interrupted; remove the
    // original prompt line it left behind so the picker is not duplicated.
    let (_, cols) = term::console_size();
    let old_width =
        UnicodeWidthStr::width(prompt.raw()) + UnicodeWidthStr::width(request.line.as_str());
    let old_rows = old_width.div_ceil(cols.max(1)).max(1);
    let mut cleanup = String::from("\x1b[1G");
    cleanup.push_str(&format!("\x1b[{old_rows}A\x1b[J"));
    write_out(&cleanup);

    loop {
        let (rows, cols) = term::console_size();
        draw(
            &mut drawn_rows,
            prompt,
            &request,
            &current,
            selected,
            rows,
            cols,
            color,
        );
        match input.read_key() {
            PickerKey::Tab => {
                if !request.candidates.is_empty() {
                    selected = (selected + 1) % request.candidates.len();
                    current = candidate_line(&request, selected);
                }
            }
            PickerKey::BackTab => {
                if !request.candidates.is_empty() {
                    selected = (selected + request.candidates.len() - 1) % request.candidates.len();
                    current = candidate_line(&request, selected);
                }
            }
            PickerKey::Enter => {
                let line = current.clone();
                clear(&mut drawn_rows);
                let mut out = String::new();
                out.push_str(prompt.styled());
                out.push_str(&completion::highlight_line(&line, color));
                out.push('\n');
                write_out(&out);
                return PickerOutcome::Execute(line);
            }
            PickerKey::Escape => {
                clear(&mut drawn_rows);
                // Keep the query line, including letters typed since Tab, and
                // the cursor position remembered from the start of completion.
                return PickerOutcome::Edit {
                    line: request.line.clone(),
                    pos: request.pos,
                };
            }
            PickerKey::Interrupt => {
                clear(&mut drawn_rows);
                return PickerOutcome::Cancelled;
            }
            PickerKey::Resize => {
                clear(&mut drawn_rows);
            }
            PickerKey::Char(' ') => {
                // Accepting with space leaves the menu for normal editing so
                // the user can keep typing arguments after the completion.
                let mut line = current.clone();
                let mut pos;
                if request.candidates.is_empty() {
                    line.insert(request.pos, ' ');
                    pos = request.pos + 1;
                } else {
                    pos = request.start + request.candidates[selected].replacement.len();
                    if request.pos == request.line.len() && !line.ends_with(' ') {
                        line.push(' ');
                        pos = line.len();
                    }
                }
                clear(&mut drawn_rows);
                return PickerOutcome::Edit { line, pos };
            }
            PickerKey::Char('\x08') => {
                if request.pos > typed_floor {
                    if let Some(ch) = request.line[..request.pos].chars().next_back() {
                        let idx = request.pos - ch.len_utf8();
                        request.line.remove(idx);
                        request.pos = idx;
                        current = refilter(helper, &mut request, &mut selected);
                    }
                }
            }
            PickerKey::Char(c) if !c.is_control() => {
                request.line.insert(request.pos, c);
                request.pos += c.len_utf8();
                current = refilter(helper, &mut request, &mut selected);
            }
            _ => {}
        }
    }
}

/// Recompute candidates for request.line[..request.pos] and reset the
/// selection to the first (or no) match. The cursor position remembered in
/// request.pos is untouched.
fn refilter(helper: &ShellHelper, request: &mut PickRequest, selected: &mut usize) -> String {
    let (start, candidates) = helper.pick_candidates(&request.line, request.pos);
    request.start = start;
    request.candidates = candidates;
    *selected = 0;
    display_line(request, 0)
}

fn display_line(request: &PickRequest, index: usize) -> String {
    if request.candidates.is_empty() {
        request.line.clone()
    } else {
        candidate_line(request, index)
    }
}

fn candidate_line(request: &PickRequest, index: usize) -> String {
    let mut line = String::new();
    line.push_str(&request.line[..request.start]);
    line.push_str(&request.candidates[index].replacement);
    line.push_str(&request.line[request.pos..]);
    line
}

fn write_out(s: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

/// Move back to the first row of our picker drawing and clear it.
fn clear(drawn_rows: &mut usize) {
    if *drawn_rows == 0 {
        return;
    }
    let mut out = String::from("\r");
    if *drawn_rows > 1 {
        out.push_str(&format!("\x1b[{}A", *drawn_rows - 1));
    }
    out.push_str("\x1b[J");
    write_out(&out);
    *drawn_rows = 0;
}

#[allow(clippy::too_many_arguments)]
fn draw(
    drawn_rows: &mut usize,
    prompt: &FishPrompt,
    request: &PickRequest,
    current: &str,
    selected: usize,
    rows: usize,
    cols: usize,
    color: bool,
) {
    clear(drawn_rows);
    let prompt_raw = prompt.raw();
    let line_highlight = completion::highlight_line(current, color);
    let total_width = UnicodeWidthStr::width(prompt_raw) + UnicodeWidthStr::width(current);
    let prompt_rows = total_width.div_ceil(cols.max(1)).max(1);

    let total = request.candidates.len();
    let available = rows.saturating_sub(prompt_rows + 2).max(1);
    let visible = total.min(available);
    let start = if total <= visible {
        0
    } else {
        (selected.saturating_sub(visible / 2)).min(total - visible)
    };
    let end = start + visible;
    let cap = cols.saturating_sub(4).max(8);
    let max_item_width = request
        .candidates
        .iter()
        .map(|c| UnicodeWidthStr::width(truncate_to_width(&c.display, cap).as_str()))
        .max()
        .unwrap_or(1)
        .max(1);

    let mut out = String::new();
    out.push_str(prompt.styled());
    out.push_str(&line_highlight);
    out.push('\n');

    for idx in start..end {
        let shown = truncate_to_width(&request.candidates[idx].display, cap);
        let width = UnicodeWidthStr::width(shown.as_str());
        let pad = " ".repeat(max_item_width.saturating_sub(width));
        let cell = format!(" {shown}{pad} ");
        if idx == selected {
            // Black text on a white background for the selected candidate.
            out.push_str("\x1b[30;47m");
            out.push_str(&cell);
            out.push_str("\x1b[0m");
        } else {
            out.push_str(&cell);
        }
        out.push('\n');
    }

    let footer = if total == 0 {
        "  无匹配   输入字母筛选 / Backspace 删除   Esc 返回编辑".to_owned()
    } else {
        let shown_range = if total > visible {
            format!("{}-{} of {}", start + 1, end, total)
        } else {
            format!("{}/{}", selected + 1, total)
        };
        format!(
            "  候选 {shown_range}   Tab 下一个   Shift+Tab 上一个   字母筛选   Enter 确认   Esc 取消"
        )
    };
    let footer = truncate_to_width(&footer, cols.saturating_sub(1).max(8));
    if color {
        out.push_str("\x1b[2m");
        out.push_str(&footer);
        out.push_str("\x1b[0m");
    } else {
        out.push_str(&footer);
    }
    write_out(&out);
    *drawn_rows = prompt_rows + (end - start) + 1;
}

fn truncate_to_width(text: &str, max_width: usize) -> String {
    if UnicodeWidthStr::width(text) <= max_width {
        return text.to_owned();
    }
    if max_width <= 1 {
        return "\u{2026}".to_owned();
    }
    let mut out = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + w > max_width - 1 {
            break;
        }
        out.push(ch);
        width += w;
    }
    out.push('\u{2026}');
    out
}
