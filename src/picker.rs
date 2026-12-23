//! Interactive completion picker (white selected bar, Tab next, Shift+Tab prev).

use crate::completion::{self, PickRequest};
use crate::prompt::FishPrompt;
use crate::term::{self, PickerKey};
use rustyline::Prompt;
use std::io::{self, Write};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub enum PickerOutcome {
    /// The user pressed Enter: execute the completed line.
    Execute(String),
    /// The user pressed Esc: go back to the line editor with this line.
    Edit(String),
    /// The user pressed Ctrl+C: discard the picker and stay at the prompt.
    Cancelled,
}

/// Show a one-by-one completion menu:
/// - Tab completes the next candidate and moves the white selection there;
/// - Shift+Tab goes back to the previous candidate;
/// - Enter accepts the current completed line and executes it;
/// - Esc closes the menu and restores the original input.
pub fn run(request: PickRequest, prompt: &FishPrompt, color: bool) -> PickerOutcome {
    if request.candidates.is_empty() {
        return PickerOutcome::Edit(request.line);
    }
    let mut input = match term::PickerConsole::new() {
        Some(input) => input,
        None => return PickerOutcome::Edit(request.line),
    };
    let n = request.candidates.len();
    let mut selected = 0usize;
    let mut current = candidate_line(&request, selected);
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
                selected = (selected + 1) % n;
                current = candidate_line(&request, selected);
            }
            PickerKey::BackTab => {
                selected = (selected + n - 1) % n;
                current = candidate_line(&request, selected);
            }
            PickerKey::Enter => {
                clear(&mut drawn_rows);
                let mut out = String::new();
                out.push_str(prompt.styled());
                out.push_str(&completion::highlight_line(&current, color));
                out.push('\n');
                write_out(&out);
                return PickerOutcome::Execute(current);
            }
            PickerKey::Escape => {
                clear(&mut drawn_rows);
                return PickerOutcome::Edit(request.line.clone());
            }
            PickerKey::Interrupt => {
                clear(&mut drawn_rows);
                return PickerOutcome::Cancelled;
            }
            PickerKey::Resize => {
                clear(&mut drawn_rows);
            }
            _ => {}
        }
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
            // Black text on a white background for the selected directory.
            out.push_str("\x1b[30;47m");
            out.push_str(&cell);
            out.push_str("\x1b[0m");
        } else {
            out.push_str(&cell);
        }
        out.push('\n');
    }

    let shown_range = if total > visible {
        format!("{}-{} of {}", start + 1, end, total)
    } else {
        format!("{}/{}", selected + 1, total)
    };
    let footer =
        format!("  候选 {shown_range}   Tab 下一个   Shift+Tab 上一个   Enter 确认   Esc 取消");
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
