// Links in `README.md` and `docs/` must reach a file and a heading of this repository.
// It reads Markdown as GitHub shows it, so a link in code is no link and a repeated heading gets a number.
use super::quality;
use regex::{Captures, Regex};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

fn rule(text: &str) -> Regex {
    Regex::new(text).unwrap()
}

macro_rules! rules {
    ($($name:ident = $text:expr;)*) => { $(static $name: LazyLock<Regex> = LazyLock::new(|| rule($text));)* };
}

const ATTRIBUTES: &str =
    r#"(?:\s+[A-Za-z_:][\w:.-]*(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s"'=<>`]+))?)*"#;

/// What a browser shows to nobody. Each part ends at its own tag.
fn unseen() -> String {
    let parts = ["script", "style", "textarea"]
        .map(|tag| format!(r"<{tag}(?:{ATTRIBUTES}\s*>|[\s>]).*?(?:</{tag}\s*>|$)"));
    format!("(?is)<!--.*?(?:-->|$)|{}", parts.join("|"))
}

rules! {
    ATX = r"^#{1,6}(?:[ \t]+(.*?))??(?:[ \t]+#+)?[ \t]*$";
    ITEM = r"^(?:[-+*]|\d{1,9}[.)])(?:[ \t]+|$)";
    BREAK = r"^(?:(?:\*[ \t]*){3,}|(?:-[ \t]*){3,}|(?:_[ \t]*){3,})$";
    DEFINITION = r#"^\[([^\[\]^][^\[\]]*)\]:[ \t]*\n?[ \t]*(<(?:\\.|[^<>\\\n])*>|[^\s<]\S*)(?:[ \t]+(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^()\\])*\)))?[ \t]*(?:\n|$)"#;
    ANGLE = r"^<((?:\\.|[^<>\\\n])*)>";
    TAG = &format!(r"^</?([A-Za-z][A-Za-z0-9-]*)({ATTRIBUTES})\s*/?>");
    ATTRIBUTE = r#"([A-Za-z_:][\w:.-]*)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))"#;
    RAW = r"(?i)^<(pre|script|style|textarea)(?:[\s>]|$)";
    HTML = r"(?i)^</?(?:address|article|aside|blockquote|body|center|dd|details|dialog|div|dl|dt|fieldset|figcaption|figure|footer|form|h[1-6]|header|hr|html|iframe|legend|li|link|main|menu|nav|ol|optgroup|option|p|param|section|source|summary|table|tbody|td|tfoot|th|thead|title|tr|track|ul)(?:[\s/>]|$)";
    TITLE = r#"^(?:\s+(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|\((?:\\.|[^()\\])*\)))?\s*\)"#;
    AUTOLINK = r"^<[A-Za-z][A-Za-z0-9+.-]{1,31}:[^\s<>]*>";
    EMPHASIS = r"(^|[^\w])(_{1,3})([^\s_](?:.*?[^\s_])?)(_{1,3})($|[^\w])";
    TITLES = r"(?is)<h[1-6][^>]*>(.*?)</h[1-6]\s*>";
    // The second part keeps a whole tag, so `<script>` in a quoted attribute hides nothing.
    HIDDEN = &format!(r"{}|(<[A-Za-z][A-Za-z0-9-]*{ATTRIBUTES}\s*/?>)", unseen());
    HIDDEN_HERE = &format!("^(?:{})", unseen());
    SIGN = r"\\([!-/:-@\[-`{-~])|&(?:#([0-9]{1,7})|#[xX]([0-9A-Fa-f]{1,6})|(amp|lt|gt|quot|apos));";
    MARKUP = r"<[^>]*>";
    ENTITY = r"&(?:[A-Za-z][A-Za-z0-9]*|#[0-9]+|#[xX][0-9A-Fa-f]+);";
    DROPPED = r"[^\p{Alphabetic}\p{M}\p{Nd}\p{Pc} -]";
    OUTSIDE = r"^(?:[A-Za-z][A-Za-z0-9+.-]*:|//)";
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Text,
    Heading,
    Html,
}

struct Page {
    anchors: BTreeSet<String>,
    links: Vec<Link>,
}

/// An error shows `text`, which stands in the file and went through the scan for private words. `path` did not.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Link {
    line: usize,
    text: String,
    path: String,
}

