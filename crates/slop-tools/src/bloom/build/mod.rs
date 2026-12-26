//! Turns a words file into one finished page that loads nothing from the net.
mod picture;
mod words;

use std::{
    fmt::Write as _,
    io::{Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use base64::prelude::*;
use sha2::{Digest, Sha256};
use slop_core::Command;

use words::{Block, Result, Stop, lengths, stop};

pub const COMMANDS: &[Command] = &[Command {
    path: &["hologram", "build"],
    flags: &[("words", 1), ("page", 1)],
}];

/// What a words file can hold, for the help of the command.
pub const BLOCKS: &str = include_str!("../../../../../assets/web/page/blocks.txt");
const STYLE: &str = include_str!("../../../../../assets/web/page/page.css");
const DECIDE: &str = include_str!("../../../../../assets/web/page/decide.js");
const LETTERS: [(&str, &[u8]); 2] = [
    (
        "url(text)",
        include_bytes!("../../../../../assets/web/page/text.woff2"),
    ),
    (
        "url(head)",
        include_bytes!("../../../../../assets/web/page/head.woff2"),
    ),
];
const LIMIT: u64 = 1024 * 1024;
/// The page host keeps 64 MiB in all and drops the oldest pages first.
const LARGE: usize = 512 * 1024;

/// The words that the page itself says.
struct Own {
    now: &'static str,
    before: &'static str,
    own: &'static str,
    note: &'static str,
    answer: &'static str,
    copy: &'static str,
    open: &'static str,
    ready: &'static str,
    copied: &'static str,
    failed: &'static str,
}

const ENGLISH: Own = Own {
    now: "Now",
    before: "Before",
    own: "Own answer",
    note: "Note (optional)",
    answer: "Your answer",
    copy: "Copy",
    open: "Not answered yet:",
    ready: "All answered.",
    copied: "Copied.",
    failed: "Copying failed. Select the line and copy it by hand.",
};

const GERMAN: Own = Own {
    now: "Jetzt",
    before: "Vorher",
    own: "Eigene Antwort",
    note: "Notiz (freiwillig)",
    answer: "Deine Antwort",
    copy: "Kopieren",
    open: "Noch offen:",
    ready: "Alles beantwortet.",
    copied: "Kopiert.",
    failed: "Kopieren ging nicht. Markiere die Zeile und kopiere sie selbst.",
};

/// Safe text for the page. A figure and its short unit, such as "40 kg", stay on one line.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut words = text.split(' ').peekable();
    while let Some(word) = words.next() {
        out += word;
        if let Some(next) = words.peek() {
            let unit = next.trim_end_matches(['.', ',', ';', ':', ')', '?', '!']);
            let bound = word.ends_with(|c: char| c.is_ascii_digit())
                && (1..=3).contains(&unit.chars().count())
                && !unit.starts_with(|c: char| c.is_ascii_digit());
            out.push(if bound { '\u{a0}' } else { ' ' });
        }
    }
    super::shots::escape(&out)
}

/// A heading that knows its longest word, so that the style can make it fit.
fn heading(level: u8, text: &str) -> String {
    let word = text
        .split([' ', '-'])
        .map(|word| word.chars().count())
        .max();
    let word = word.unwrap_or_default().max(1);
    format!(
        r#"<h{level} style="--w:{word}">{}</h{level}>"#,
        escape(text)
    )
}

fn pair(parts: &[String]) -> String {
    let rest = parts.get(1).map(|rest| format!(" {}", escape(rest)));
    format!("<b>{}</b>{}", escape(&parts[0]), rest.unwrap_or_default())
}

/// The group that a block stands in, so that its neighbours become columns.
fn group(blocks: &[Block], i: usize, open: &str) -> &'static str {
    let next = blocks.get(i + 1).map(|block| block.name);
    match blocks[i].name {
        "lead" | "number" => "nums",
        "card" => "cards",
        "fold" => "folds",
        "text" => "prose",
        "steps" if next == Some("picture") => "pair",
        "picture" if open == "pair" => "pair",
        _ => "",
    }
}

