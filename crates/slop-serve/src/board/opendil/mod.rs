//! Preflight for complete, declarative DIL. No evaluation or I/O.
//! Attribute expressions must be JSON literals. Use the streaming renderer
//! directly for documents that need executable expressions or directives.
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

type Result<T> = std::result::Result<T, &'static str>;

#[derive(Debug, Default)]
pub struct Document {
    pub controls: BTreeMap<String, Control>,
    pub attachments: Vec<String>,
}

#[derive(Debug)]
pub struct Control {
    pub tag: String,
    pub attributes: Value,
    pub choices: Vec<String>,
}

fn contracts() -> &'static Value {
    static DATA: OnceLock<Value> = OnceLock::new();
    DATA.get_or_init(|| {
        serde_json::from_str(include_str!("contracts.json")).expect("generated contracts")
    })
}

fn key(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn literal(v: &Value, depth: usize) -> bool {
    depth < 32
        && match v {
            Value::Array(items) => items.iter().all(|v| literal(v, depth + 1)),
            Value::Object(props) => props.iter().all(|(k, v)| {
                !matches!(k.as_str(), "__proto__" | "$dilHandler") && literal(v, depth + 1)
            }),
            _ => true,
        }
}

fn accepts(kind: &str, value: &Value) -> bool {
    kind.trim_start_matches('?').split('|').any(|t| match t {
        "string" => value.is_string(),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "{label:string}[]" | "{value:string,label:string}[]" => {
            value.as_array().is_some_and(|items| {
                items.iter().all(|item| {
                    item["label"].is_string()
                        && (!t.starts_with("{value") || item["value"].is_string())
                })
            })
        }
        t if t.starts_with('{') => value.as_object().is_some_and(|props| {
            props.iter().all(|(k, v)| {
                t[1..t.len() - 1].split(',').any(|part| {
                    part.split_once("?:")
                        .is_some_and(|(field, ty)| field == k && accepts(ty, v))
                })
            })
        }),
        t if t.starts_with('"') => value.as_str() == Some(t.trim_matches('"')),
        _ => false,
    })
}

fn check_chart(content: &Value) -> Result<()> {
    let rows = content["data"].as_array().ok_or("missing chart data")?;
    if rows.is_empty() {
        return Err("empty chart");
    }
    let kind = content["chartType"].as_str().ok_or("missing chart type")?;
    let (x, series) = match kind {
        "pie" => (
            &content["nameKey"],
            vec![content["valueKey"].as_str().ok_or("missing value key")?],
        ),
        "line" | "bar" | "scatter" => (
            &content["xKey"],
            content["series"]
                .as_array()
                .ok_or("missing series")?
                .iter()
                .map(|s| s["dataKey"].as_str().ok_or("missing data key"))
                .collect::<Result<Vec<_>>>()?,
        ),
        _ => return Err("invalid chart type"),
    };
    let x = x.as_str().ok_or("missing chart key")?;
    if series.is_empty()
        || rows.iter().any(|row| {
            !(row[x].is_number() || kind != "scatter" && row[x].is_string())
                || series.iter().any(|key| !row[*key].is_number())
        })
    {
        return Err("invalid chart data");
    }
    Ok(())
}

struct Parser<'a> {
    rest: &'a str,
    nodes: usize,
    doc: Document,
}

impl<'a> Parser<'a> {
    fn take(&mut self, prefix: &str) -> bool {
        if let Some(tail) = self.rest.strip_prefix(prefix) {
            self.rest = tail;
            true
        } else {
            false
        }
    }

