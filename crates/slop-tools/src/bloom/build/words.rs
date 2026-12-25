//! Reads the words file: one block on one line, its parts divided by `|`, its rows below it.
use std::sync::LazyLock;

use regex::Regex;

/// A stop that names the line of the words file.
#[derive(Debug)]
pub struct Stop(pub usize, pub String);

pub type Result<T> = std::result::Result<T, Stop>;

pub fn stop<T>(line: usize, why: impl Into<String>) -> Result<T> {
    Err(Stop(line, why.into()))
}

#[derive(Debug)]
pub struct Block {
    pub name: &'static str,
    pub parts: Vec<String>,
    pub rows: Vec<Row>,
    pub line: usize,
}

#[derive(Debug)]
pub struct Row {
    pub cells: Vec<String>,
    pub line: usize,
}

struct Rule {
    name: &'static str,
    parts: (usize, usize),
    /// The number of parts of a row and how many rows there must be.
    rows: Option<((usize, usize), usize)>,
}

const fn plain(name: &'static str, min: usize, max: usize) -> Rule {
    Rule {
        name,
        parts: (min, max),
        rows: None,
    }
}

const fn rows(name: &'static str, parts: (usize, usize), cells: (usize, usize)) -> Rule {
    Rule {
        name,
        parts,
        rows: Some((cells, 1)),
    }
}

const RULES: &[Rule] = &[
    plain("title", 1, 1),
    plain("kind", 1, 1),
    plain("intro", 1, 1),
    plain("language", 1, 1),
    plain("labels", 2, 2),
    plain("note", 1, 2),
    plain("good", 1, 2),
    plain("section", 1, 1),
    plain("sub", 1, 1),
    plain("text", 1, 1),
    plain("lead", 5, 7),
    plain("number", 5, 7),
    plain("card", 2, 3),
    rows("bars", (3, 3), (2, 2)),
    Rule {
        name: "table",
        parts: (1, 1),
        rows: Some(((1, usize::MAX), 2)),
    },
    rows("list", (0, 0), (1, 1)),
    rows("steps", (0, 0), (2, 2)),
    plain("picture", 3, 3),
    rows("decision", (1, 2), (2, 3)),
    plain("fold", 1, 1),
];

/// Blocks that can stand only once.
const ONCE: &[&str] = &["title", "kind", "intro", "language", "labels"];

fn split(text: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    text.split('|').map(|part| part.trim().to_owned()).collect()
}

fn amount((min, max): (usize, usize)) -> String {
    match (min, max) {
        (0, _) => "no parts".into(),
        (1, 1) => "1 filled part".into(),
        (_, usize::MAX) => format!("at least {min} filled parts, divided by |"),
        _ if min == max => format!("{min} filled parts, divided by |"),
        _ => format!("{min} to {max} filled parts, divided by |"),
    }
}

fn wrong(parts: &[String], (min, max): (usize, usize)) -> bool {
    parts.len() < min || parts.len() > max || parts.iter().any(String::is_empty)
}

pub fn read(text: &str) -> Result<Vec<Block>> {
    let mut blocks: Vec<Block> = Vec::new();
    let mut last = 1;
    for (n, raw) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let n = n + 1;
        let line = raw.trim();
        if line.chars().any(|c| c.is_control() && c != '\t') {
            return stop(n, "a control character cannot stand in the words");
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        last = n;
        if let Some(row) = line.strip_prefix("- ") {
            let Some(block) = blocks.last_mut() else {
                return stop(n, "\"- \" needs a block above it");
            };
            let rule = RULES.iter().find(|rule| rule.name == block.name);
            let Some((size, _)) = rule.and_then(|rule| rule.rows) else {
                return stop(n, format!("{} takes no rows", block.name));
            };
            let cells = split(row);
            // An empty cell of a table is fine, its first cell names the row.
            let bad = if block.name == "table" {
                cells.first().is_none_or(String::is_empty)
            } else {
                wrong(&cells, size)
            };
            if bad {
                return stop(n, format!("a row of {} needs {}", block.name, amount(size)));
            }
            if let Some(head) = block.rows.first().filter(|_| block.name == "table")
                && head.cells.len() != cells.len()
            {
                return stop(
                    n,
                    format!(
                        "this row has {} cells, the head has {}",
                        cells.len(),
                        head.cells.len()
                    ),
                );
            }
            block.rows.push(Row { cells, line: n });
            continue;
        }
        let (name, rest) = line.split_once(':').unwrap_or((line, ""));
        let name = name.trim().to_lowercase();
        let Some(rule) = RULES.iter().find(|rule| rule.name == name) else {
            let short: String = name.chars().take(40).collect();
            let all: Vec<_> = RULES.iter().map(|rule| rule.name).collect();
            return stop(
                n,
                format!("no block \"{short}\". Blocks: {}", all.join(", ")),
            );
        };
        let parts = split(rest);
        if wrong(&parts, rule.parts) {
            return stop(n, format!("{name} needs {}", amount(rule.parts)));
        }
        if ONCE.contains(&rule.name) && blocks.iter().any(|block| block.name == rule.name) {
            return stop(n, format!("{name} can stand only once"));
        }
        blocks.push(Block {
            name: rule.name,
            parts,
            rows: Vec::new(),
            line: n,
        });
    }
    for block in &blocks {
        let rule = RULES.iter().find(|rule| rule.name == block.name);
        if let Some((_, min)) = rule.and_then(|rule| rule.rows)
            && block.rows.len() < min
        {
            return stop(
                block.line,
                format!(
                    "{} needs at least {min} rows below it, each starts with \"- \"",
                    block.name
                ),
            );
        }
    }
    if !blocks.iter().any(|block| block.name == "title") {
        return stop(last, "the page needs a title");
    }
    Ok(blocks)
}

