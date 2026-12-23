use super::{Result, actions::operator_only, post::text};
use serde_json::{Value, json};

pub(super) type Fields = Vec<(String, String)>;
pub(super) fn one<'a>(f: &'a Fields, key: &str) -> Result<&'a str> {
    let mut values = f.iter().filter(|(k, _)| k == key);
    let s = values.next().map_or("", |(_, v)| v);
    if values.next().is_some() {
        return Err("duplicate field".into());
    }
    Ok(s)
}
fn integer(s: &str, low: i64, high: i64) -> Result<i64> {
    let n = s.parse::<i64>()?;
    if !(low..=high).contains(&n) || s.starts_with('+') || s.trim_start_matches('-').len() > 7 {
        return Err("bad value".into());
    }
    Ok(n)
}

pub(super) fn parse(q: &Value, fields: &Fields, source: Option<&str>) -> Result<Value> {
    let note = text(one(fields, "note")?, 4000, false)?;
    let spec = &q["input"];
    let kind = spec["type"].as_str().unwrap_or("single");
    let actions = q["actions"].as_array();
    let allowed = if actions.is_some() {
        &["action"][..]
    } else {
        match kind {
            "single" => &["choice"][..],
            "number" | "range" => &["value", "use"][..],
            _ => &["value"][..],
        }
    };
    if fields
        .iter()
        .any(|(k, _)| k != "token" && k != "note" && !allowed.contains(&k.as_str()))
    {
        return Err("invalid fields".into());
    }
    let mut answer = json!({"note":note});
    if let Some(device) = source {
        answer["source"] = json!(device)
    }
    let n = q["options"].as_array().ok_or("options")?.len() as i64;
    let mut value = Value::Null;
    if let Some(list) = actions {
        let s = one(fields, "action")?;
        answer["type"] = json!("action");
        if !s.is_empty() {
            if source.is_none() {
                return Err("unverified".into());
            }
            if s == "all" && q["approve_all"] == true {
                if source == Some("local") && list.iter().any(operator_only) {
                    return Err("local press".into());
                }
                answer["all"] = json!(true)
            } else {
                let i = integer(s, 1, list.len() as i64)?;
                if source == Some("local") && operator_only(&list[i as usize - 1]) {
                    return Err("local press".into());
                }
                value = json!(i);
            }
        }
        answer["value"] = value.clone()
    } else if kind == "single" {
        let s = one(fields, "choice")?;
        answer["option"] = Value::Null;
        if !s.is_empty() {
            let i = integer(s, 1, n)?;
            value = json!(i);
            answer["option"] = q["options"][i as usize - 1].clone()
        }
        answer["choice"] = value.clone()
    } else {
        let inputs = fields
            .iter()
            .filter(|(k, _)| k == "value")
            .map(|(_, v)| v.as_str())
            .collect::<Vec<_>>();
        let slider = matches!(kind, "number" | "range");
        let (low, high) = if slider {
            (
                spec["min"].as_i64().ok_or("min")?,
                spec["max"].as_i64().ok_or("max")?,
            )
        } else {
            (1, n)
        };
        let blank =
            kind == "rank" && inputs.len() == n as usize && inputs.iter().all(|s| s.is_empty());
        if !blank {
            let mut values = inputs
                .iter()
                .map(|s| integer(s, low, high))
                .collect::<Result<Vec<_>>>()?;
            if slider {
                if values.len() != 1 + usize::from(kind == "range") || !values.is_sorted() {
                    return Err("bad slider".into());
                }
                match one(fields, "use")? {
                    "yes" => {
                        value = if kind == "number" {
                            json!(values[0])
                        } else {
                            json!(values)
                        }
                    }
                    "" => (),
                    _ => return Err("bad slider".into()),
                }
            } else if !values.is_empty() {
                if kind == "multiple" {
                    values.sort_unstable()
                }
                if (kind == "rank" && values.len() != n as usize)
                    || values
                        .iter()
                        .enumerate()
                        .any(|(i, x)| values[..i].contains(x))
                {
                    return Err("invalid choices".into());
                }
                value = json!(values);
            }
        }
        answer["type"] = json!(kind);
        answer["value"] = value.clone()
    }
    if note.is_empty() && value.is_null() && answer["all"] != true {
        return Err("empty answer".into());
    }
    Ok(answer)
}
