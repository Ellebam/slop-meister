//! Pictures that a words file names. A drawing is written new from a list of allowed parts, so
//! nothing that this reader does not understand reaches the page.
use std::{
    fmt::Write,
    io::Read,
    path::{Path, PathBuf},
};

use base64::prelude::*;
use regex::Regex;

use crate::bloom::{
    cleanup,
    shots::{self, escape},
};

type Result<T> = std::result::Result<T, String>;
type Attributes<'a> = Vec<(&'a str, String)>;

const LIMIT: u64 = 1024 * 1024;

/// The folder that a picture must lie in: the worktree of the words file, else its own folder.
pub fn root(words: &Path) -> Option<PathBuf> {
    let folder = words.parent()?;
    let tree = folder.ancestors().find(|p| p.join(".git").exists());
    Some(tree.unwrap_or(folder).to_owned())
}

pub fn read(root: &Path, folder: &Path, name: &str, alt: &str, count: usize) -> Result<String> {
    let path = folder
        .join(name)
        .canonicalize()
        .map_err(|_| format!("no picture {name}"))?;
    if !path.starts_with(root) {
        return Err(format!(
            "{name} lies outside the worktree of the words file"
        ));
    }
    // Opens without following a link, so a swapped folder cannot lead out after the check above.
    let file = cleanup::open(&path).map_err(|_| format!("{name} is not a plain file"))?;
    let mut data = Vec::new();
    file.take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| format!("cannot read {name}"))?;
    if data.len() as u64 > LIMIT {
        return Err(format!("{name} is larger than 1 MiB. Make it smaller"));
    }
    let kind = path.extension().and_then(|x| x.to_str()).unwrap_or("");
    if kind.eq_ignore_ascii_case("svg") {
        let text = std::str::from_utf8(&data).map_err(|_| format!("{name} is not UTF-8"))?;
        return svg(text, alt, count).map_err(|why| format!("{name}: {why}"));
    }
    let mime = shots::kind(&data)
        .map_err(|_| format!("{name} must be an SVG or a complete PNG or JPEG file"))?;
    Ok(format!(
        r#"<img alt="{}" src="data:{mime};base64,{}">"#,
        escape(alt),
        BASE64_STANDARD.encode(data)
    ))
}

const ELEMENTS: &[&str] = &[
    "svg",
    "g",
    "path",
    "rect",
    "circle",
    "ellipse",
    "line",
    "polyline",
    "polygon",
    "text",
    "tspan",
    "defs",
    "linearGradient",
    "radialGradient",
    "stop",
    "clipPath",
    "mask",
    "marker",
    "pattern",
    "symbol",
    "use",
    "title",
    "desc",
];

/// Where a part lies and what it points to. Every other attribute is left out.
const PLACES: &[&str] = &[
    "clipPathUnits",
    "cx",
    "cy",
    "d",
    "dx",
    "dy",
    "fr",
    "fx",
    "fy",
    "gradientTransform",
    "gradientUnits",
    "height",
    "href",
    "id",
    "lengthAdjust",
    "markerHeight",
    "markerUnits",
    "markerWidth",
    "maskContentUnits",
    "maskUnits",
    "offset",
    "orient",
    "pathLength",
    "patternContentUnits",
    "patternTransform",
    "patternUnits",
    "points",
    "preserveAspectRatio",
    "r",
    "refX",
    "refY",
    "rotate",
    "rx",
    "ry",
    "spreadMethod",
    "style",
    "textLength",
    "transform",
    "viewBox",
    "width",
    "x",
    "x1",
    "x2",
    "y",
    "y1",
    "y2",
];

/// How a part is painted, as an attribute or inside `style`. Nothing here can leave the drawing.
const PAINT: &[&str] = &[
    "alignment-baseline",
    "baseline-shift",
    "clip-path",
    "clip-rule",
    "color",
    "display",
    "dominant-baseline",
    "fill",
    "fill-opacity",
    "fill-rule",
    "font",
    "font-family",
    "font-size",
    "font-stretch",
    "font-style",
    "font-variant",
    "font-weight",
    "letter-spacing",
    "marker",
    "marker-end",
    "marker-mid",
    "marker-start",
    "mask",
    "opacity",
    "paint-order",
    "shape-rendering",
    "stop-color",
    "stop-opacity",
    "stroke",
    "stroke-dasharray",
    "stroke-dashoffset",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-opacity",
    "stroke-width",
    "text-anchor",
    "text-decoration",
    "text-rendering",
    "vector-effect",
    "visibility",
    "word-spacing",
];

