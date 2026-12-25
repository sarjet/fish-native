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

/// Show the non-intrusive completion panel.
///
/// The typed line and cursor are not changed when the panel opens or while the arrow
/// keys move the highlight: only Tab accepts the selected candidate. Printable text,
/// Backspace and Delete edit the actual line at its cursor and refresh the candidates.
/// Enter runs the line as typed; Esc closes the panel and hands the unchanged line
/// back to the normal editor. Space is an ordinary character here.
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
    let mut selected = 0usize;
    let mut drawn_rows = 0usize;
    let mut cursor_up = 0usize;

    // Rustyline prints a newline before returning Interrupted; remove the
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
            &mut cursor_up,
            prompt,
            &request,
            selected,
            rows,
            cols,
            color,
        );
        let count = request.candidates.len();
        match input.read_key() {
            PickerKey::Tab => {
                // Tab accepts the highlighted candidate: fill the line for normal
                // editing and close the panel. The line was untouched before this.
                clear(&mut drawn_rows, &mut cursor_up);
                if count > 0 {
                    let line = candidate_line(&request, selected);
                    let pos = request.start + request.candidates[selected].replacement.len();
                    return PickerOutcome::Edit { line, pos };
                }
                return PickerOutcome::Edit {
                    line: request.line,
                    pos: request.pos,
                };
            }
            PickerKey::BackTab => {
                if count > 0 {
                    selected = (selected + count - 1) % count;
                }
            }
            PickerKey::Right => {
                if selected + 1 < count {
                    selected += 1;
                }
            }
            PickerKey::Left => {
                if selected > 0 {
                    selected -= 1;
                }
            }
            PickerKey::Down => {
                if count > 0 {
                    selected = (selected + grid.ncols.max(1)).min(count - 1);
                }
            }
            PickerKey::Up => {
                if count > 0 {
                    selected = selected.saturating_sub(grid.ncols.max(1));
                }
            }
            PickerKey::PageDown => {
                if count > 0 {
                    selected = (selected + grid.per_page.max(1)).min(count - 1);
                }
            }
            PickerKey::PageUp => {
                if count > 0 {
                    selected = selected.saturating_sub(grid.per_page.max(1));
                }
            }
            PickerKey::Enter => {
                // Enter runs exactly what was typed; only Tab replaces the line.
                let line = request.line.clone();
                clear(&mut drawn_rows, &mut cursor_up);
                let mut out = String::new();
                out.push_str(prompt.styled());
                out.push_str(&completion::highlight_line(&line, color));
                out.push('\n');
                write_out(&out);
                return PickerOutcome::Execute(line);
            }
            PickerKey::Escape => {
                clear(&mut drawn_rows, &mut cursor_up);
                return PickerOutcome::Edit {
                    line: request.line,
                    pos: request.pos,
                };
            }
            PickerKey::Interrupt => {
                clear(&mut drawn_rows, &mut cursor_up);
                return PickerOutcome::Cancelled;
            }
            PickerKey::Resize => {
                clear(&mut drawn_rows, &mut cursor_up);
            }
            PickerKey::Delete => {
                if delete_at_cursor(&mut request.line, &mut request.pos) {
                    if !refresh(helper, &mut request, &mut selected) {
                        clear(&mut drawn_rows, &mut cursor_up);
                        return PickerOutcome::Edit {
                            line: request.line,
                            pos: request.pos,
                        };
                    }
                }
            }
            PickerKey::Char('\x08') => {
                if delete_before_cursor(&mut request.line, &mut request.pos) {
                    if !refresh(helper, &mut request, &mut selected) {
                        clear(&mut drawn_rows, &mut cursor_up);
                        return PickerOutcome::Edit {
                            line: request.line,
                            pos: request.pos,
                        };
                    }
                }
            }
            PickerKey::Char(c) if !c.is_control() => {
                request.line.insert(request.pos, c);
                request.pos += c.len_utf8();
                if !refresh(helper, &mut request, &mut selected) {
                    clear(&mut drawn_rows, &mut cursor_up);
                    return PickerOutcome::Edit {
                        line: request.line,
                        pos: request.pos,
                    };
                }
            }
            _ => {}
        }
    }
}

/// Recompute candidates from the edited line at its cursor and reset the selection.
/// Returns false when nothing matches any more (the caller then closes the panel).
fn refresh(helper: &ShellHelper, request: &mut PickRequest, selected: &mut usize) -> bool {
    // With every character deleted there is no completion prompt to keep showing:
    // the caller closes the panel and returns to the ordinary empty line.
    if request.line.trim().is_empty() {
        request.candidates.clear();
        *selected = 0;
        return false;
    }
    let (start, candidates) = helper.pick_candidates(&request.line, request.pos);
    request.start = start;
    request.candidates = candidates;
    *selected = 0;
    !request.candidates.is_empty()
}