/// How many blocks of one group stand together from here, and the columns that they fill evenly.
fn columns(blocks: &[Block], i: usize) -> (usize, usize) {
    let name = group(blocks, i, "");
    let run = &blocks[i..];
    let size = match name {
        // A fold holds other blocks, so its neighbour is the next fold of the section.
        "folds" => run
            .iter()
            .take_while(|block| !matches!(block.name, "section" | "number" | "lead" | "card"))
            .filter(|block| block.name == "fold")
            .count(),
        _ => run
            .iter()
            .enumerate()
            .take_while(|(n, _)| group(blocks, i + n, "") == name)
            .count(),
    };
    let leads = run[..size.min(run.len())]
        .iter()
        .filter(|block| block.name == "lead")
        .count();
    let rest = size.saturating_sub(leads);
    let columns = match (name, rest) {
        ("nums", 0..=2) => 2,
        ("nums", 3 | 5 | 6) => 3,
        ("nums", _) => 4,
        (_, 2 | 4) => 2,
        (_, 0 | 1) => 1,
        _ => 3,
    };
    (size, columns)
}

/// Part of a word. All bytes of a letter that is not ASCII count as one.
fn letter(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte >= 128
}

fn number(block: &Block, names: [&str; 2], german: bool, lead: bool) -> Result<String> {
    let part = |n: usize| escape(&block.parts[n]);
    let other: Vec<&str> = match block.parts.get(6) {
        Some(text) => text.split_whitespace().collect(),
        None => vec![&block.parts[1], &block.parts[3]],
    };
    if other.len() != 2 {
        return stop(
            block.line,
            "the other bar lengths are two numbers, such as 2.4 5",
        );
    }
    let list: Vec<_> = other.iter().map(|text| (*text, block.line)).collect();
    let way_out = match block.parts.len() {
        7 => "",
        _ => ". Give two bar lengths as part 7, such as 2.4 5",
    };
    let size = lengths(&list, german, way_out)?;
    let most = size[0].max(size[1]);
    let full = if block.parts.len() < 7 && block.parts[1].contains('%') {
        most.max(100.0)
    } else {
        most.max(1e-9) * 1.15
    };
    // Letters are drawn smaller than digits.
    let width = |n: usize| -> f64 {
        let text = block.parts[n].chars();
        text.map(|c| if c.is_alphabetic() { 0.6 } else { 1.0 })
            .sum()
    };
    let long = width(1).max(width(3)) > 5.0;
    let mut out = format!(
        r#"<article class="num{}{}" style="--a:{};--b:{};--m:{full}"><h3>{}</h3>"#,
        if lead { " lead" } else { "" },
        if long { " long" } else { "" },
        size[0],
        size[1],
        part(0),
    );
    // A value stays on one line unless it is a whole sentence. Its letters are smaller.
    let value_of = |n: usize| {
        let text = &block.parts[n];
        let mut out = String::new();
        for run in text.as_bytes().chunk_by(|a, b| letter(*a) == letter(*b)) {
            let run = std::str::from_utf8(run).expect("a cut beside an ASCII byte");
            let tag = run.starts_with(|c: char| c.is_alphabetic());
            let run = super::shots::escape(run);
            out += &if tag { format!("<i>{run}</i>") } else { run };
        }
        if text.chars().count() < 14 {
            out.replace(' ', "\u{a0}")
        } else {
            out
        }
    };
    for (class, name, value, unit) in [("now", names[0], 1, 2), ("was", names[1], 3, 4)] {
        write!(
            out,
            r#"<p class="{class}"><small>{}</small><b>{}</b><span>{}</span></p>"#,
            escape(name),
            value_of(value),
            part(unit)
        )
        .unwrap();
    }
    out += r#"<div class="viz" aria-hidden="true"><i></i><i></i></div>"#;
    if let Some(text) = block.parts.get(5) {
        write!(out, r#"<p class="say">{}</p>"#, escape(text)).unwrap();
    }
    Ok(out + "</article>")
}

fn bars(block: &Block, german: bool) -> Result<String> {
    let list: Vec<_> = block
        .rows
        .iter()
        .map(|row| (row.cells[1].as_str(), row.line))
        .collect();
    let size = lengths(&list, german, "")?;
    let most = size.iter().copied().fold(1e-9, f64::max);
    let part = |n: usize| escape(&block.parts[n]);
    // The style changes how the table is drawn, so its parts say what they are.
    let mut out = format!(
        r#"<table class="bars" role="table" style="--m:{most}"><caption>{}</caption><thead role="rowgroup"><tr role="row"><th role="columnheader">{}</th><th role="columnheader">{}</th></tr></thead><tbody role="rowgroup">"#,
        part(0),
        part(1),
        part(2)
    );
    for (row, value) in block.rows.iter().zip(size) {
        write!(
            out,
            r#"<tr role="row" style="--v:{value}"><th role="rowheader">{}</th><td role="cell"><b>{}</b></td></tr>"#,
            escape(&row.cells[0]),
            escape(&row.cells[1])
        )
        .unwrap();
    }
    Ok(out + "</tbody></table>")
}

fn table(block: &Block, german: bool) -> String {
    let (head, body) = block.rows.split_first().expect("the reader wants a head");
    // A column of figures stands at the right edge, a column of words at the left.
    let class = |n: usize| {
        let figures = body.iter().all(|row| {
            let cell = row.cells[n].trim_start_matches(['~', '+', '<', '>', '€', '$', ' ']);
            cell.is_empty()
                || matches!(cell, "-" | "–" | "?")
                || cell.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '−')
                    && words::figure(cell, german).is_some_and(|(_, rest)| rest.len() < 8)
        });
        if n > 0 && figures {
            r#" class="n""#
        } else {
            ""
        }
    };
    let name = escape(&block.parts[0]);
    let mut out = format!(
        r#"<div class="wide" tabindex="0" role="region" aria-label="{name}"><table><caption>{name}</caption><thead><tr>"#
    );
    for (n, cell) in head.cells.iter().enumerate() {
        write!(out, r#"<th scope="col"{}>{}</th>"#, class(n), escape(cell)).unwrap();
    }
    out += "</tr></thead><tbody>";
    for row in body {
        write!(out, r#"<tr><th scope="row">{}</th>"#, escape(&row.cells[0])).unwrap();
        for (n, cell) in row.cells.iter().enumerate().skip(1) {
            write!(out, "<td{}>{}</td>", class(n), escape(cell)).unwrap();
        }
        out += "</tr>";
    }
    out + "</tbody></table></div>"
}

/// One question. The page sends nothing, its script only writes the answer line.
fn decision(block: &Block, number: u32, own: &Own) -> Result<String> {
    // The own answer is always D, or the next letter when there are more options.
    let last = block.rows.len().max(3);
    let letter = |n: usize| char::from(b'A' + n as u8);
    if last > 20 {
        return stop(block.line, "a decision has at most 20 options");
    }
    let mut out = format!(
        r#"<fieldset class="ask" data-number="{number}"><legend>{number}. {}</legend>"#,
        escape(&block.parts[0])
    );
    for (n, row) in block.rows.iter().enumerate() {
        let advice = row
            .cells
            .get(2)
            .map(|text| format!("<em>{}</em>", escape(text)));
        write!(
            out,
            r#"<label><input type="radio" name="q{number}" value="{0}"><span><b>{0}. {1}</b><br>{2}{3}</span></label>"#,
            letter(n),
            escape(&row.cells[0]),
            escape(&row.cells[1]),
            advice.unwrap_or_default()
        )
        .unwrap();
    }
    write!(
        out,
        r#"<div class="own"><label><input type="radio" name="q{number}" value="{0}"><span><b>{0}. {1}</b></span></label><textarea rows="2" data-letter="{0}" aria-label="{number}{0}. {1}"></textarea></div><label class="more">{2}<textarea rows="2"></textarea></label></fieldset>"#,
        letter(last),
        own.own,
        own.note
    )
    .unwrap();
    Ok(out)
}

fn html(blocks: &[Block], root: &Path, folder: &Path) -> Result<(String, usize)> {
    let one = |name: &str| blocks.iter().find(|block| block.name == name);
    let german = match one("language") {
        None => false,
        Some(block) => match block.parts[0].to_lowercase().as_str() {
            "en" => false,
            "de" => true,
            _ => return stop(block.line, "language is en or de"),
        },
    };
    let own = if german { &GERMAN } else { &ENGLISH };
    let names = one("labels").map_or([own.now, own.before], |block| {
        [block.parts[0].as_str(), block.parts[1].as_str()]
    });
    let mut main = String::new();
    let (mut open, mut section, mut fold, mut alone) = ("", false, false, false);
    let (mut asked, mut pictures, mut heavy) = (Vec::new(), 0, 0);
    for (i, block) in blocks.iter().enumerate() {
        let (name, line) = (block.name, block.line);
        if matches!(name, "title" | "kind" | "intro" | "language" | "labels") {
            continue;
        }
        let ends = [
            "section", "fold", "lead", "number", "card", "note", "good", "decision",
        ];
        if fold && ends.contains(&name) {
            main += "</details>";
            fold = false;
        }
        if !fold {
            let next = group(blocks, i, open);
            if next != open {
                main += if open.is_empty() { "" } else { "</div>" };
                alone = false;
                if matches!(next, "nums" | "cards" | "folds") {
                    let (size, columns) = columns(blocks, i);
                    alone = size == 1;
                    write!(main, r#"<div class="{next}" style="--c:{columns}">"#).unwrap();
                } else if !next.is_empty() {
                    write!(main, r#"<div class="{next}">"#).unwrap();
                }
                open = next;
            }
        }
        let text = block
            .parts
            .first()
            .map(|text| escape(text))
            .unwrap_or_default();
        main += &match name {
            "section" => {
                let end = if section { "</section>" } else { "" };
                section = true;
                format!("{end}<section>{}", heading(2, &block.parts[0]))
            }
            "sub" | "text" => format!(r#"<p class="{name}">{text}</p>"#),
            "note" => format!(r#"<aside class="note">{}</aside>"#, pair(&block.parts)),
            "good" => format!(r#"<aside class="note ok">{}</aside>"#, pair(&block.parts)),
            // A number without neighbours has the whole width, so it stands there like the lead.
            "lead" | "number" => number(block, names, german, alone || name == "lead")?,
            "card" => {
                let tip = block.parts.get(2);
                let tip = tip.map(|tip| format!(r#"<p class="tip">{}</p>"#, escape(tip)));
                format!(
                    r#"<article class="card"><h3>{text}</h3><p>{}</p>{}</article>"#,
                    escape(&block.parts[1]),
                    tip.unwrap_or_default()
                )
            }
            "bars" => bars(block, german)?,
            "table" => table(block, german),
            "list" => {
                block.rows.iter().fold("<ul>".into(), |out: String, row| {
                    out + "<li>" + &escape(&row.cells[0]) + "</li>"
                }) + "</ul>"
            }
            "steps" => {
                let mut out = r#"<ol class="steps">"#.to_owned();
                for row in &block.rows {
                    let [short, long] = [&row.cells[0], &row.cells[1]].map(|text| escape(text));
                    write!(out, "<li><b>{short}</b><span>{long}</span></li>").unwrap();
                }
                out + "</ol>"
            }
            "picture" => {
                pictures += 1;
                let [file, alt, below] = [0, 1, 2].map(|n| block.parts[n].as_str());
                let image = picture::read(root, folder, file, alt, pictures)
                    .map_err(|why| Stop(line, why))?;
                heavy += image.len();
                let below = escape(below);
                format!(r#"<figure class="pic">{image}<figcaption>{below}</figcaption></figure>"#)
            }
            "decision" => {
                let number = match block.parts.get(1) {
                    Some(text) => match text.parse() {
                        Ok(n @ 1..=999) => n,
                        _ => return stop(line, "the fixed number is a whole number from 1 to 999"),
                    },
                    None => asked.last().map_or(1, |n| n + 1),
                };
                if asked.contains(&number) {
                    return stop(line, format!("decision {number} stands twice"));
                }
                asked.push(number);
                decision(block, number, own)?
            }
            "fold" => {
                fold = true;
                format!("<details><summary>{text}</summary>")
            }
            _ => return stop(line, format!("{name} has no form")),
        };
    }
    main += if fold { "</details>" } else { "" };
    main += if open.is_empty() { "" } else { "</div>" };
    main += if section { "</section>" } else { "" };

    let head = |name: &str| one(name).map(|block| escape(&block.parts[0]));
    let title = head("title").unwrap_or_default();
    let kind = head("kind").map(|text| format!(r#"<p class="kind">{text}</p>"#));
    let intro = head("intro").map(|text| format!(r#"<p class="lede">{text}</p>"#));
    let mut policy = "default-src 'none'; style-src 'unsafe-inline'; img-src data:; font-src data:; base-uri 'none'; form-action 'none'".to_owned();
    let mut tail = String::new();
    if !asked.is_empty() {
        let hash = BASE64_STANDARD.encode(Sha256::digest(DECIDE));
        write!(policy, "; script-src 'sha256-{hash}'").unwrap();
        write!(
            tail,
            r#"<div class="answer" role="region" aria-label="{}" data-open="{}" data-ready="{}" data-copied="{}" data-failed="{}"><p></p><output></output><button type="button">{}</button></div><script>{DECIDE}</script>"#,
            own.answer, own.open, own.ready, own.copied, own.failed, own.copy
        )
        .unwrap();
    }
    let page = format!(
        r#"<!doctype html>
<!-- Letters: Newsreader. Copyright 2020 The Newsreader Project Authors (http://github.com/productiontype/Newsreader). SIL Open Font License 1.1, https://openfontlicense.org -->
<html lang="{}"><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="{policy}"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><title>{title}</title><style>{}</style></head><body><header class="top">{}{}{}</header><main>{main}</main>{tail}</body></html>
"#,
        if german { "de" } else { "en" },
        style(),
        kind.unwrap_or_default(),
        one("title")
            .map(|block| heading(1, &block.parts[0]))
            .unwrap_or_default(),
        intro.unwrap_or_default(),
    );
    Ok((page, heavy))
}

/// The style without its remarks and line ends, with the letters inside.
fn style() -> String {
    static REMARK: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"(?s)/\*.*?\*/").unwrap());
    let mut css: String = REMARK
        .replace_all(STYLE, "")
        .lines()
        .map(str::trim)
        .collect();
    for (name, data) in LETTERS {
        let data = BASE64_STANDARD.encode(data);
        css = css.replace(name, &format!("url(data:font/woff2;base64,{data})"));
    }
    css
}

/// Exit code 2 and the line for wrong words, 1 when a file cannot be read or written.
pub fn run(args: &clap::ArgMatches) -> std::result::Result<(), (u8, String)> {
    let file = |name: &str| args.get_one::<String>(name).map(Path::new);
    let (Some(source), Some(target)) = (file("words"), file("page")) else {
        return Err((
            2,
            "hologram build needs --words <file> and --page <file>".into(),
        ));
    };
    let unread = |_| {
        (
            1,
            format!("cannot read the words file {}", source.display()),
        )
    };
    let input = std::fs::File::options()
        .read(true)
        .custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32)
        .open(source)
        .map_err(unread)?;
    let mut text = String::new();
    input
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .map_err(unread)?;
    if text.len() as u64 > LIMIT {
        return Err((2, "the words file is larger than 1 MiB".into()));
    }
    let source = source.canonicalize().map_err(unread)?;
    if target.extension().is_none_or(|kind| kind != "html") {
        return Err((2, "the name of the page ends with .html".into()));
    }
    let root = picture::root(&source).ok_or((1, "the words file has no folder".to_owned()))?;
    let folder = source.parent().unwrap_or(&root);
    let (page, heavy) = words::read(&text)
        .and_then(|blocks| html(&blocks, &root, folder))
        .map_err(|Stop(line, why)| (2, format!("line {line}: {why}")))?;
    let unwritten = |_| (1, format!("cannot write the page {}", target.display()));
    if target.is_symlink() || target.canonicalize().is_ok_and(|path| path == source) {
        return Err((1, format!("{} is not a page of its own", target.display())));
    }
    // A page is whole or not there, also when the disk is full.
    let place = target.parent().filter(|p| !p.as_os_str().is_empty());
    let mut new =
        tempfile::NamedTempFile::new_in(place.unwrap_or(Path::new("."))).map_err(unwritten)?;
    new.write_all(page.as_bytes()).map_err(unwritten)?;
    new.persist(target)
        .map_err(|error| unwritten(error.error))?;
    println!(
        "{}: {} KiB, pictures {} KiB of it",
        target.display(),
        page.len().div_ceil(1024),
        heavy.div_ceil(1024)
    );
    if page.len() > LARGE {
        eprintln!(
            "This page is large. The page host keeps 64 MiB in all and drops the oldest pages first, so make the pictures smaller."
        );
    }
    Ok(())
}