impl Link {
    fn new(line: usize, text: &str, markdown: bool) -> Self {
        let path = SIGN.replace_all(text, |sign: &Captures| {
            let number = |n, base| {
                let text = sign.get(n)?.as_str();
                char::from_u32(u32::from_str_radix(text, base).ok()?).map(String::from)
            };
            let name = sign.get(4).map(|name| match name.as_str() {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                _ => "'",
            });
            sign.get(1)
                .filter(|_| markdown)
                .map(|c| c.as_str().into())
                .or_else(|| name.map(String::from))
                .or_else(|| number(2, 10))
                .or_else(|| number(3, 16))
                .unwrap_or_else(|| sign[0].into())
        });
        Link {
            line,
            path: path.into_owned(),
            text: text.into(),
        }
    }
}

/// One run of lines that Markdown reads together.
struct Block {
    kind: Kind,
    line: usize,
    text: String,
}

fn width(line: &str) -> (usize, &str) {
    let rest = line.trim_start_matches([' ', '\t']);
    let columns = line[..line.len() - rest.len()]
        .chars()
        .fold(0, |n, c| if c == '\t' { n / 4 * 4 + 4 } else { n + 1 });
    (columns, rest)
}

fn fence(line: &str) -> Option<(char, usize)> {
    let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'))?;
    let len = line.chars().take_while(|c| *c == mark).count();
    (len > 2 && (mark == '~' || !line[len..].contains('`'))).then_some((mark, len))
}

fn blocks(text: &str) -> Vec<Block> {
    let mut out: Vec<Block> = vec![];
    // `open` says that the last block can take the next line.
    let mut open = false;
    let mut code: Option<(char, usize, usize, usize)> = None;
    let mut raw: Option<String> = None;
    let mut items: Vec<usize> = vec![];
    let mut quotes = 0;
    let front = if text.lines().next() == Some("---") {
        text.lines()
            .skip(1)
            .position(|l| l == "---")
            .map_or(0, |n| n + 2)
    } else {
        0
    };
    for (n, line) in text.lines().enumerate().skip(front) {
        let mut rest = line;
        let mut depth = 0;
        while let (0..4, tail) = width(rest)
            && let Some(tail) = tail.strip_prefix('>')
            && code.is_none_or(|(_, _, _, inside)| depth < inside)
        {
            rest = tail.strip_prefix(' ').unwrap_or(tail);
            depth += 1;
        }
        let full = rest;
        let (mut column, mut rest) = width(rest);
        let blank = rest.trim().is_empty();
        if let Some((mark, len, offset, inside)) = code {
            let end = column < offset + 4
                && rest.trim_end().chars().all(|c| c == mark)
                && rest.trim_end().len() >= len;
            if depth >= inside && (blank || column >= offset) {
                if end {
                    code = None;
                }
                continue;
            }
            code = None;
        }
        if depth != quotes && !(open && depth < quotes && !blank) {
            open = false;
            raw = None;
            items.clear();
        }
        quotes = if open { quotes } else { depth };
        if let Some(end) = &raw {
            let done = if end.is_empty() {
                blank
            } else {
                rest.to_lowercase().contains(end.as_str())
            };
            if let Some(last) = out.last_mut() {
                last.text.push('\n');
                last.text.push_str(full);
            }
            if done {
                raw = None;
                open = false;
            }
            continue;
        }
        if blank {
            open = false;
            continue;
        }
        if !open {
            while items.last().is_some_and(|offset| column < *offset) {
                items.pop();
            }
        }
        loop {
            let offset = items.last().copied().unwrap_or(0);
            if column >= offset + 4 {
                break;
            }
            let Some(marker) = ITEM.find(rest).filter(|_| !BREAK.is_match(rest.trim_end())) else {
                break;
            };
            // A new item ends the paragraph before it, at its own depth.
            while items.last().is_some_and(|offset| column < *offset) {
                items.pop();
            }
            let bullet = marker.as_str().trim_end().len();
            let (space, tail) = width(&rest[bullet..]);
            let space = if tail.is_empty() || space > 4 {
                1
            } else {
                space
            };
            open = false;
            items.push(column + bullet + space);
            column += bullet + width(&rest[bullet..]).0;
            rest = tail;
        }
        let offset = items.last().copied().unwrap_or(0);
        if rest.is_empty() || !open && column >= offset + 4 {
            continue;
        }
        let near = column < offset + 4;
        let block = |kind, text: &str| Block {
            kind,
            line: n + 1,
            text: text.into(),
        };
        if near && let Some((mark, len)) = fence(rest) {
            code = Some((mark, len, if column < offset { 0 } else { offset }, depth));
            open = false;
        } else if near && let Some(title) = ATX.captures(rest) {
            out.push(block(
                Kind::Heading,
                title.get(1).map_or("", |t| t.as_str()),
            ));
            open = false;
        } else if near
            && open
            && out.last().is_some_and(|b| b.kind == Kind::Text)
            && (rest.trim_end().chars().all(|c| c == '=')
                || rest.trim_end().chars().all(|c| c == '-'))
        {
            out.last_mut().unwrap().kind = Kind::Heading;
            open = false;
        } else if near && BREAK.is_match(rest) {
            open = false;
        } else if near
            && let Some(end) = RAW
                .captures(rest)
                .map(|c| format!("</{}>", c[1].to_lowercase()))
                .or_else(|| rest.starts_with("<!--").then(|| "-->".into()))
                .or_else(|| {
                    let lone = TAG
                        .find(rest)
                        .is_some_and(|t| rest[t.end()..].trim().is_empty());
                    (HTML.is_match(rest) || !open && lone).then(String::new)
                })
        {
            out.push(block(Kind::Html, rest));
            open = true;
            if end.is_empty() || !rest.to_lowercase().contains(&end) {
                raw = Some(end);
            }
            open &= raw.is_some();
        } else if open && !rest.starts_with('|') {
            let last = out.last_mut().unwrap();
            last.text.push('\n');
            last.text.push_str(rest);
        } else {
            out.push(block(Kind::Text, rest));
            // Each row of a table stands alone.
            open = !rest.starts_with('|');
        }
    }
    out
}