    fn name(&mut self) -> Result<&'a str> {
        let n = self
            .rest
            .bytes()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
            .count();
        if !(1..=64).contains(&n) {
            return Err("invalid name");
        }
        let (word, tail) = self.rest.split_at(n);
        self.rest = tail;
        Ok(word)
    }

    fn value(&mut self) -> Result<Value> {
        self.rest = self.rest.trim_start();
        if self.take("{") {
            let mut input = serde_json::Deserializer::from_str(self.rest).into_iter::<Value>();
            let value = input
                .next()
                .and_then(|v| v.ok())
                .ok_or("expected JSON literal")?;
            self.rest = self.rest[input.byte_offset()..].trim_start();
            if !self.take("}") || !literal(&value, 0) {
                return Err("invalid literal");
            }
            return Ok(value);
        }
        let quote = if self.take("\"") {
            '"'
        } else if self.take("'") {
            '\''
        } else {
            return Err("expected quoted attribute");
        };
        let (v, tail) = self.rest.split_once(quote).ok_or("unclosed string")?;
        // The tag scanner treats an odd trailing backslash as an escaped quote.
        if v.bytes().rev().take_while(|c| *c == b'\\').count() % 2 == 1 {
            return Err("unclosed string");
        }
        self.rest = tail;
        Ok(Value::String(v.into()))
    }

    fn attributes(&mut self, schema: &Value, svg: bool) -> Result<(Value, bool)> {
        let mut props = Map::new();
        let closed = loop {
            let spaced = self.rest.starts_with(char::is_whitespace);
            self.rest = self.rest.trim_start();
            if self.take("/>") {
                break true;
            }
            if self.take(">") {
                break false;
            }
            if !spaced || props.len() >= 64 {
                return Err("invalid attributes");
            }
            let name = self.name()?;
            let saved = self.rest;
            self.rest = self.rest.trim_start();
            let value = if self.take("=") {
                self.value()?
            } else {
                self.rest = saved;
                Value::Bool(true)
            };
            let valid = if svg {
                (value.is_string() || value.is_number())
                    && contracts()["svgProps"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|v| v == name)
            } else {
                schema[name].as_str().is_some_and(|t| accepts(t, &value))
            };
            if !valid || props.insert(name.to_owned(), value).is_some() {
                return Err("invalid or duplicate property");
            }
        };
        if !svg
            && schema.as_object().unwrap().iter().any(|(name, kind)| {
                !kind.as_str().unwrap().starts_with('?') && !props.contains_key(name)
            })
        {
            return Err("required property missing");
        }
        Ok((Value::Object(props), closed))
    }

    fn record(&mut self, tag: &str, props: Value, choices: Vec<String>) -> Result<()> {
        if tag == "Chart" {
            check_chart(&props["content"])?;
        }
        if tag == "NodeGraph" {
            let graph = &props["content"];
            let nodes = graph["nodes"].as_array().ok_or("missing nodes")?;
            let edges = graph["edges"].as_array().ok_or("missing edges")?;
            let mut ids = BTreeSet::new();
            if nodes.is_empty() || nodes.len() > 200 || edges.len() > 400 {
                return Err("invalid graph size");
            }
            for node in nodes {
                let id = node["id"].as_str().ok_or("missing id")?;
                if id.is_empty() || !ids.insert(id) || !node["label"].is_string() {
                    return Err("invalid node");
                }
            }
            for edge in edges {
                for key in ["source", "target"] {
                    if !edge[key].as_str().is_some_and(|s| ids.contains(s)) {
                        return Err("invalid edge");
                    }
                }
            }
        }
        if tag == "Mermaid" {
            let source = props["source"].as_str().ok_or("missing diagram")?;
            if source.trim().is_empty() || source.len() > 8192 {
                return Err("invalid diagram size");
            }
        }
        if tag == "slider" {
            let min = props["min"].as_f64().unwrap_or(0.0);
            let max = props["max"].as_f64().unwrap_or(100.0);
            let step = props["step"].as_f64().unwrap_or(1.0);
            let value = props["value"].as_f64().unwrap_or(0.0);
            if min >= max || step <= 0.0 || !(min..=max).contains(&value) {
                return Err("invalid slider");
            }
        }
        if matches!(tag, "segmented-control" | "radio-group")
            && (choices.is_empty()
                || choices.iter().any(String::is_empty)
                || choices.iter().collect::<BTreeSet<_>>().len() != choices.len()
                || props["value"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && !choices.iter().any(|v| v == s)))
        {
            return Err("invalid choices");
        }
        if let Some(id) = props["attachment"].as_str() {
            if !key(id) {
                return Err("invalid attachment key");
            }
            self.doc.attachments.push(id.to_owned());
        }
        if tag != "icon"
            && let Some(name) = props["name"].as_str()
        {
            if !key(name) || self.doc.controls.contains_key(name) {
                return Err("invalid or duplicate control name");
            }
            self.doc.controls.insert(
                name.to_owned(),
                Control {
                    tag: tag.to_owned(),
                    attributes: props,
                    choices,
                },
            );
        }
        Ok(())
    }

    fn children(
        &mut self,
        parent: &str,
        rule: &str,
        depth: usize,
        in_svg: bool,
        in_button: bool,
    ) -> Result<Vec<String>> {
        if depth > 64 {
            return Err("nesting limit");
        }
        let mut radios = Vec::new();
        let mut count = 0;
        while !self.rest.is_empty() {
            if self.take("</") {
                if self.name()? != parent || !self.take(">") {
                    return Err("unmatched closing tag");
                }
                if rule.starts_with("one ") && count != 1 {
                    return Err("expected one child");
                }
                return Ok(radios);
            }
            if !self.take("<") {
                let n = self.rest.find(['<', '{', '`']).unwrap_or(self.rest.len());
                let (text, tail) = self.rest.split_at(n);
                if text.ends_with('\\') || text.contains("~~~") {
                    return Err("ambiguous delimiter");
                }
                if !text.trim().is_empty()
                    && !matches!(rule, "generic" | "inline")
                    && !matches!(parent, "text" | "tspan")
                {
                    return Err("unexpected text");
                }
                self.rest = tail;
                if self.rest.starts_with('{') {
                    return Err("executable expression or directive");
                }
                if self.rest.starts_with('`') {
                    let end = self.rest.find(|c| c != '`').unwrap_or(self.rest.len());
                    let (ticks, rest) = self.rest.split_at(end);
                    if !matches!(rule, "generic" | "inline") || end > 16 {
                        return Err("unexpected code");
                    }
                    let (code, tail) = rest.split_once(ticks).ok_or("unclosed code")?;
                    if end > 2 || code.contains(['<', '{', '\n']) || tail.starts_with('`') {
                        return Err("use CodeBlock for markup or multiline code");
                    }
                    self.rest = tail;
                }
                continue;
            }
            count += 1;
            self.nodes += 1;
            if self.nodes > 1024 {
                return Err("component limit");
            }
            let tag = self.name()?;
            let svg = in_svg || tag == "svg";
            let schema = &contracts()["schema"][tag];
            let child_rule = if svg {
                if !contracts()["svg"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|v| v == tag)
                {
                    return Err("invalid SVG element");
                }
                "SVG elements"
            } else {
                schema["children"].as_str().ok_or("unknown component")?
            };
            if !matches!(rule, "generic" | "inline" | "SVG elements")
                && !rule
                    .trim_start_matches("one ")
                    .split(" | ")
                    .any(|name| name == tag)
            {
                return Err("unexpected child");
            }
            let required = match tag {
                "radio" => "radio-group",
                "table-row" => "table",
                "table-cell" => "table-row",
                "popover-trigger" | "popover-content" => "popover",
                "carousel-item" => "carousel",
                _ => parent,
            };
            if required != parent {
                return Err("wrong parent");
            }
            let button = matches!(tag, "button" | "pressable");
            if in_button
                && (button
                    || matches!(
                        tag,
                        "input" | "slider" | "radio-group" | "checkbox" | "segmented-control"
                    ))
            {
                return Err("nested interactive control");
            }
            let (props, closed) = self.attributes(&schema["props"], svg)?;
            if tag == "radio" {
                radios.push(props["value"].as_str().ok_or("radio value")?.to_owned())
            }
            let mut choices = if closed {
                if child_rule.starts_with("one ") {
                    return Err("expected one child");
                }
                Vec::new()
            } else if child_rule == "raw" {
                self.rest = self
                    .rest
                    .split_once(&format!("</{tag}>"))
                    .ok_or("unclosed raw content")?
                    .1;
                Vec::new()
            } else {
                self.children(tag, child_rule, depth + 1, svg, in_button || button)?
            };
            if let Some(items) = props["options"].as_array() {
                for item in items {
                    choices.push(item["value"].as_str().ok_or("option value")?.to_owned())
                }
            }
            self.record(tag, props, choices)?;
        }
        if parent.is_empty() {
            Ok(radios)
        } else {
            Err("unclosed component")
        }
    }
}

/// Validate the complete source and return its named inputs and image keys.
pub fn check(source: &str) -> Result<Document> {
    if source.len() > 65536 || source.trim().is_empty() || source.contains('\0') {
        return Err("invalid document size or text");
    }
    let mut parser = Parser {
        rest: source,
        nodes: 0,
        doc: Document::default(),
    };
    parser.children("", "generic", 0, false, false)?;
    Ok(parser.doc)
}
