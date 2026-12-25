//! OpenCode sends the kickoff of a launch once by itself. When its provider is ready only after its
//! window, that fails and the kickoff stays in the input field. Then the launcher presses Enter,
//! once and only in the tab that it has just opened. When anything is unclear, it presses nothing.
use super::orca;
use crate::workspace;
use serde_json::{Value, json};
use std::{
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

/// OpenCode empties the field as soon as it sends. So a kickoff that stands there this long stays.
const REST: Duration = Duration::from_secs(5);

pub(super) struct Unsent<'a> {
    ws: &'a Path,
    text: &'a str,
    session: &'a str,
    terminal: &'a str,
    /// Since when the kickoff stands in the field of this tab and process.
    seen: Option<(Instant, Value)>,
    pressed: bool,
}

impl<'a> Unsent<'a> {
    pub(super) fn new(ws: &'a Path, start: &'a Value, text: &'a str) -> Option<Self> {
        Some(Self {
            ws,
            text,
            session: start["session"].as_str()?,
            terminal: start["terminal"].as_str()?,
            seen: None,
            pressed: false,
        })
    }

    /// Nobody knows which process is in the workspace, so the five seconds start again.
    pub(super) fn unclear(&mut self) {
        self.seen = None;
    }

    /// Each look comes right after the launcher has read the session of this launch.
    pub(super) fn look(&mut self, worker: &Value, empty: bool) {
        if self.pressed {
            return;
        }
        let tab = if empty { self.waiting(worker) } else { None };
        match (&self.seen, tab) {
            (Some((since, before)), Some(tab)) if *before == tab => {
                if since.elapsed() >= REST {
                    // Also a failed call can have reached the tab, so there is never a second one.
                    self.pressed = true;
                    let _ = orca(&["terminal", "send", "--terminal", self.terminal, "--enter"]);
                }
            }
            (_, tab) => self.seen = tab.map(|tab| (Instant::now(), tab)),
        }
    }

    /// The tab and the process, when both belong to this launch and the field holds the kickoff.
    fn waiting(&self, worker: &Value) -> Option<Value> {
        if !matches!(workspace::occupants(self.ws).ok()?.as_slice(), [one] if one == worker) {
            return None;
        }
        // Each launch has its own session, so only its own window names it.
        let args = Command::new("ps")
            .args(["-ww", "-p", &worker["pid"].to_string(), "-o", "args="])
            .output()
            .ok()?;
        let args = String::from_utf8_lossy(&args.stdout).into_owned();
        let words = args.split_whitespace().collect::<Vec<_>>();
        if !words
            .windows(2)
            .any(|pair| pair == ["--session", self.session])
        {
            return None;
        }
        let shown = orca(&["terminal", "show", "--terminal", self.terminal]).ok()?;
        let tab = &shown["terminal"];
        if tab["handle"] != self.terminal
            || tab["worktreePath"] != json!(self.ws)
            || tab["connected"] != true
            || tab["writable"] != true
            || tab["orphaned"] != false
            || !tab["incarnationId"].is_string()
        {
            return None;
        }
        let read = orca(&["terminal", "read", "--terminal", self.terminal, "--screen"]).ok()?;
        let screen = &read["terminal"];
        let rows = screen["tail"]
            .as_array()?
            .iter()
            .map(Value::as_str)
            .collect::<Option<Vec<_>>>()?;
        (screen["handle"] == self.terminal
            && screen["source"] == "screen"
            && screen["status"] == "running"
            && screen["limited"] == false
            && (holds(&rows, self.text)
                || holds(&rows, &format!("{}{}", self.text, super::NOTICE))))
        .then(|| json!([tab["incarnationId"], worker]))
    }
}