fn decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = vec![];
    let mut n = 0;
    while n < bytes.len() {
        let byte = (bytes[n] == b'%')
            .then(|| text.get(n + 1..n + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(byte.unwrap_or(bytes[n]));
        n += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The files of a `srcset`. A comma inside an address, as in `data:`, does not end it.
fn pictures(mut text: &str) -> Vec<&str> {
    let mut out = vec![];
    loop {
        text = text.trim_start_matches(|c: char| c == ',' || c.is_whitespace());
        if text.is_empty() {
            return out;
        }
        let (link, rest) = text.split_at(text.find(char::is_whitespace).unwrap_or(text.len()));
        out.push(link.trim_end_matches(','));
        text = if link.ends_with(',') {
            rest
        } else {
            rest.find(',').map_or("", |at| &rest[at..])
        };
    }
}

/// Two labels are the same without regard to capitals and to the width of a space.
fn label(text: &str) -> String {
    let words: Vec<_> = text.split_whitespace().collect();
    words.join(" ").to_lowercase()
}

/// A label has at most 999 signs, so a long run of brackets stays quick.
fn known(labels: &BTreeSet<String>, text: &str) -> bool {
    text.chars().nth(999).is_none() && labels.contains(&label(text))
}

/// Reads `(file.md "title")` and returns the file with the length of the whole.
fn target(text: &str) -> Option<(&str, usize)> {
    let body = text.strip_prefix('(')?.trim_start();
    let (link, rest) = if body.starts_with('<') {
        let whole = ANGLE.captures(body)?;
        (whole.get(1)?.as_str(), &body[whole[0].len()..])
    } else {
        let mut depth = 0;
        let mut escaped = false;
        let end = body.find(|c: char| {
            let plain = !escaped;
            escaped = c == '\\' && plain;
            match c {
                '(' if plain => depth += 1,
                ')' if plain => depth -= 1,
                _ => {}
            }
            // GitHub reads no deeper either, and a long line stays quick.
            !(0..=32).contains(&depth) || c.is_whitespace()
        })?;
        body.split_at(end)
    };
    let end = TITLE.find(rest)?.end();
    Some((link, text.len() - rest.len() + end))
}

/// A code span keeps its `_`, so it gets another sign until the emphasis is gone.
const KEPT: &str = "\u{1}";

/// Reads the links of a block and returns the text that a reader sees.
fn inline(block: &Block, labels: &BTreeSet<String>, page: &mut Page) -> String {
    let text = &block.text;
    let mut seen = String::new();
    // For each open bracket: is it a picture, and where it starts in `seen` and in `text`.
    let mut brackets: Vec<(bool, usize, usize)> = vec![];
    let mut n = 0;
    let (mut line, mut counted) = (block.line, 0);
    while let Some(c) = text[n..].chars().next() {
        let rest = &text[n..];
        line += text[counted..n].matches('\n').count();
        counted = n;
        let markdown = block.kind != Kind::Html;
        if c == '<' {
            if let Some(hidden) = HIDDEN_HERE.find(rest) {
                n += hidden.len();
                continue;
            }
            if let Some(tag) = TAG.captures(rest) {
                for pair in ATTRIBUTE.captures_iter(tag.get(2).map_or("", |a| a.as_str())) {
                    let value = pair
                        .iter()
                        .skip(2)
                        .flatten()
                        .next()
                        .map_or("", |v| v.as_str());
                    match pair[1].to_lowercase().as_str() {
                        "href" | "src" => page.links.push(Link::new(line, value.trim(), false)),
                        "srcset" => {
                            // A comma can be written as `&#44;`. Then the error shows the whole value.
                            let whole = Link::new(line, value, false);
                            page.links
                                .extend(pictures(&whole.path).iter().map(|v| Link {
                                    line,
                                    text: if value.contains('&') { value } else { v }.into(),
                                    path: v.to_string(),
                                }))
                        }
                        "name" if !tag[1].eq_ignore_ascii_case("a") => {}
                        "id" | "name" => {
                            page.anchors.insert(value.to_lowercase());
                        }
                        _ => {}
                    }
                }
                n += tag[0].len();
                continue;
            }
            if markdown && let Some(auto) = AUTOLINK.find(rest) {
                seen.push_str(&auto.as_str().replace('_', KEPT));
                n += auto.len();
                continue;
            }
        } else if markdown && c == '\\' {
            if let Some(next) = rest[1..].chars().next().filter(char::is_ascii_punctuation) {
                seen.push_str(&next.to_string().replace('_', KEPT));
                n += 2;
                continue;
            }
        } else if markdown && c == '`' {
            let len = rest.bytes().take_while(|b| *b == b'`').count();
            let mut from = len;
            while let Some(start) = rest[from..].find('`').map(|at| at + from) {
                let run = rest[start..].bytes().take_while(|b| *b == b'`').count();
                from = start + run;
                if run == len {
                    break;
                }
            }
            if from > len
                && rest[..from].ends_with(&rest[..len])
                && !rest[..from - len].ends_with('`')
            {
                let code = &rest[len..from - len];
                let code = code
                    .strip_prefix(' ')
                    .and_then(|c| c.strip_suffix(' '))
                    .filter(|c| !c.trim().is_empty())
                    .unwrap_or(code);
                seen.push_str(&code.replace('_', KEPT));
                n += from;
            } else {
                n += len;
            }
            continue;
        } else if markdown && c == '[' {
            brackets.push((text[..n].ends_with('!'), seen.len(), n + 1));
        } else if markdown
            && c == ']'
            && let Some((image, start, inner)) = brackets.pop()
        {
            let own = known(labels, &text[inner..n]);
            let end = if let Some((link, len)) = target(&rest[1..]) {
                page.links.push(Link::new(line, link, true));
                Some(len)
            } else {
                rest[1..]
                    .strip_prefix('[')
                    .and_then(|r| r.split_once(']'))
                    .filter(|(name, _)| match *name {
                        "" => own,
                        name => known(labels, name),
                    })
                    .map(|(name, _)| name.len() + 2)
                    .or_else(|| own.then_some(0))
            };
            if let Some(end) = end {
                if image {
                    seen.truncate(start);
                } else {
                    // A link holds no other link.
                    brackets.retain(|(image, ..)| *image);
                }
                n += 1 + end;
                continue;
            }
        }
        seen.push(c);
        n += c.len_utf8();
    }
    seen
}

fn read(text: &str) -> Page {
    let mut page = Page {
        anchors: BTreeSet::new(),
        links: vec![],
    };
    let mut blocks = blocks(text.trim_start_matches('\u{feff}'));
    let mut labels = BTreeSet::new();
    for block in blocks.iter_mut().filter(|b| b.kind == Kind::Text) {
        while let Some(found) = DEFINITION.captures(&block.text) {
            let link = &found[2];
            let link = link
                .strip_prefix('<')
                .and_then(|link| link.strip_suffix('>'))
                .unwrap_or(link);
            let line = block.line + found[0].trim_end().matches('\n').count();
            page.links.push(Link::new(line, link, true));
            labels.insert(label(&found[1]));
            let (used, lines) = (found[0].len(), found[0].matches('\n').count());
            block.text.drain(..used);
            block.line += lines;
        }
    }
    let mut repeats: BTreeMap<String, usize> = BTreeMap::new();
    for block in &blocks {
        let seen = inline(block, &labels, &mut page);
        let titles = match block.kind {
            Kind::Heading => vec![seen],
            // A heading can also stand in an HTML tag.
            Kind::Html => TITLES
                .captures_iter(&HIDDEN.replace_all(&block.text, "$1"))
                .map(|t| MARKUP.replace_all(&t[1], "").into_owned())
                .collect(),
            Kind::Text => vec![],
        };
        for title in titles {
            let title = ENTITY.replace_all(&title, "");
            // `__a_` is emphasis with one `_` left over. Two words side by side share
            // the space between them, so the second needs its own turn.
            let plain = |title: &str| {
                let kept =
                    |mark: &str, other: &str| KEPT.repeat(mark.len().saturating_sub(other.len()));
                EMPHASIS
                    .replace_all(title, |m: &Captures| {
                        let (left, right) = (kept(&m[2], &m[4]), kept(&m[4], &m[2]));
                        format!("{}{left}{}{right}{}", &m[1], &m[3], &m[5])
                    })
                    .into_owned()
            };
            let title = plain(&plain(&title)).replace(KEPT, "_").to_lowercase();
            let first = DROPPED.replace_all(&title, "").replace(' ', "-");
            let mut anchor = first.clone();
            while repeats.contains_key(&anchor) {
                let count = repeats.get_mut(&first).unwrap();
                *count += 1;
                anchor = format!("{first}-{count}");
            }
            repeats.insert(anchor.clone(), 0);
            page.anchors.insert(anchor);
        }
    }
    page
}

/// Names every link of `README.md`, `CONTRIBUTING.md` and `docs/` that reaches no file or no heading among `files`.
pub(super) fn check(root: &Path, files: &[PathBuf]) -> io::Result<()> {
    let names: BTreeSet<&Path> = files
        .iter()
        .filter_map(|f| f.strip_prefix(root).ok())
        .collect();
    let folders: BTreeSet<&Path> = names.iter().flat_map(|f| f.ancestors().skip(1)).collect();
    let markdown = |name: &Path| {
        name.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("md") || s.eq_ignore_ascii_case("markdown"))
    };
    let load = |name: &Path| {
        String::from_utf8(quality::read(&root.join(name), false)?)
            .map(|text| read(&text))
            .map_err(|_| io::Error::other(shown(&format!("{}: not UTF-8", name.display()))))
    };
    let own = |name: &Path| {
        name == Path::new("README.md")
            || name == Path::new("CONTRIBUTING.md")
            || name.starts_with("docs")
    };
    let mut pages: BTreeMap<PathBuf, Page> = BTreeMap::new();
    for name in names.iter().filter(|n| markdown(n) && own(n)) {
        pages.insert(name.to_path_buf(), load(name)?);
    }
    let mut broken = vec![];
    let mut wanted = vec![];
    for (name, page) in &pages {
        for link in page.links.iter().filter(|l| !OUTSIDE.is_match(&l.path)) {
            let (path, heading) = link.path.split_once('#').unwrap_or((&link.path, ""));
            let path = decoded(path.split('?').next().unwrap());
            let target = match path.strip_prefix('/') {
                Some(path) => PathBuf::from(path),
                None if path.is_empty() => name.clone(),
                None => name.with_file_name("").join(&path),
            };
            match inside(&target) {
                Some(target) if names.contains(&*target) => {
                    wanted.push((name, link, target, decoded(heading).to_lowercase()))
                }
                Some(target) if folders.contains(&*target) => wanted.push((
                    name,
                    link,
                    target.join("README.md"),
                    decoded(heading).to_lowercase(),
                )),
                _ => broken.push((name, link, "file")),
            }
        }
    }
    // A page elsewhere is read only when a link asks for one of its headings.
    let mut others: BTreeMap<PathBuf, Page> = BTreeMap::new();
    for (name, link, target, heading) in wanted {
        if heading.is_empty() || !markdown(&target) {
            continue;
        }
        if names.contains(&*target) && !own(&target) && !others.contains_key(&target) {
            others.insert(target.clone(), load(&target)?);
        }
        let page = pages.get(&target).or_else(|| others.get(&target));
        if !page.is_some_and(|p| p.anchors.contains(&heading)) {
            broken.push((name, link, "heading"));
        }
    }
    if broken.is_empty() {
        return Ok(());
    }
    broken.sort();
    let broken: Vec<_> = broken
        .iter()
        .map(|(name, link, what)| {
            let place = format!("{}:{}", name.display(), link.line);
            shown(&format!("{place}: missing {what}: {}", link.text))
        })
        .collect();
    Err(io::Error::other(broken.join("\n")))
}

/// A name must not steer the terminal.
fn shown(text: &str) -> String {
    text.replace(char::is_control, "?")
}

/// Resolves `..` without the disk and refuses a way out of the repository.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(name) => out.push(name),
            // Above the top folder there is nothing to point to.
            Component::ParentDir if !out.pop() => return None,
            _ => {}
        }
    }
    Some(out)
}

