//! Interactive completion picker: white selected bar, Tab next/Shift+Tab prev,
//! and incremental filtering while the user keeps typing.

use crate::completion::{self, PickRequest, ShellHelper};
use crate::prompt::{FishPrompt, HINT_STYLE, RESET};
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

#[derive(Clone, Copy, Default)]
struct Grid {
    ncols: usize,
    per_page: usize,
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
        let grid = draw(
            &mut drawn_rows,
            prompt,
            &request,
            &current,
            selected,
            rows,
            cols,
            color,
        );
        let count = request.candidates.len();
        match input.read_key() {
            PickerKey::Tab => {
                // Tab accepts the candidate chosen with the arrow keys: it fills the
                // line for normal editing and closes the pager (it no longer moves
                // to the next candidate).
                clear(&mut drawn_rows);
                if count > 0 {
                    let line = current.clone();
                    let pos = request.start + request.candidates[selected].replacement.len();
                    return PickerOutcome::Edit { line, pos };
                }
                return PickerOutcome::Edit {
                    line: request.line.clone(),
                    pos: request.pos,
                };
            }
            PickerKey::BackTab => {
                if !request.candidates.is_empty() {
                    selected = (selected + request.candidates.len() - 1) % request.candidates.len();
                    current = candidate_line(&request, selected);
                }
            }
            PickerKey::Right => {
                if selected + 1 < count {
                    selected += 1;
                    current = candidate_line(&request, selected);
                }
            }
            PickerKey::Left => {
                if selected > 0 && count > 0 {
                    selected -= 1;
                    current = candidate_line(&request, selected);
                }
            }
            PickerKey::Down => {
                if count > 0 {
                    let step = grid.ncols.max(1);
                    let target = (selected + step).min(count - 1);
                    if target != selected {
                        selected = target;
                        current = candidate_line(&request, selected);
                    }
                }
            }
            PickerKey::Up => {
                if count > 0 {
                    let step = grid.ncols.max(1);
                    let target = selected.saturating_sub(step);
                    if target != selected {
                        selected = target;
                        current = candidate_line(&request, selected);
                    }
                }
            }
            PickerKey::PageDown => {
                if count > 0 {
                    let target = (selected + grid.per_page.max(1)).min(count - 1);
                    if target != selected {
                        selected = target;
                        current = candidate_line(&request, selected);
                    }
                }
            }
            PickerKey::PageUp => {
                if count > 0 {
                    let target = selected.saturating_sub(grid.per_page.max(1));
                    if target != selected {
                        selected = target;
                        current = candidate_line(&request, selected);
                    }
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

/// The command line as shown while the pager is open. The typed part keeps the normal
/// syntax highlight, while the newly completed part of the selected candidate is muted gray:
/// it is only a preview until Tab accepts it. (Without color it is plain text, as usual.)
fn preview_line(request: &PickRequest, current: &str, selected: usize, color: bool) -> String {
    if !color || request.candidates.is_empty() {
        return completion::highlight_line(current, color);
    }
    let replacement = &request.candidates[selected].replacement;
    let typed_token = &request.line[request.start..request.pos];
    let common = common_prefix_len(typed_token, replacement);
    let (typed_part, hint_part) = replacement.split_at(common);
    let mut out = String::new();
    if common > 0 {
        let typed_line = format!("{}{}", &request.line[..request.start], typed_part);
        out.push_str(&completion::highlight_line(&typed_line, color));
    } else {
        out.push_str(&completion::highlight_line(
            &request.line[..request.start],
            color,
        ));
    }
    if !hint_part.is_empty() {
        out.push_str(HINT_STYLE);
        out.push_str(hint_part);
        out.push_str(RESET);
    }
    let suffix = &request.line[request.pos..];
    if !suffix.is_empty() {
        out.push_str(&completion::highlight_line(suffix, color));
    }
    out
}

fn common_prefix_len(a: &str, b: &str) -> usize {
    let mut bytes = 0usize;
    for (x, y) in a.chars().zip(b.chars()) {
        if x != y {
            break;
        }
        bytes += x.len_utf8();
    }
    bytes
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

/// How many candidate columns fit: each one is the widest display plus a two-space gap.
fn grid_columns(request: &PickRequest, cols: usize) -> (usize, usize) {
    let cap = cols.saturating_sub(4).max(8);
    let max_item_width = request
        .candidates
        .iter()
        .map(|c| UnicodeWidthStr::width(truncate_to_width(&c.display, cap).as_str()))
        .max()
        .unwrap_or(1)
        .max(1);
    let width_per_col = max_item_width + 2;
    let usable = cols.saturating_sub(1).max(1);
    let ncols = (usable / width_per_col).max(1);
    (ncols, max_item_width)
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
) -> Grid {
    clear(drawn_rows);
    let prompt_raw = prompt.raw();
    let line_highlight = preview_line(request, current, selected, color);
    let total_width = UnicodeWidthStr::width(prompt_raw) + UnicodeWidthStr::width(current);
    let prompt_rows = total_width.div_ceil(cols.max(1)).max(1);

    let total = request.candidates.len();
    let (ncols, max_item_width) = grid_columns(request, cols);
    let available_rows = rows.saturating_sub(prompt_rows + 2).max(1);
    let per_page = (ncols * available_rows).max(1);
    let page_start = if total == 0 {
        0
    } else {
        (selected / per_page) * per_page
    };
    let page_end = (page_start + per_page).min(total);
    let page_rows = if total == 0 {
        0
    } else {
        (page_end - page_start).div_ceil(ncols)
    };
    let cap = cols.saturating_sub(4).max(8);

    let mut out = String::new();
    out.push_str(prompt.styled());
    out.push_str(&line_highlight);
    out.push('\n');

    // The pager is a row-major grid, several candidates per line, like fish's pager.
    for row in 0..page_rows {
        for col in 0..ncols {
            let idx = page_start + row * ncols + col;
            if idx >= page_end {
                break;
            }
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
                out.push_str(HINT_STYLE);
                out.push_str(&cell);
                out.push_str(RESET);
            }
        }
        out.push('\n');
    }

    let footer = if total == 0 {
        "  无匹配   输入字母筛选 / Backspace 删除   Esc 返回编辑".to_owned()
    } else {
        format!(
            "  候选 {}/{}   ←→↑↓:选择  Tab:完成  Shift+Tab:上个  字母:筛选  Enter:确认  Esc:取消",
            selected + 1,
            total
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
    *drawn_rows = prompt_rows + page_rows + 1;
    Grid { ncols, per_page }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::completion::PickCandidate;

    fn request(displays: &[&str]) -> PickRequest {
        PickRequest {
            line: String::new(),
            start: 0,
            pos: 0,
            candidates: displays
                .iter()
                .map(|d| PickCandidate {
                    replacement: (*d).to_owned(),
                    display: (*d).to_owned(),
                })
                .collect(),
        }
    }

    #[test]
    fn pager_shows_several_candidates_per_row() {
        let displays: Vec<String> = (0..20).map(|i| format!("zgeo{i:02}")).collect();
        let refs: Vec<&str> = displays.iter().map(String::as_str).collect();
        let (ncols, max_width) = grid_columns(&request(&refs), 120);
        assert_eq!(max_width, 6);
        assert_eq!(
            ncols, 14,
            "120 columns fit fourteen 6-wide candidates with a two-space gap"
        );
        assert!(ncols * (max_width + 2) <= 119);
        assert!(ncols > 1, "the pager must put several candidates on a row");
    }

    #[test]
    fn pager_falls_back_to_one_column_for_very_long_candidates() {
        let big = "x".repeat(120);
        let (ncols, max_width) = grid_columns(&request(&[big.as_str(), "short"]), 80);
        assert_eq!(ncols, 1);
        assert_eq!(
            max_width, 76,
            "long candidates are truncated to the terminal width"
        );
    }

    #[test]
    fn preview_grays_only_the_completed_part_and_keeps_typed_text_highlighted() {
        let req = PickRequest {
            line: "git c".to_string(),
            start: 4,
            pos: 5,
            candidates: vec![PickCandidate {
                replacement: "checkout ".to_string(),
                display: "checkout".to_string(),
            }],
        };
        let shown = preview_line(&req, "git checkout ", 0, true);
        assert!(
            shown.contains("\x1b[90mheckout \x1b[0m"),
            "the newly completed part is gray: {shown:?}"
        );
        assert!(
            shown.contains("c") && shown.contains("\x1b[1;36mgit\x1b[0m"),
            "the typed part keeps syntax color: {shown:?}"
        );
        assert_eq!(
            preview_line(&req, "git checkout ", 0, false),
            "git checkout ",
            "no color mode stays plain"
        );
        assert_eq!(common_prefix_len("fea", "feature/alpha "), 3);
        assert_eq!(common_prefix_len("", "checkout "), 0);
    }

    #[test]
    fn pager_narrow_terminal_still_uses_one_column() {
        let (ncols, _) = grid_columns(&request(&["alpha", "beta", "gamma"]), 12);
        assert_eq!(ncols, 1);
    }
}
