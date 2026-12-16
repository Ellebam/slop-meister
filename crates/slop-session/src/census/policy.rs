use serde_json::{Value, json};
use slop_transcripts::reader::{Details, Kind};
use std::{collections::BTreeMap, fs, path::Path};

pub(super) fn thresholds(raw: Option<&str>) -> Result<Value, String> {
    let Some(raw) = raw else {
        return Ok(
            json!({"debloat_bytes":65536,"redispatch_compactions":3,"compact_tokens":{"claude":200000,"codex":300000}}),
        );
    };
    let text = if raw.trim_start().starts_with('{') {
        raw.to_string()
    } else {
        let meta = fs::symlink_metadata(raw).map_err(|_| "missing thresholds")?;
        if !meta.is_file() || meta.len() > 65536 {
            return Err("invalid thresholds file".into());
        }
        fs::read_to_string(raw).map_err(|_| "unreadable thresholds")?
    };
    let v: Value = serde_json::from_str(&text).map_err(|_| "invalid thresholds")?;
    let number = |p| {
        v.pointer(p)
            .and_then(Value::as_u64)
            .filter(|n| *n > 0)
            .ok_or("invalid threshold")
    };
    Ok(
        json!({"debloat_bytes":number("/debloat_bytes")?,"redispatch_compactions":number("/redispatch_compactions")?,
      "compact_tokens":{"claude":number("/compact_tokens/claude")?,"codex":number("/compact_tokens/codex")?}}),
    )
}

fn notes(
    root: &Path,
    depth: usize,
    budget: &mut usize,
    sizes: &mut Vec<u64>,
) -> Result<(), String> {
    let Ok(items) = fs::read_dir(root) else {
        return Ok(());
    };
    let mut paths = Vec::new();
    for entry in items {
        *budget = budget.checked_sub(1).ok_or("notes inventory too large")?;
        let entry = entry.map_err(|_| "unreadable notes directory")?;
        let ty = entry.file_type().map_err(|_| "unreadable notes path")?;
        if ty.is_dir() && depth > 1 {
            notes(&entry.path(), depth - 1, budget, sizes)?
        } else if ty.is_file() && entry.file_name().to_string_lossy().ends_with("-NOTES.md") {
            paths.push(entry.path())
        }
    }
    paths.sort_unstable();
    for path in paths {
        let m = path.symlink_metadata().map_err(|_| "missing notes")?;
        if m.is_file() {
            sizes.push(m.len())
        }
    }
    Ok(())
}

pub(super) fn summary(roots: impl Iterator<Item = impl AsRef<Path>>) -> Result<Value, String> {
    let mut values = vec![];
    let mut budget = 50000;
    for root in roots {
        notes(root.as_ref(), 5, &mut budget, &mut values)?
    }
    values.sort_unstable();
    let n = values.len();
    Ok(if n == 0 {
        Value::Null
    } else {
        json!({"n":n,"p50":values[n/2],"p90":values[n*9/10],"max":values[n-1]})
    })
}

#[derive(Default)]
pub(super) struct Decisions {
    sessions: usize,
    unknown_notes: usize,
    unknown_context: usize,
    counts: BTreeMap<&'static str, usize>,
}

impl Decisions {
    pub(super) fn record(
        &mut self,
        client: &str,
        d: &Details,
        start: i128,
        end: i128,
        limits: &Value,
    ) {
        let mut last = None;
        let mut compactions = 0;
        for event in &d.events {
            if event
                .timestamp
                .as_deref()
                .and_then(|t| super::stamp(t, false))
                .is_some_and(|t| (start..end).contains(&t))
            {
                match event.kind {
                    Kind::Request => last = Some(event.input),
                    Kind::Compaction => compactions += 1,
                    Kind::Limit => (),
                }
            }
        }
        let Some(context) = last else { return };
        self.sessions += 1;
        self.unknown_context += usize::from(context.is_none());
        let mut sizes = vec![];
        if let Some(dir) = d.cwd.as_ref().filter(|p| p.is_absolute()) {
            let _ = notes(dir, 1, &mut 10000, &mut sizes);
        }
        self.unknown_notes += usize::from(sizes.is_empty());
        if context
            .zip(limits["compact_tokens"][client].as_u64())
            .is_some_and(|(n, max)| n >= max)
        {
            *self.counts.entry("native-compaction/client").or_default() += 1;
        }
        if sizes
            .first()
            .is_some_and(|n| *n > limits["debloat_bytes"].as_u64().unwrap())
        {
            *self.counts.entry("trim-notes/session").or_default() += 1;
        }
        if compactions >= limits["redispatch_compactions"].as_u64().unwrap() {
            *self
                .counts
                .entry("recommend-redispatch/manager-or-dispatcher")
                .or_default() += 1;
        }
    }
    pub(super) fn report(self, limits: Value) -> Value {
        json!({"policy":"historical-recommendation","thresholds":limits,
            "state_basis":"retrospective assumed ended turn, null wait and no open question",
            "recorded_states":self.sessions,"notes_unknown":self.unknown_notes,"context_unknown":self.unknown_context,"counts":self.counts})
    }
}