#[cfg(test)]
fn verdict(files: &[(&str, &str)]) -> String {
    use std::fs;
    let dir = tempfile::tempdir().unwrap();
    let mut paths = vec![];
    for (name, text) in files {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        paths.push(path);
    }
    check(dir.path(), &paths).map_or_else(|e| e.to_string(), |()| "green".into())
}

#[test]
fn a_wrong_link_is_named_with_file_and_line() {
    let guide = ("docs/guide.md", "# Guide\n\n## First step\n");
    let good = "[a](docs/guide.md) [b](docs/guide.md#first-step) [c](#try) [d](docs) [e](/docs/guide.md?x=1#First-Step)\n\n## Try\n";
    assert_eq!(verdict(&[("README.md", good), guide]), "green");
    for (text, wrong) in [
        ("[a](docs/gone.md)", "missing file: docs/gone.md"),
        ("[a](docs/Guide.md)", "missing file: docs/Guide.md"),
        ("[a](../README.md)", "missing file: ../README.md"),
        (
            "[a](docs/guide.md#second-step)",
            "missing heading: docs/guide.md#second-step",
        ),
        ("[a](#second-step)", "missing heading: #second-step"),
        ("![a](gone.png)", "missing file: gone.png"),
        (
            "<img alt=\"a > b\" src='gone.png'>",
            "missing file: gone.png",
        ),
        (
            "<source srcset=\"docs/guide.md 1x, gone.webp 2x\">",
            "missing file: gone.webp",
        ),
        (
            "[![a](docs/guide.md)](gone.md \"title\")",
            "missing file: gone.md",
        ),
        ("[a]\n\n[a]: gone.md", "missing file: gone.md"),
        (
            "[a](gone.md \"the \\\"real\\\" one\")",
            "missing file: gone.md",
        ),
        // The error shows what stands in the file, so nothing gets around the scan for private words.
        ("[a](docs/a\\_b.md)", "missing file: docs/a\\_b.md"),
        ("[a](docs/a&#95;b.md)", "missing file: docs/a&#95;b.md"),
        ("[a](<gone\\>.md>)", "missing file: gone\\>.md"),
        (
            "<img srcset=\"docs/guide.md 1x&#44; gone.webp 2x\">",
            "missing file: docs/guide.md 1x&#44; gone.webp 2x",
        ),
        (
            "<script a=\"</script>\"><h2>Old</h2></script>\n\n[a](#old)",
            "missing heading: #old",
        ),
        ("[a](gone.md (the \\) one))", "missing file: gone.md"),
        ("<img name=\"x\">[a](#x)", "missing heading: #x"),
        (
            "<script>\"<h2>Old</h2>\"</script>\n\n[a](#old)",
            "missing heading: #old",
        ),
        ("[a](docs/\u{1b}[31m.md)", "missing file: docs/?[31m.md"),
        ("[a](docs/OLD.MD#gone)", "missing heading: docs/OLD.MD#gone"),
    ] {
        let line = 3 + text.matches("\n\n").count() * 2;
        assert_eq!(
            verdict(&[
                ("README.md", &format!("# Top\n\n{text}\n")),
                guide,
                ("docs/OLD.MD", "# Old\n"),
            ]),
            format!("README.md:{line}: {wrong}")
        );
    }
    // A heading that got a new name breaks the link in the other file, and one run names each wrong link.
    assert_eq!(
        verdict(&[
            ("CONTRIBUTING.md", "[a](gone.md)\n"),
            ("docs/other.md", "[a](guide.md#first-step)\n[b](gone.md)\n"),
            ("docs/guide.md", "# Guide\n\n## Begin here\n"),
        ]),
        "CONTRIBUTING.md:1: missing file: gone.md\ndocs/other.md:1: missing heading: guide.md#first-step\ndocs/other.md:2: missing file: gone.md"
    );
    // Each spelling reaches the same file, and a page that no link asks for is not read.
    assert_eq!(
        verdict(&[
            (
                "README.md",
                "[a](a&b\\_c.md) [b](a&amp;b_c.md) <a href=\"a&#38;b&#x5F;c.md\">c</a>\n"
            ),
            ("a&b_c.md", "# A\n"),
            ("docs/a.md", "[a]: <x\\>>\n"),
            ("docs/x>", ""),
        ]),
        "green"
    );
    let dir = tempfile::tempdir().unwrap();
    let paths = ["README.md", "docs/a\u{7}.md", "other.md"].map(|name| dir.path().join(name));
    std::fs::create_dir(dir.path().join("docs")).unwrap();
    std::fs::write(&paths[0], "# Top\n").unwrap();
    std::fs::write(&paths[1], b"\xff").unwrap();
    std::fs::write(&paths[2], b"\xff").unwrap();
    let error = check(dir.path(), &paths).unwrap_err().to_string();
    assert_eq!(error, "docs/a?.md: not UTF-8");
    std::fs::write(&paths[1], "# Good\n").unwrap();
    check(dir.path(), &paths).unwrap();
    // The file stands on the line after its label.
    assert_eq!(
        verdict(&[("README.md", "[a]:\n  gone.md\n[b]: lost.md\n")]),
        "README.md:2: missing file: gone.md\nREADME.md:3: missing file: lost.md"
    );
    // Other folders and other places are not part of this check.
    assert_eq!(
        verdict(&[
            ("host/notes.md", "[a](gone.md)\n"),
            (
                "README.md",
                "[a](https://example.com/gone.md#x) [b](mailto:a@example.com) <a href=\"//example.com\">c</a>\n"
            ),
        ]),
        "green"
    );
}