/// Whether the screen is a new session of OpenCode whose input field holds exactly this text.
/// A longer text scrolls inside the field, so its start is hidden and it never counts.
fn holds(rows: &[&str], text: &str) -> bool {
    // The lower edge gives the width of the field. A wide tab shows a column of details beside it.
    let Some(edge) = rows
        .iter()
        .rposition(|row| row.trim_start().starts_with('╹'))
    else {
        return false;
    };
    let indent = rows[edge].chars().take_while(|c| *c == ' ').count();
    let after = rows[edge].chars().skip(indent + 1);
    let length = after.take_while(|c| *c == '▀').count();
    let width = indent + 1 + length;
    if length == 0 || rows[edge].chars().nth(width).is_some_and(|c| c != ' ') {
        return false;
    }
    let rows = rows
        .iter()
        .map(|row| row.chars().take(width).collect::<String>())
        .map(|row| row.trim_end().to_owned())
        .collect::<Vec<_>>();
    let filled = |rows: &[String]| {
        rows.iter()
            .filter(|row| !row.is_empty())
            .map(|row| row.trim().to_owned())
            .collect::<Vec<_>>()
    };
    let Some(top) = rows[..edge]
        .iter()
        .position(|row| row.trim_start().starts_with('┃'))
    else {
        return false;
    };
    // A question, a menu or an answer adds rows above the field or covers it.
    if !matches!(filled(&rows[..top]).as_slice(), [titles] if newest(titles))
        || !matches!(filled(&rows[edge + 1..]).as_slice(), [keys] if keys.ends_with(" commands"))
    {
        return false;
    }
    let field = rows[top..edge]
        .iter()
        .map(|row| row.trim_start().strip_prefix('┃'))
        .map(|row| row.map(|row| row.strip_prefix("  ").unwrap_or(row)))
        .collect::<Option<Vec<_>>>();
    // The last row names the agent. A command for the shell would show another word there.
    let Some(["", shown @ .., "", agent]) = field.as_deref() else {
        return false;
    };
    if !agent.starts_with("Build · ") {
        return false;
    }
    // Two columns at each side of the text stay empty.
    let room = length.saturating_sub(4);
    let mut shown = shown.iter();
    for line in text.lines() {
        let mut rest = line.trim_end();
        for row in shown.by_ref() {
            let Some(after) = rest
                .strip_prefix(*row)
                .filter(|_| rest.is_empty() == row.is_empty())
            else {
                return false;
            };
            rest = after.trim_start();
            if rest.is_empty() {
                break;
            }
            // Otherwise somebody has put a new line there.
            if !wraps(row, after, room) {
                return false;
            }
        }
        if !rest.is_empty() {
            return false;
        }
    }
    shown.next().is_none()
}

/// Whether the row of titles ends with the only new session. Earlier sessions of the workspace stand
/// before it. When one of them is open instead, its messages fill rows above the field.
fn newest(titles: &str) -> bool {
    titles
        .strip_suffix('+')
        .and_then(|row| row.trim_end().strip_suffix("New session"))
        .is_some_and(|before| {
            (before.is_empty() || before.ends_with("  ")) && !before.contains("New session")
        })
}

/// Whether the field had to start a new row here, because the next word had no room.
fn wraps(row: &str, after: &str, room: usize) -> bool {
    let used = row.chars().count() + after.len() - after.trim_start().len();
    let word = after.trim_start().chars();
    let next = if after.starts_with(char::is_whitespace) {
        word.take_while(|c| !c.is_whitespace()).count()
    } else if row.ends_with(char::is_alphanumeric) {
        // A break inside of a word needs a full row.
        1
    } else {
        word.take_while(|c| c.is_alphanumeric()).count()
    };
    used + next > room
}

#[cfg(test)]
mod tests {
    use super::holds;

    const TEXT: &str = "Mode: freeform\n\nThis is a small test in a shop. There is no manager and no board.\n\n  - Read src/one-long-name.rs first.";
    const TITLE: &str = "   New session                   +";
    const FIELD: [&str; 12] = [
        "  ┃",
        "  ┃  Mode: freeform",
        "  ┃",
        "  ┃  This is a small test in a shop.",
        "  ┃  There is no manager and no",
        "  ┃  board.",
        "  ┃",
        "  ┃    - Read src/one-long-name.rs",
        "  ┃  first.",
        "  ┃",
        "  ┃  Build · model Provider",
        "  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀",
    ];
    const KEYS: &str = "  ~/shop:one   ctrl+p commands";

