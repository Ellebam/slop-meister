use super::*;
use regex::Regex;
use std::{fmt::Write, sync::LazyLock};

static WEB_ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:https?:\S|www\.|[\w-]+(?:\.[\w-]+)+(?::\d+)?/)").unwrap()
});
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https?://(?:[\w.-]+|\[[a-fA-F0-9:.]+\])(?::[1-9][0-9]{0,4})?(?:[/?#][^\s]*)?$")
        .unwrap()
});
static KEY_PART: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^(?:[A-Za-z_][A-Za-z0-9_]*|[0-9])$").unwrap());

pub(super) fn web_address(value: &str) -> bool {
    WEB_ADDRESS.is_match(value)
}
pub(super) fn address(value: &str) -> Result<()> {
    if !ADDRESS.is_match(value) || value.contains(['\\', '\0']) {
        return Err("DESKTOP_URL_INCOMPLETE");
    }
    Ok(())
}
pub(super) fn press(names: &[&str], field: bool, last: &Value) -> Result<String> {
    let mut presses = vec![];
    for name in names {
        for p in name.split('+') {
            if p.len() > 32 || !KEY_PART.is_match(p) {
                return Err("DESKTOP_KEY_REFUSED");
            }
            if !field
                && matches!(
                    p.to_ascii_lowercase().as_str(),
                    "enter" | "return" | "kp_enter" | "linefeed"
                )
            {
                return Err("DESKTOP_FIELD_REQUIRED");
            }
        }
        presses.push(format!("xdotool key --delay 80 {name}"));
    }
    if !field && last != "click" {
        return Err("DESKTOP_CLICK_FIRST");
    }
    Ok(presses.join(" && "))
}

// Remote clients transmit physical keys. Only send the layout verified on the screen.
pub(super) fn text(value: &str) -> Result<String> {
    const PLAIN: &str = "abcdefghijklmnopqrstuvwxyz0123456789ßäöü+#,.-< ";
    const SHIFT: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ)!\"§$%&/(=?ÄÖÜ*';:_>°";
    const ALT: &str = "@€[]{}\\|~²³µ";
    let mut out = String::new();
    if value.is_empty() || value.chars().count() > 4096 {
        return Err(ARG);
    }
    for c in value.chars() {
        let (key, modifier) = if PLAIN.contains(c) {
            (c, "")
        } else if let Some(i) = SHIFT.chars().position(|v| v == c) {
            (
                "abcdefghijklmnopqrstuvwxyz0123456789ßäöü+#,.-<^"
                    .chars()
                    .nth(i)
                    .ok_or(ARG)?,
                "Shift_L",
            )
        } else if let Some(i) = ALT.chars().position(|v| v == c) {
            (
                "qe8970ß<+23m".chars().nth(i).ok_or(ARG)?,
                "ISO_Level3_Shift",
            )
        } else if matches!(c, '^' | '´' | '\u{60}') {
            (c, if c == '\u{60}' { "Shift_L" } else { "" })
        } else {
            return Err("DESKTOP_CHARACTER_REFUSED");
        };
        let name = match key {
            'ß' => "ssharp",
            'ä' => "adiaeresis",
            'ü' => "udiaeresis",
            'ö' => "odiaeresis",
            '+' => "plus",
            '#' => "numbersign",
            ',' => "comma",
            '.' => "period",
            '-' => "minus",
            '<' => "less",
            ' ' => "space",
            '^' => "asciicircum",
            '´' | '\u{60}' => "acute",
            _ => &key.to_string(),
        };
        if !modifier.is_empty() {
            writeln!(out, "keydown {modifier}\nsleep 0.1").unwrap()
        }
        writeln!(out, "key --delay 80 {name}").unwrap();
        if !modifier.is_empty() {
            writeln!(out, "sleep 0.1\nkeyup {modifier}").unwrap()
        }
        if matches!(c, '^' | '´' | '\u{60}') {
            out.push_str("key --delay 80 space\n")
        }
    }
    Ok(out)
}

#[test]
fn keystrokes_are_commands_from_the_verified_layout_only() {
    assert!(text("a\nclick 1").is_err());
    assert!(text("Ä@?").unwrap().contains("key --delay 80 ssharp"));
    assert!(press(&["ctrl+36"], true, &Value::Null).is_err());
    assert!(press(&["ctrl+Return"], false, &json!("click")).is_err());
    assert!(address("https://example.test/a").is_ok());
    assert!(address("https://a@b.test/").is_err());
}
