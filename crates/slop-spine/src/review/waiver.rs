use super::{
    History, Pickup, Result, Session, cap, diff, history, key, matching, next_round, now, pickup,
    pinned,
};
use serde_json::json;

pub(super) fn target(s: &Session, h: &History) -> Result<Pickup> {
    let tool = pinned(s, "diff")?;
    let k = key(s, "diff", tool);
    let old = h.active.get(&k).ok_or("missing diff review")?;
    let next = next_round(s, h, old)?;
    if old.code != 1
        || !old.guide_objection
        || old.reviewer_passed != Some(false)
        || old.round < 2
        || next <= cap(s, "diff")
        || !h
            .rounds
            .get(&k)
            .and_then(|r| r.last())
            .is_some_and(|v| v.code == 1 && v.round == old.round - 1 && v.owner == old.owner)
    {
        return Err(
            "diff waiver requires two failed rounds, the cap and a guide-only objection".into(),
        );
    }
    let mut grant = pickup::target(s, h, old, next, false)?;
    matching(s, h, "diff", &grant.subject, tool)?;
    if !diff::gates_pass(s) {
        return Err("diff waiver needs passing gates".into());
    }
    let mut targets = Vec::new();
    for member in s.members() {
        let c = super::snapshot(member, "end")?;
        if member.git(&["rev-parse", "HEAD^{tree}"])? != c.tree {
            return Err("commit the frozen tree before a diff waiver".into());
        }
        grant.heads.push(member.git(&["rev-parse", "HEAD"])?);
        targets.push(&member.launch.ship_target);
    }
    grant.target =
        super::digest(json!(["diff waiver", grant.target, old, grant.heads, targets]).to_string());
    Ok(grant)
}

// One pickup covers all member deliveries and retries only while the whole set still matches.
pub(crate) fn require(
    s: &Session,
    number: u64,
    subject: &str,
    member: usize,
    sha: &str,
) -> Result<()> {
    let h = history(s)?;
    let saved = h
        .exceptions
        .get(&number.to_string())
        .ok_or("missing verified diff waiver")?;
    let mut expected = target(s, &h)?;
    expected.number = number;
    expected.at = saved.at;
    if expected.subject != subject
        || expected.heads.get(member).map(String::as_str) != Some(sha)
        || saved != &expected
        || !pickup::fresh(saved.at, now())
        || s.load::<Pickup>(&format!("pickup-{number}.json"))? != expected
    {
        return Err("expired or mismatched diff waiver".into());
    }
    Ok(())
}
