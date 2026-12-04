//! Text extraction from the terminal grid, including scrollback.
//!
//! Lines are addressed by an absolute index: `0` is the oldest scrollback line and
//! `history_len(parser)` is the first row of the live screen.

/// Position where the user pressed Enter, used to recover "command + output".
#[derive(Debug, Clone)]
pub struct CommandMark {
    line: usize,
    prefix: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// Command line as shown on screen (prompt included).
    pub command: String,
    pub output: String,
}

pub fn history_len(parser: &mut vt100::Parser) -> usize {
    let previous = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(usize::MAX);
    let len = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(previous);
    len
}

/// Visits every row in `first..=last` (absolute indices), clamped to the buffer.
fn for_each_row(
    parser: &mut vt100::Parser,
    first: usize,
    last: usize,
    mut visit: impl FnMut(usize, &vt100::Screen, u16),
) {
    let previous = parser.screen().scrollback();
    let history = history_len(parser);
    let rows = parser.screen().size().0 as usize;
    let last = last.min((history + rows).saturating_sub(1));

    let mut line = first;
    while line <= last {
        let offset = history.saturating_sub(line);
        parser.screen_mut().set_scrollback(offset);
        let top = history - offset;
        let mut view_row = line - top;
        while view_row < rows && line <= last {
            visit(line, parser.screen(), view_row as u16);
            view_row += 1;
            line += 1;
        }
    }

    parser.screen_mut().set_scrollback(previous);
}

/// Text of the columns `from..to` of a visible row.
fn row_text(screen: &vt100::Screen, row: u16, from: u16, to: u16) -> String {
    let mut text = String::new();
    for col in from..to.min(screen.size().1) {
        match screen.cell(row, col) {
            Some(cell) if cell.is_wide_continuation() => {}
            Some(cell) if cell.has_contents() => text.push_str(cell.contents()),
            _ => text.push(' '),
        }
    }
    text
}

/// Text between two `(line, column)` positions, both inclusive and already ordered.
/// Soft-wrapped rows are joined back into a single line.
pub fn range_text(parser: &mut vt100::Parser, start: (usize, u16), end: (usize, u16)) -> String {
    let mut out = String::new();
    for_each_row(parser, start.0, end.0, |line, screen, row| {
        let from = if line == start.0 { start.1 } else { 0 };
        let to = if line == end.0 {
            end.1.saturating_add(1)
        } else {
            screen.size().1
        };
        let text = row_text(screen, row, from, to);
        if screen.row_wrapped(row) && line != end.0 {
            out.push_str(&text);
        } else {
            out.push_str(text.trim_end());
            if line != end.0 {
                out.push('\n');
            }
        }
    });
    out
}

/// All buffer lines with soft wraps joined, each with the index of its first row.
fn logical_lines(parser: &mut vt100::Parser) -> Vec<(usize, String)> {
    let mut lines: Vec<(usize, String)> = Vec::new();
    let mut continuing = false;
    for_each_row(parser, 0, usize::MAX, |line, screen, row| {
        let text = row_text(screen, row, 0, screen.size().1);
        match lines.last_mut() {
            Some(last) if continuing => last.1.push_str(&text),
            _ => lines.push((line, text)),
        }
        continuing = screen.row_wrapped(row);
    });
    for (_, text) in &mut lines {
        text.truncate(text.trim_end().len());
    }
    lines
}

fn ends_like_prompt(text: &str) -> bool {
    text.trim_end().ends_with(['>', '$', '#', '%', '❯'])
}

/// Records the command line under the cursor. `typed` is text about to be sent that
/// the shell has not echoed yet (first line of a multi-line paste).
/// Returns `None` for empty prompts and full-screen applications.
pub fn mark_command(parser: &mut vt100::Parser, typed: &str) -> Option<CommandMark> {
    if parser.screen().alternate_screen() {
        return None;
    }
    let history = history_len(parser);
    let previous = parser.screen().scrollback();
    parser.screen_mut().set_scrollback(0);

    let screen = parser.screen();
    let (cursor_row, cursor_col) = screen.cursor_position();
    let mut first_row = cursor_row;
    while first_row > 0 && screen.row_wrapped(first_row - 1) {
        first_row -= 1;
    }
    let mut prefix = String::new();
    for row in first_row..cursor_row {
        prefix.push_str(&row_text(screen, row, 0, screen.size().1));
    }
    // Stop at the cursor so shell "ghost text" predictions are not captured.
    prefix.push_str(&row_text(screen, cursor_row, 0, cursor_col));
    parser.screen_mut().set_scrollback(previous);

    if typed.is_empty() {
        prefix.truncate(prefix.trim_end().len());
        if prefix.is_empty() || ends_like_prompt(&prefix) {
            return None;
        }
    } else {
        prefix.push_str(typed);
        prefix.truncate(prefix.trim_end().len());
    }

    Some(CommandMark {
        line: history + first_row as usize,
        prefix,
    })
}