#[test]
fn a_link_in_code_is_no_link() {
    for text in [
        "`[a](gone.md)` and ``[co`de](gone.md)``",
        "```md\n[a](gone.md)\n```",
        "~~~\n```\n[a](gone.md)\n~~~",
        "text\n\n    [a](gone.md)",
        "- item\n\n      [a](gone.md)\n\n  ```\n  [a](gone.md)\n  ```",
        "> ```\n> [a](gone.md)\n> ```",
        "<!-- [a](gone.md) --> [a](gone.md)",
        "<!--\n\n[a](gone.md)\n-->",
        "\\[a](gone.md)",
        "[a [b](#c) d](gone.md)\n# c",
        "[a [b] d](gone.md)\n\n[b]: #c\n\n# c",
        "```\n## Heading\n```",
        "[note]: this is text",
        "<script>\nconst a = '</style><img src=\"gone.png\">';\n</script>",
        "<img srcset=\"data:image/png;base64,AAAA 1x, README.md 2x\">",
        "<script>\nconst a = '<a href=\"gone.md\">';\n</script>",
    ] {
        assert_eq!(verdict(&[("README.md", text)]), "green", "{text}");
    }
    // What stands behind code is read again.
    for text in [
        "```\ncode\n```\n[a](gone.md)",
        "- ```\n  code\n  ```\n- [a](gone.md)",
        "- item\n\n    [a](gone.md)",
        "text\n    [a](gone.md)",
        "one ` tick [a](gone.md)",
        "> ```\n> code\n\n[a](gone.md)",
        "`` ` `` [a](gone.md)",
        "a <!-- a --> [a](gone.md)",
    ] {
        assert!(
            verdict(&[("README.md", text)]).ends_with("missing file: gone.md"),
            "{text}"
        );
    }
    assert_eq!(
        verdict(&[("README.md", "```\n## Inside\n```\n[a](#inside)")]),
        "README.md:4: missing heading: #inside"
    );
}