/// The allowed spelling of a name. A page reads names without looking at capital letters.
fn known(name: &str, lists: &[&[&'static str]]) -> Option<&'static str> {
    let mut all = lists.iter().copied().flatten();
    all.find(|known| known.eq_ignore_ascii_case(name)).copied()
}

fn decode(text: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out += before;
        let (name, after) = after.split_once(';').ok_or("a broken & sign")?;
        let number = name.strip_prefix('#').map(|n| match n.strip_prefix('x') {
            Some(hex) => u32::from_str_radix(hex, 16),
            None => n.parse(),
        });
        out.push(match (name, number) {
            ("amp", _) => '&',
            ("lt", _) => '<',
            ("gt", _) => '>',
            ("quot", _) => '"',
            ("apos", _) => '\'',
            (_, Some(Ok(n))) => char::from_u32(n).ok_or("a broken character")?,
            _ => return Err(format!("the unknown name &{name};")),
        });
        rest = after;
    }
    Ok(out + rest)
}

/// Checks one value and gives its names a prefix, so two drawings on a page cannot mix them up.
fn value(name: &str, text: &str, prefix: &str) -> Result<String> {
    let plain: String = text
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\''))
        .collect();
    if name.to_lowercase().starts_with("on") || plain.contains("javascript:") {
        return Err("a script is not allowed".into());
    }
    let links = plain.matches("url(").count() != plain.matches("url(#").count();
    let away = ["\\", "/*", "://", "image(", "image-set(", "src(", "@import"];
    if links || away.iter().any(|word| plain.contains(word)) {
        return Err("an outside link is not allowed".into());
    }
    let named = |text: &str| {
        let bare: String = text.chars().filter(|c| !matches!(c, '"' | '\'')).collect();
        let link = Regex::new(r"(?i)url\(\s*#").unwrap();
        link.replace_all(&bare, format!("url(#{prefix}"))
            .into_owned()
    };
    let text = if name == "style" {
        let paint = |rule: &&str| {
            let name = rule.split_once(':').map(|(name, _)| name.trim());
            name.is_some_and(|name| known(name, &[PAINT]).is_some())
        };
        let rules: Vec<&str> = text.split(';').filter(paint).collect();
        rules.join(";")
    } else {
        text.to_owned()
    };
    Ok(match name {
        "id" => format!("{prefix}{text}"),
        "href" => match text.trim().strip_prefix('#') {
            Some(target) => format!("#{prefix}{target}"),
            None => return Err("an outside link is not allowed".into()),
        },
        _ if plain.contains("url(") => named(&text),
        _ => text,
    })
}

