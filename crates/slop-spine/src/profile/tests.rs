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

#[test]
fn opencode_uses_native_default_or_provider_model_only_as_worker() {
    let run = |settings: &str, available: fn(&str) -> bool| {
        let mut r = Request::new("code");
        r.worker = "opencode";
        r.order = settings.parse().unwrap();
        resolve(r, [None, None], available)
    };
    let default = run("", |_| true).unwrap();
    assert_eq!(default.roles["worker"].tool, "opencode");
    assert_eq!(default.roles["worker"].model, "");
    assert_eq!(default.roles["support"].tool, "claude");
    assert_eq!(default.roles["end_reviewer"].tool, "claude");
    let explicit = run("worker.model='provider/model'", |_| true).unwrap();
    assert_eq!(explicit.roles["worker"].model, "provider/model");
    let mut r = Request::new("code");
    r.worker = "opencode";
    let pinned = resolve(
        r,
        [
            None,
            Some("[profile.default.worker]\nmodel='configured/model'"),
        ],
        |_| true,
    )
    .unwrap();
    assert_eq!(pinned.roles["worker"].model, "configured/model");
    for invalid in [
        "support.tool='opencode'",
        "support.tool='same'",
        "end_reviewer.tool='opencode'",
        "worker.model='model'",
        "worker.model='provider/'",
        "worker.model='-provider/model'",
        "worker.tier='light'",
    ] {
        assert!(run(invalid, |_| true).is_err(), "{invalid}");
    }
    for missing in ["opencode", "claude"] {
        let mut r = Request::new("code");
        r.worker = "opencode";
        assert!(resolve(r, [None, None], |t| t != missing).is_err());
    }
}

#[test]
fn validate_gate_setup() {
    let parse = |kind: &str, setup: &str| {
        let config = format!("[plot.code.{kind}]\ncommand=['test']\ntimeout_s=10\nsetup={setup}");
        resolve(Request::new("code"), [Some(&config), None], |_| true)
    };
    for kind in ["gate", "mutation"] {
        parse(kind, "['node','prepare.js']").unwrap();
        for bad in ["[]", "[' ']", r#"["tool","\u0000"]"#] {
            assert!(parse(kind, bad).unwrap_err().contains("invalid hook"));
        }
    }
    assert!(
        parse("benchmark", "['node']")
            .unwrap_err()
            .contains("benchmark")
    );
}

#[test]
fn shipping_plots_have_a_standard_gate() {
    for plot in ["slopmeister", "example-app"] {
        let settings = resolve(Request::new(plot), [None, None], |_| true).unwrap();
        assert!(settings.gate.is_some(), "missing gate for {plot}");
    }
}
