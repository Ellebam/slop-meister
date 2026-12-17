use super::{Result, opendil};
use serde_json::Value;

pub(super) fn check(context: &str, details: &Value, options: usize, images: usize) -> Result<()> {
    if !context.starts_with("#!opendil/") {
        return Ok(());
    }
    let source = context
        .strip_prefix("#!opendil/v1\n")
        .ok_or("unsupported DIL version")?;
    let doc = opendil::check(source)?;
    if !details["actions"].is_null()
        || doc
            .attachments
            .iter()
            .any(|key| !(1..=images).any(|pos| pos.to_string() == *key))
    {
        return Err("invalid DIL reference".into());
    }
    let spec = &details["input"];
    let controls = &doc.controls;
    let slider = |name: &str| {
        controls.get(name).is_some_and(|control| {
            let attrs = &control.attributes;
            control.tag == "slider"
                && attrs["min"] == spec["min"]
                && attrs["max"] == spec["max"]
                && attrs["value"].as_i64().is_some()
                && attrs.get("step").is_none_or(|step| step == 1)
        })
    };
    let count = controls.len();
    let valid = match spec["type"].as_str().unwrap_or("single") {
        "number" => count == 1 && slider("answer"),
        "range" => {
            count == 2
                && slider("low")
                && slider("high")
                && controls["low"].attributes["value"].as_i64()
                    <= controls["high"].attributes["value"].as_i64()
        }
        "multiple" => {
            count == options
                && (1..=options).all(|i| {
                    controls
                        .get(&format!("choice{i}"))
                        .is_some_and(|c| c.tag == "checkbox" && c.attributes["checked"] != true)
                })
        }
        "single" => {
            count == 1
                && controls.get("answer").is_some_and(|control| {
                    if options == 0 {
                        return control.tag == "input";
                    }
                    matches!(control.tag.as_str(), "radio-group" | "segmented-control")
                        && control
                            .choices
                            .iter()
                            .map(String::as_str)
                            .eq((1..=options).map(|i| i.to_string()))
                        && control.attributes["value"]
                            .as_str()
                            .is_none_or(str::is_empty)
                })
        }
        _ => false,
    };
    if !valid || controls.values().any(|c| c.attributes["disabled"] == true) {
        return Err("invalid DIL control".into());
    }
    Ok(())
}

pub(crate) fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    let kind = match path {
        RENDERER => {
            return Some((
                "text/javascript",
                include_bytes!("../../../../host/dil/bloom.js.gz"),
            ));
        }
        "/dil/parser.mjs" | "/dil/question.mjs" => "text/javascript",
        "/dil/frame.html" => "text/html; charset=utf-8",
        _ => return None,
    };
    crate::WEB
        .iter()
        .find(|a| a.name == &path[1..])
        .map(|a| (kind, a.raw))
}

pub(crate) const RENDERER: &str = "/dil/renderer.js";
pub(crate) const FRAME_POLICY: &str = "sandbox allow-scripts; frame-ancestors 'self'";