fn svg(text: &str, alt: &str, count: usize) -> Result<String> {
    let prefix = format!("p{count}-");
    let mut out = String::new();
    let mut open: Vec<&str> = Vec::new();
    let mut rest = text.trim_start_matches('\u{feff}').trim();
    let skip = |rest: &str, end: &str| -> Result<usize> {
        Ok(rest.find(end).ok_or("it is cut off")? + end.len())
    };
    while !rest.is_empty() {
        if rest.starts_with("<!--") {
            rest = &rest[skip(rest, "-->")?..];
        } else if rest.starts_with("<?") {
            rest = &rest[skip(rest, "?>")?..];
        } else if rest.starts_with("<!") {
            let end = skip(rest, ">")?;
            if !rest.starts_with("<!DOCTYPE") || rest[..end].contains('[') {
                return Err("only a plain drawing is allowed".into());
            }
            rest = &rest[end..];
        } else if let Some(tail) = rest.strip_prefix("</") {
            let (name, after) = tail.split_once('>').ok_or("it is cut off")?;
            if open.pop() != Some(name.trim()) {
                return Err("its parts are not closed in order".into());
            }
            write!(out, "</{}>", name.trim()).unwrap();
            rest = after;
        } else if let Some(tail) = rest.strip_prefix('<') {
            let end = tail
                .find(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, ':' | '-' | '_'))
                .ok_or("it is cut off")?;
            let name = &tail[..end];
            if !ELEMENTS.contains(&name) {
                return Err(format!(
                    "<{name}> is not allowed in a drawing. A PNG works too"
                ));
            }
            let first = out.is_empty();
            if first != (name == "svg") || (open.is_empty() && !first) {
                return Err("it needs exactly one <svg> around everything".into());
            }
            if matches!(open.last(), Some(&("title" | "desc"))) {
                return Err("only words can stand in a title".into());
            }
            let (list, closed, after) = attributes(&tail[end..])?;
            write!(out, "<{name}").unwrap();
            if first {
                write!(out, r#" role="img" aria-label="{}""#, escape(alt)).unwrap();
                size(&list, &mut out)?;
            }
            for (key, text) in &list {
                let key = key.strip_prefix("xlink:").unwrap_or(key);
                // The name of the format is an address, but nothing loads it and it is left out.
                if key.contains(':') || key.eq_ignore_ascii_case("xmlns") {
                    continue;
                }
                let name = known(key, &[PLACES, PAINT]);
                let safe = value(name.unwrap_or(key), text, &prefix)?;
                let Some(name) = name else { continue };
                if !(first && matches!(name, "width" | "height" | "viewBox")) {
                    write!(out, r#" {name}="{}""#, escape(&safe)).unwrap();
                }
            }
            out += if closed { "/>" } else { ">" };
            if !closed {
                open.push(name);
            }
            rest = after;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            if !open.is_empty() {
                out += &escape(&decode(&rest[..end])?);
            } else if !rest[..end].trim().is_empty() {
                return Err("it needs exactly one <svg> around everything".into());
            }
            rest = &rest[end..];
        }
    }
    if out.is_empty() || !open.is_empty() {
        return Err("it is cut off".into());
    }
    Ok(out)
}

/// The page sets the width, so the drawing must say which space its numbers mean.
fn size(list: &[(&str, String)], out: &mut String) -> Result<()> {
    let find = |name: &str| {
        let mut all = list.iter();
        all.find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    };
    let number = |text: &str| text.parse::<f64>().ok().filter(|n| n.is_finite());
    let side = |name: &str| number(find(name)?.trim_end_matches("px")).filter(|n| *n > 0.0);
    let view = match (find("viewBox"), side("width"), side("height")) {
        (Some(view), _, _) => view.to_owned(),
        (None, Some(w), Some(h)) => format!("0 0 {w} {h}"),
        _ => return Err("its <svg> needs a viewBox".into()),
    };
    let parts = view.split([' ', ',', '\n', '\t']).filter(|p| !p.is_empty());
    let parts: Option<Vec<f64>> = parts.map(number).collect();
    if !parts.is_some_and(|p| p.len() == 4 && p[2] > 0.0 && p[3] > 0.0) {
        return Err("its viewBox needs four numbers with a real width and height".into());
    }
    write!(out, r#" viewBox="{}""#, escape(&view)).unwrap();
    Ok(())
}

/// The attributes of one tag, whether it closes itself, and the text after it.
fn attributes(mut rest: &str) -> Result<(Attributes<'_>, bool, &str)> {
    let mut list = Attributes::new();
    loop {
        let next = rest.trim_start();
        if let Some(after) = next.strip_prefix("/>") {
            return Ok((list, true, after));
        }
        if let Some(after) = next.strip_prefix('>') {
            return Ok((list, false, after));
        }
        let broken = "it has a broken tag";
        if next.len() == rest.len() {
            return Err(broken.into());
        }
        let (name, after) = next.split_once('=').ok_or(broken)?;
        let name = name.trim_end();
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''));
        let (text, after) = after
            .get(1..)
            .zip(quote)
            .and_then(|(tail, quote)| tail.split_once(quote))
            .ok_or(broken)?;
        let fine = |c: char| c.is_ascii_alphanumeric() || matches!(c, ':' | '-' | '_');
        if name.is_empty()
            || !name.chars().all(fine)
            || text.contains('<')
            || list.iter().any(|(key, _)| key.eq_ignore_ascii_case(name))
        {
            return Err(broken.into());
        }
        list.push((name, decode(text)?));
        rest = after;
    }
}
