use super::{History, Result, Session, Verdict, candidate, key};

pub(super) fn default_tip(s: &Session) -> Option<String> {
    let base = s
        .git(&["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
        .ok()
        .filter(|r| r.starts_with("refs/remotes/origin/"))
        .unwrap_or_else(|| "refs/remotes/origin/main".into());
    s.git(&["rev-parse", "--verify", &base])
        .ok()
        .filter(|id| candidate::oid(id))
}

pub(super) fn ancestor(s: &Session, head: &str, tip: &str) -> bool {
    candidate::oid(head)
        && candidate::oid(tip)
        && s.git(&["merge-base", "--is-ancestor", head, tip]).is_ok()
}

fn squashed(s: &Session, v: &Verdict, tip: &str) -> Result<bool> {
    if v.default_tip == tip || !ancestor(s, &v.default_tip, tip) {
        return Ok(false);
    }
    // Compare paths, modes and full before/after blob IDs. Unrelated base changes
    // survive a squash, so comparing the entire tree would miss the delivery.
    let base = s.git(&["merge-base", &v.head, tip])?;
    let diff = s.git(&[
        "diff",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        &base,
        &v.head,
    ])?;
    if diff.is_empty() {
        return Ok(false);
    }
    let changes = s.git(&[
        "log",
        "--first-parent",
        "--no-merges",
        "--format=format:%x00",
        "--raw",
        "--no-abbrev",
        "--no-renames",
        &format!("{}..{tip}", v.default_tip),
    ])?;
    Ok(changes
        .split('\0')
        .any(|entry| entry.trim_matches('\n') == diff))
}

pub(super) fn next_round(s: &Session, h: &History, old: &Verdict) -> Result<u32> {
    let latest = |mode: &str, role: &str| {
        let k = key(s, mode, &s.settings.roles.get(role)?.tool);
        h.active.get(&k).or_else(|| h.rounds.get(&k)?.last())
    };
    let reviewed = match old.mode.as_str() {
        "diff" | "end" => Some(old),
        _ => latest("diff", "support"),
    };
    // A frozen diff has no commit until the operator commits it. Only a
    // verified end review of that same candidate can supply the missing head.
    let reviewed = reviewed.and_then(|v| {
        if v.head.is_empty() && v.mode == "diff" && s.launch.commit == "deny" {
            latest("end", "end_reviewer").filter(|end| end.subject == v.subject && end.at >= v.at)
        } else {
            Some(v)
        }
    });
    if let Some(v) = reviewed
        && v.at >= old.at
        && v.owner == old.owner
        && candidate::oid(&v.head)
        && ((old.head.is_empty() && old.subject == v.subject) || ancestor(s, &old.head, &v.head))
        && !ancestor(s, &v.head, &v.default_tip)
        && let Some(tip) = default_tip(s)
        && (ancestor(s, &v.head, &tip) || squashed(s, v, &tip).unwrap_or(false))
    {
        return Ok(1);
    }
    old.round
        .checked_add(1)
        .ok_or_else(|| "round overflow".into())
}