/// The first number of a text in the way its language writes it, and the text around it.
pub fn figure(text: &str, german: bool) -> Option<(f64, String)> {
    static ENGLISH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[-−]?(?:\d{1,3}(?:[,\u{a0}\u{202f}]\d{3})+(?:\.\d+)?|\d+(?:[.,]\d+)?)")
            .unwrap()
    });
    static GERMAN: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"[-−]?(?:\d{1,3}(?:[.\u{a0}\u{202f}]\d{3})+(?:,\d+)?|\d+(?:[.,]\d+)?)").unwrap()
    });
    let (rule, thousands) = if german {
        (&GERMAN, '.')
    } else {
        (&ENGLISH, ',')
    };
    let found = rule.find(text)?;
    let digits = found.as_str().replace('−', "-");
    let groups = digits
        .split([thousands, '\u{a0}', '\u{202f}'])
        .skip(1)
        .all(|group| group.split(['.', ',']).next().unwrap_or("").len() == 3);
    let plain: String = if groups {
        digits
            .chars()
            .filter(|c| !matches!(c, '\u{a0}' | '\u{202f}') && *c != thousands)
            .collect()
    } else {
        digits
    };
    let value = plain.replace(',', ".").parse().ok();
    let value = value.filter(|value: &f64| value.is_finite())?;
    let rest = format!("{}{}", &text[..found.start()], &text[found.end()..]);
    Some((value, rest.trim().to_lowercase()))
}

/// "1 day" and "2 days" are one unit. "5 m" and "30 ms" are not, so a short unit has no plural.
fn plural(one: &str, many: &str) -> bool {
    let ending = many.strip_prefix(one).unwrap_or("");
    one.chars().filter(|c| c.is_alphabetic()).count() >= 3
        && matches!(ending, "s" | "es" | "e" | "n" | "en" | "er")
}

/// "4 days 12 h", "2:30 h" and "3-5 h" hold a second number that a bar would leave out. A digit
/// inside a unit, such as "kg CO2", is none.
fn second_number(rest: &str) -> bool {
    rest.split_whitespace().any(|word| {
        let word = word.trim_start_matches(['(', ':', '-', '–', '+', '~']);
        word.starts_with(|c: char| c.is_ascii_digit())
    })
}

/// The lengths of bars that stand side by side. Bars start at zero and share one unit.
pub fn lengths(texts: &[(&str, usize)], german: bool, way_out: &str) -> Result<Vec<f64>> {
    let mut unit: Option<String> = None;
    let mut values = Vec::new();
    for &(text, line) in texts {
        let Some((value, rest)) = figure(text, german) else {
            return stop(
                line,
                format!("\"{text}\" has no figure for its bar{way_out}"),
            );
        };
        if value < 0.0 {
            return stop(
                line,
                format!("a bar cannot show the negative {text}{way_out}"),
            );
        }
        if second_number(&rest) {
            let hint = match way_out {
                "" => ". Write one figure in one unit, such as 4.5 days",
                _ => way_out,
            };
            return stop(line, format!("\"{text}\" holds two numbers{hint}"));
        }
        let first = unit.get_or_insert_with(|| rest.clone());
        if *first != rest && !plural(first, &rest) && !plural(&rest, first) {
            return stop(
                line,
                format!("\"{text}\" has another unit than the bar before it{way_out}"),
            );
        }
        values.push(value);
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::{figure, lengths};

    #[test]
    fn numbers_follow_the_language_of_the_page() {
        for (text, german, value) in [
            ("1,455", false, 1455.0),
            ("152,693.5 h", false, 152693.5),
            ("4.0 h", false, 4.0),
            ("3.125", false, 3.125),
            ("1.455", true, 1455.0),
            ("1.455,5", true, 1455.5),
            ("4,5 Std.", true, 4.5),
            ("4.0", true, 4.0),
            ("etwa 12 %", true, 12.0),
            ("−3", false, -3.0),
        ] {
            assert_eq!(figure(text, german).unwrap().0, value, "{text}");
        }
        assert!(figure("none", false).is_none());
        assert!(figure(&"9".repeat(400), false).is_none());
    }

    #[test]
    fn only_a_plural_is_the_same_unit() {
        for (one, other, same) in [
            ("1 day", "2 days", true),
            ("3 Stunden", "1 Stunde", true),
            ("5 m", "30 ms", false),
            ("4 days 12 h", "4 days", false),
            ("5 kg CO2", "7 kg CO2", true),
            ("2:30 h", "3:30 h", false),
        ] {
            let bars = lengths(&[(one, 1), (other, 2)], false, "");
            assert_eq!(bars.is_ok(), same, "{one} and {other}");
        }
    }
}
