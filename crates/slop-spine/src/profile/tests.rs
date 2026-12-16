use super::*;

#[test]
fn golden_levers() {
    let v: toml::Table = toml::from_str(BUILTIN).unwrap();
    let expected = serde_json::json!({
        "security":{"low":["halts","security_lens"],"normal":["halts","security_lens"],"high":["halts","security_lens","security_review"]},
        "stability":{"low":["break_it","gate"],"normal":["break_it","gate","guide","fix"],"high":["break_it","gate","guide","fix","mutation","tester","recheck"]},
        "performance":{"low":[],"normal":["optional_bench"],"high":["bench","performance_review"]},
        "speed":{"low":[],"normal":["kind_tier","normal_rounds"],"high":["eligible_light","one_plan_round","allowed_pairs"]}
    });
    assert_eq!(serde_json::to_value(&v["levers"]).unwrap(), expected);
}
#[test]
fn validate_after_last_override() {
    for (setting, reason) in [
        ("review.max_rounds=3", "max_rounds"),
        ("review.max_rounds=0", "max_rounds"),
        ("handoff='after_plan'", "handoff"),
        ("performance='high'", "benchmark"),
        ("end_reviewer.enabled=false\nsecurity='high'", "conflicts"),
        (
            "end_reviewer.enabled=false\nperformance='high'",
            "conflicts",
        ),
        ("support.tier='light'", "strong"),
        ("worker.tier='unknown'", "unknown"),
        (
            "support.tool='agy'\nsupport.model='claude-opus-5-5'\nsupport.effort='high'",
            "strong",
        ),
    ] {
        let mut r = Request::new("code");
        r.order = setting.parse().unwrap();
        assert!(
            resolve(r, [None, None], |_| true)
                .unwrap_err()
                .contains(reason),
            "{setting}"
        );
    }
    assert!(
        resolve(Request::new("code"), [None, None], |t| t != "claude")
            .unwrap_err()
            .contains("unavailable")
    );
    let mut r = Request::new("code");
    r.profile = Some("unsafe");
    assert!(
        resolve(
            r,
            [Some("[profile.unsafe.end_reviewer]\nenabled=false"), None],
            |_| true
        )
        .unwrap_err()
        .contains("operator plot")
    );
    let mut r = Request::new("code");
    r.proposal = "end_reviewer.enabled=false\nsecurity='low'\ntier='advanced'"
        .parse()
        .unwrap();
    let a = resolve(
        r,
        [Some("[plot.code.limits]\nproposals=true"), None],
        |_| true,
    )
    .unwrap();
    assert!(a.proposal_dropped);
    assert_eq!(a.end_review, "independent");
    assert_eq!(a.profile.security, "normal");
}
#[test]
fn plot_owner_can_disable_and_overrides_are_ordered() {
    let mut r = Request::new("code");
    r.order = "security='normal'".parse().unwrap();
    r.proposal = "security='high'".parse().unwrap();
    let a=resolve(r,[Some("[plot.code]\nprofile='local'\nlimits.proposals=true\n[profile.local]\nsecurity='low'\nend_reviewer.enabled=false"), Some("[profile.local]\nspeed='high'")],|t|t=="codex").unwrap();
    assert!(!a.proposal_dropped);
    assert_eq!(a.sources["security"], "order");
    assert_eq!(a.sources["speed"], "host");
    assert_eq!(a.end_review, "disabled");
}