/// The marked command line plus everything printed after it.
pub fn command_result(parser: &mut vt100::Parser, mark: &CommandMark) -> Option<CommandResult> {
    if parser.screen().alternate_screen() {
        return None;
    }
    let lines = logical_lines(parser);
    let matches = |text: &str| text.starts_with(&mark.prefix);
    // Prefer the marked position; indices only shrink once scrollback is full.
    let index = lines
        .iter()
        .rposition(|(start, text)| *start <= mark.line && matches(text))
        .or_else(|| lines.iter().rposition(|(_, text)| matches(text)))?;

    let command = lines[index].1.clone();
    let mut output: Vec<&str> = lines[index + 1..].iter().map(|(_, t)| t.as_str()).collect();
    while output.last().is_some_and(|l| l.is_empty()) {
        output.pop();
    }
    // Drop the next shell prompt, if the command already finished.
    if let Some(last) = output.last() {
        let same_prompt = command.starts_with(last) && last.len() < command.len();
        let powershell_prompt = last.starts_with("PS ");
        if ends_like_prompt(last) && (same_prompt || powershell_prompt) {
            output.pop();
        }
    }
    while output.last().is_some_and(|l| l.is_empty()) {
        output.pop();
    }

    Some(CommandResult {
        command,
        output: output.join("\n"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn type_and_run(parser: &mut vt100::Parser, command: &str, output: &str) -> CommandMark {
        parser.process(format!("PS C:\\x> {command}").as_bytes());
        let mark = mark_command(parser, "").expect("mark");
        parser.process(format!("\r\n{output}PS C:\\x> ").as_bytes());
        mark
    }

    #[test]
    fn recovers_command_and_output_longer_than_the_screen() {
        let mut parser = vt100::Parser::new(4, 40, 100);
        let output: String = (1..=20).map(|n| format!("line {n}\r\n")).collect();
        let mark = type_and_run(&mut parser, "dir", &output);

        let result = command_result(&mut parser, &mark).expect("result");
        assert_eq!(result.command, "PS C:\\x> dir");
        assert_eq!(result.output.lines().count(), 20);
        assert!(result.output.starts_with("line 1\n"));
        assert!(result.output.ends_with("line 20"));
    }

    #[test]
    fn finds_command_after_full_scrollback_dropped_old_lines() {
        let mut parser = vt100::Parser::new(4, 40, 10);
        for n in 0..30 {
            parser.process(format!("old {n}\r\n").as_bytes());
        }
        let mark = type_and_run(&mut parser, "make", "a\r\nb\r\nc\r\nd\r\n");

        let result = command_result(&mut parser, &mark).expect("result");
        assert_eq!(result.output, "a\nb\nc\nd");
    }

    #[test]
    fn empty_prompt_is_not_a_command() {
        let mut parser = vt100::Parser::new(4, 40, 10);
        parser.process(b"PS C:\\x> ");
        assert!(mark_command(&mut parser, "").is_none());
    }

    #[test]
    fn range_text_joins_wrapped_rows_across_scrollback() {
        let mut parser = vt100::Parser::new(2, 5, 10);
        parser.process(b"abcdefgh\r\nxy\r\nz");
        assert_eq!(range_text(&mut parser, (0, 1), (3, 0)), "bcdefgh\nxy\nz");
    }

    #[test]
    fn reading_history_keeps_the_scroll_position() {
        let mut parser = vt100::Parser::new(2, 10, 10);
        parser.process(b"1\r\n2\r\n3\r\n4\r\n5");
        parser.screen_mut().set_scrollback(1);
        assert_eq!(history_len(&mut parser), 3);
        range_text(&mut parser, (0, 0), (4, 9));
        assert_eq!(parser.screen().scrollback(), 1);
    }
}