/// The line produced by accepting one candidate at the current cursor position.
fn candidate_line(request: &PickRequest, index: usize) -> String {
    let mut line = String::new();
    line.push_str(&request.line[..request.start]);
    line.push_str(&request.candidates[index].replacement);
    line.push_str(&request.line[request.pos..]);
    line
}

/// Backspace: remove the character before the cursor. False when at the start.
fn delete_before_cursor(line: &mut String, pos: &mut usize) -> bool {
    if *pos == 0 {
        return false;
    }
    let Some(ch) = line[..*pos].chars().next_back() else {
        return false;
    };
    let idx = *pos - ch.len_utf8();
    line.remove(idx);
    *pos = idx;
    true
}

/// Delete: remove the character at the cursor. False when at the end.
fn delete_at_cursor(line: &mut String, pos: &mut usize) -> bool {
    if *pos >= line.len() {
        return false;
    }
    line.remove(*pos);
    true
}

fn write_out(s: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(s.as_bytes());
    let _ = out.flush();
}

/// Move back to the first row of our picker drawing and clear it. The terminal cursor is
/// parked on the typed line (not at the footer), so first go down to the footer row.
fn clear(drawn_rows: &mut usize, cursor_up: &mut usize) {
    if *drawn_rows == 0 {
        return;
    }
    let mut out = String::new();
    if *cursor_up > 0 {
        out.push_str(&format!("\x1b[{}B", *cursor_up));
        *cursor_up = 0;
    }
    out.push('\r');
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
    cursor_up: &mut usize,
    prompt: &FishPrompt,
    request: &PickRequest,
    selected: usize,
    rows: usize,
    cols: usize,
    color: bool,
) -> Grid {
    clear(drawn_rows, cursor_up);
    let prompt_raw = prompt.raw();
    let line_highlight = completion::highlight_line(&request.line, color);
    let total_width =
        UnicodeWidthStr::width(prompt_raw) + UnicodeWidthStr::width(request.line.as_str());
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
            "  候选 {}/{}   ←→↑↓:选择  Tab:完成  Shift+Tab:上个  字母:筛选  Enter:执行  Esc:关闭",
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

    // Park the real terminal cursor on the typed line at request.pos, so Backspace and
    // Delete visibly act at the right character (the line itself is never replaced by
    // a candidate preview while the panel is open).
    let cursor_abs =
        UnicodeWidthStr::width(prompt_raw) + UnicodeWidthStr::width(&request.line[..request.pos]);
    let cursor_row = (cursor_abs / cols.max(1)).min(prompt_rows.saturating_sub(1));
    let cursor_col = cursor_abs % cols.max(1);
    let bottom_row = prompt_rows + page_rows;
    let up = bottom_row.saturating_sub(cursor_row);
    if up > 0 {
        out.push_str(&format!("\x1b[{up}A"));
    }
    out.push('\r');
    if cursor_col > 0 {
        out.push_str(&format!("\x1b[{cursor_col}C"));
    }
    write_out(&out);

    *drawn_rows = prompt_rows + page_rows + 1;
    *cursor_up = up;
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
    fn tab_acceptance_fills_the_selected_candidate_without_touching_the_query() {
        let mut req = request(&["checkout ", "cherry-pick "]);
        req.line = "git c".to_string();
        req.start = 4;
        req.pos = 5;
        assert_eq!(candidate_line(&req, 0), "git checkout ");
        assert_eq!(candidate_line(&req, 1), "git cherry-pick ");
        // Merely selecting a candidate does not mutate the typed request.
        assert_eq!(req.line, "git c");
        assert_eq!(req.pos, 5);

        let mut mid = request(&["checkout"]);
        mid.line = "git c --help".to_string();
        mid.start = 4;
        mid.pos = 5;
        assert_eq!(candidate_line(&mid, 0), "git checkout --help");
    }

    #[test]
    fn backspace_and_delete_edit_the_actual_typed_line() {
        let mut line = "git ch".to_string();
        let mut pos = line.len();
        assert!(delete_before_cursor(&mut line, &mut pos));
        assert_eq!((line.as_str(), pos), ("git c", 5));
        assert!(delete_before_cursor(&mut line, &mut pos));
        assert_eq!((line.as_str(), pos), ("git ", 4));
        assert!(delete_before_cursor(&mut line, &mut pos));
        assert_eq!((line.as_str(), pos), ("git", 3));
        pos = 0;
        assert!(!delete_before_cursor(&mut line, &mut pos));
        assert_eq!((line.as_str(), pos), ("git", 0));

        let mut line = "git cx".to_string();
        let mut pos = 5; // on x
        assert!(delete_at_cursor(&mut line, &mut pos));
        assert_eq!((line.as_str(), pos), ("git c", 5));
        assert!(!delete_at_cursor(&mut line, &mut pos));
        line.insert(pos, 'h');
        assert_eq!(line, "git ch");
    }

    #[test]
    fn pager_narrow_terminal_still_uses_one_column() {
        let (ncols, _) = grid_columns(&request(&["alpha", "beta", "gamma"]), 12);
        assert_eq!(ncols, 1);
    }
}