// Each pair comes from a page that GitHub rendered: public READMEs, docs/ here and the fixtures of github-slugger.
#[test]
fn anchors_are_those_of_github() {
    for (text, anchors) in [
        (
            "## Nützliche Windows Befehlszeilen-Werkzeugen",
            &["nützliche-windows-befehlszeilen-werkzeugen"][..],
        ),
        ("## Täglicher Gebrauch", &["täglicher-gebrauch"]),
        ("## Алгоритми за тематикою", &["алгоритми-за-тематикою"]),
        (
            "## `util.debuglog(section[, callback])`",
            &["utildebuglogsection-callback"],
        ),
        (
            "## ECMAScript 6+ (ES 2015+) Styles",
            &["ecmascript-6-es-2015-styles"],
        ),
        ("## Classes & Constructors", &["classes--constructors"]),
        (
            "### O-Notation (_Big O Notation_)",
            &["o-notation-big-o-notation"],
        ),
        (
            "# Antigravity CLI (`agy`)\n## Orca's sidebar",
            &["antigravity-cli-agy", "orcas-sidebar"],
        ),
        ("# 😄 - an emoji\n# en–dash", &["---an-emoji", "endash"]),
        ("# \\_\\_proto\\_\\_\n# \\-a\\-", &["__proto__", "-a-"]),
        (
            "# echo\n# echo\n# echo 1\n# echo-1\n# echo",
            &["echo", "echo-1", "echo-1-1", "echo-1-2", "echo-2"],
        ),
        (
            "# foxtrot-1\n# foxtrot\n# foxtrot",
            &["foxtrot-1", "foxtrot", "foxtrot-2"],
        ),
        (
            "<h1 align=\"center\">\n  <a href=\"x\"><img src=\"y\"></a> Orca\n</h1>",
            &["---orca"],
        ),
        ("<a name=\"naming--camelCase\"></a>", &["naming--camelcase"]),
    ] {
        let want: BTreeSet<String> = anchors.iter().map(|a| a.to_string()).collect();
        assert_eq!(read(text).anchors, want, "{text}");
    }
    let name = "名".repeat(450);
    let text = format!("[{name}]: x.png\n\n## The ![{name}]");
    assert_eq!(read(&text).anchors, BTreeSet::from(["the-".to_string()]));
    // These follow from the same rule and from the way GitHub shows such a heading.
    for (text, anchor) in [
        ("## A [link](x.md) here ##", "a-link-here"),
        ("Two words\n---", "two-words"),
        ("## ÜBER Größe", "über-größe"),
        ("# a \\_ b `c_d`", "a-_-b-c_d"),
        ("> - ## In a list", "in-a-list"),
        ("---\nname: x\n---\n# After", "after"),
        ("---\r\nname: x\r\n---\r\n# After", "after"),
        ("\u{feff}# After", "after"),
        ("[v]: x.md\n\n## The [text][v]", "the-text"),
        ("[v]: x.md\n\n## The [v][]", "the-v"),
        ("[v]: x.png\n\n## The ![v]", "the-"),
        ("## _one_ _two_", "one-two"),
        ("## __one_ two", "_one-two"),
        ("<div a=\"<script>\">\n<h2>Seen</h2>\n</div>", "seen"),
        ("[a b]: x.md\n\n## The [text][A  b]", "the-text"),
        ("## `` `slop` ``", "slop"),
        ("<h2>New</h2>\n<!-- <h2>New</h2> -->", "new"),
    ] {
        assert_eq!(
            read(text).anchors,
            BTreeSet::from([anchor.to_string()]),
            "{text}"
        );
    }
}