    fn screen(change: impl Fn(&mut Vec<String>)) -> bool {
        let mut rows = [&[TITLE][..], &FIELD, &[KEYS]]
            .concat()
            .into_iter()
            .map(String::from)
            .collect();
        change(&mut rows);
        holds(&rows.iter().map(String::as_str).collect::<Vec<_>>(), TEXT)
    }

    #[test]
    fn the_whole_kickoff_counts_also_beside_the_details_of_a_wide_tab() {
        assert!(screen(|_| ()));
        assert!(screen(|rows| {
            for row in rows.iter_mut() {
                *row = format!("{row:42}2 tokens");
            }
            rows.insert(1, format!("{:42}New session - 1", ""));
        }));
        // An earlier session of the same workspace.
        assert!(screen(
            |rows| rows[0] = " • Shop test      New session   +".into()
        ));
    }

    #[test]
    fn a_word_wider_than_the_field_fills_whole_rows() {
        let word = "a".repeat(40);
        let screen = |field: &[&str]| {
            let field = field.iter().map(|row| format!("  ┃  {row}"));
            let rows = [TITLE.to_owned(), "  ┃".into()]
                .into_iter()
                .chain(field)
                .chain(
                    [&FIELD[9..], &[KEYS]]
                        .concat()
                        .into_iter()
                        .map(String::from),
                )
                .collect::<Vec<_>>();
            holds(&rows.iter().map(String::as_str).collect::<Vec<_>>(), &word)
        };
        let room = FIELD[11].matches('▀').count() - 4;
        assert!(screen(&[&word[..room], &word[room..]]));
        assert!(!screen(&["", &word[..room], &word[room..]]));
        assert!(!screen(&[&word[..room - 1], &word[room - 1..]]));
    }

    #[test]
    fn anything_else_on_the_screen_does_not_count() {
        type Change = fn(&mut Vec<String>);
        let changes: [(&str, Change); 21] = [
            ("empty", |rows| rows.clear()),
            ("a word more", |rows| rows[9].push_str(" Wait.")),
            ("a letter less", |rows| {
                rows[9].pop();
            }),
            ("a space more", |rows| {
                rows[2] = "  ┃  Mode:  freeform".into()
            }),
            ("a row more", |rows| rows.insert(10, "  ┃  Wait.".into())),
            ("an empty row more", |rows| rows.insert(10, "  ┃".into())),
            ("a new line between two words", |rows| {
                rows[5] = "  ┃  There is no manager".into();
                rows[6] = "  ┃  and no board.".into();
            }),
            ("a new line inside a word", |rows| {
                rows[2] = "  ┃  Mode: free".into();
                rows.insert(3, "  ┃  form".into());
            }),
            ("only the end, the start is scrolled away", |rows| {
                rows.drain(2..4);
            }),
            ("only the start", |rows| {
                rows.drain(8..10);
            }),
            ("a menu above the field", |rows| {
                rows.insert(1, "  Commands   esc".into())
            }),
            ("a menu over the field", |rows| {
                rows[4] = "  Commands   esc".into()
            }),
            ("a row beside the field", |rows| {
                rows[2] = "     Mode: freeform".into()
            }),
            ("a menu below the field", |rows| {
                rows.push("  Commands   esc".into())
            }),
            ("a session that already runs", |rows| {
                rows[0] = " • Shop test   +".into();
            }),
            ("two new sessions", |rows| {
                rows[0] = "   New session    New session   +".into();
            }),
            ("another session after the new one", |rows| {
                rows[0] = "   New session    Shop test     +".into();
            }),
            ("a title that only ends like a new session", |rows| {
                rows[0] = "   No New session   +".into();
            }),
            ("an answer above the field", |rows| {
                let answer = ["  ┃", "  ┃  Say hello.", "  ┃", "     Hello."];
                rows.splice(1..1, answer.map(String::from));
            }),
            ("a command for the shell", |rows| {
                rows[11] = "  ┃  Shell · model Provider".into()
            }),
            ("no window of OpenCode", |rows| {
                rows.retain(|row| !row.contains('╹'));
            }),
        ];
        for (name, change) in changes {
            assert!(!screen(change), "{name}");
        }
    }
}
