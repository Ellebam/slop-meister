use super::*;

fn jira_profile() -> Value {
    json!({
        "action": "jira-read",
        "origin": "https://example.invalid",
        "expected_user": "reader",
        "backlog_jql": "project = DEMO ORDER BY key ASC"
    })
}

fn fields_fixture() -> Value {
    json!([
        {"id": "customfield_10010", "schema": {"custom": SPRINT_SCHEMA}},
        {"id": "customfield_10011", "schema": {"custom": EPIC_SCHEMA}},
        {"id": "customfield_10012", "schema": {"custom": RANK_SCHEMA}},
        {"id": "customfield_10013", "schema": {"custom": PARENT_LINK_SCHEMA}}
    ])
}

fn run_jira(args: &[&str], fields: Value) -> (Value, Vec<String>) {
    let data = jira_profile();
    let owned = args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let mut paths = Vec::new();
    let reply = fetch(&data, &owned, |p| {
        paths.push(p.to_owned());
        if p == "rest/api/2/myself" {
            return Ok(json!({"name": "reader"}));
        }
        if p == "rest/api/2/field" {
            return Ok(fields.clone());
        }
        if p == "rest/agile/1.0/board/42/configuration" {
            return Ok(json!({"filter": {"id": "777"}}));
        }
        if p == "rest/api/2/issue/DEMO-1" {
            return Ok(json!({
                "key": "DEMO-1",
                "fields": {
                    "parent": {"key": "DEMO-99"},
                    "customfield_10011": "DEMO-100",
                    "customfield_10013": {"data": {"key": "DEMO-101"}},
                    "issuelinks": [
                        {"type": {"inward": "is blocked by", "outward": "blocks"}, "inwardIssue": {"key": "DEMO-2"}}
                    ]
                }
            }));
        }
        if p.starts_with("rest/api/2/search") {
            if p.contains("key%20in%20%28DEMO-2%29") {
                return Ok(json!({"issues": [{"key": "DEMO-2", "fields": {}}], "total": 1}));
            }
            if p.contains("key%20in%20%28DEMO-100%2CDEMO-101%2CDEMO-99%29") {
                return Ok(json!({"issues": [{"key": "DEMO-99", "fields": {}}], "total": 1}));
            }
            if p.contains("key%20in%20%28DEMO-99%29") {
                return Ok(json!({"issues": [{"key": "DEMO-99", "fields": {}}], "total": 1}));
            }
            if p.contains("key%20in%20%28DEMO-100%2CDEMO-101%2CDEMO-2%2CDEMO-3%2CDEMO-99%29") {
                return Ok(json!({"issues": [{"key": "DEMO-2", "fields": {}}], "total": 1}));
            }
            return Ok(json!({"issues": [{"key": "DEMO-3", "fields": {}}], "total": 1}));
        }
        if p.starts_with("rest/api/2/project") {
            return Ok(json!([{"key": "DEMO"}]));
        }
        if p.starts_with("rest/agile/1.0/board") {
            return Ok(json!({"values": [{"id": 42}]}));
        }
        if p.starts_with("rest/api/2/mypermissions") {
            return Ok(json!({"permissions": {}}));
        }
        panic!("unexpected path: {p}");
    })
    .unwrap();
    (reply, paths)
}

#[test]
fn every_documented_jira_read_option_is_accepted() {
    let cases: &[(&[&str], &str)] = &[
        (&["--backlog"], "maxResults=25"),
        (
            &["--backlog", "--start", "25", "--limit", "100"],
            "startAt=25&maxResults=100",
        ),
        (&["--issue", "DEMO-1"], "rest/api/2/issue/DEMO-1"),
        (&["--issue", "DEMO-1", "--related"], "key%20in%20%28"),
        (
            &["--issue", "DEMO-1", "--related", "links"],
            "key%20in%20%28DEMO-2%29",
        ),
        (&["--issue", "DEMO-1", "--related", "parent"], "DEMO-99"),
        (
            &["--issue", "DEMO-1", "--related", "children"],
            "parent%20%3D%20%22DEMO-1%22",
        ),
        (
            &["--issues", "DEMO-1,DEMO-2"],
            "key%20in%20%28DEMO-1%2CDEMO-2%29",
        ),
        (&["--find", "--text", "crash"], "text%20~%20%22crash%22"),
        (
            &["--find", "--summary", "login"],
            "summary%20~%20%22login%22",
        ),
        (
            &["--find", "--project", "DEMO"],
            "project%20%3D%20%22DEMO%22",
        ),
        (
            &["--find", "--component", "api"],
            "component%20%3D%20%22api%22",
        ),
        (
            &["--find", "--label", "urgent"],
            "labels%20%3D%20%22urgent%22",
        ),
        (
            &["--find", "--status-category", "todo"],
            "statusCategory%20%3D%202",
        ),
        (
            &["--find", "--status-category", "in-progress"],
            "statusCategory%20%3D%204",
        ),
        (
            &["--find", "--status-category", "done"],
            "statusCategory%20%3D%203",
        ),
        (
            &["--find", "--assignee", "me"],
            "assignee%20%3D%20currentUser%28%29",
        ),
        (&["--find", "--assignee", "none"], "assignee%20is%20EMPTY"),
        (
            &["--find", "--assignee", "alice"],
            "assignee%20%3D%20%22alice%22",
        ),
        (
            &["--find", "--sprint", "open"],
            "cf%5B10010%5D%20in%20openSprints%28%29",
        ),
        (&["--find", "--sprint", "15"], "cf%5B10010%5D%20%3D%2015"),
        (
            &["--find", "--epic", "DEMO-10"],
            "cf%5B10011%5D%20%3D%20%22DEMO-10%22",
        ),
        (
            &["--find", "--parent", "DEMO-10"],
            "parent%20%3D%20%22DEMO-10%22",
        ),
        (&["--find", "--board", "42"], "filter%20%3D%20777"),
        (&["--find", "--filter", "99"], "filter%20%3D%2099"),
        (
            &["--find", "--keys", "DEMO-1,DEMO-2"],
            "key%20in%20%28DEMO-1%2CDEMO-2%29",
        ),
        (
            &["--find", "--linked-to", "DEMO-1"],
            "issue%20in%20linkedIssues%28%22DEMO-1%22%29",
        ),
        (
            &["--find", "--project", "DEMO", "--order", "updated"],
            "ORDER%20BY%20updated%20DESC%2C%20key%20DESC",
        ),
        (
            &["--find", "--project", "DEMO", "--order", "created"],
            "ORDER%20BY%20created%20DESC%2C%20key%20DESC",
        ),
        (
            &["--find", "--project", "DEMO", "--order", "priority"],
            "ORDER%20BY%20priority%20DESC%2C%20key%20DESC",
        ),
        (
            &["--find", "--project", "DEMO", "--order", "rank"],
            "ORDER%20BY%20cf%5B10012%5D%20ASC",
        ),
        (
            &["--find", "--project", "DEMO", "--order", "key"],
            "ORDER%20BY%20key%20ASC",
        ),
        (
            &[
                "--find",
                "--project",
                "DEMO",
                "--start",
                "0",
                "--limit",
                "100",
            ],
            "startAt=0&maxResults=100",
        ),
        (
            &["--projects", "--start", "0", "--limit", "50"],
            "rest/api/2/project?startAt=0&maxResults=50",
        ),
        (
            &["--boards", "--project", "DEMO", "--name", "Main"],
            "projectKeyOrId=DEMO&name=Main",
        ),
        (
            &["--sprints", "42", "--state", "active"],
            "rest/agile/1.0/board/42/sprint?state=active",
        ),
        (
            &["--permissions", "DEMO"],
            "rest/api/2/mypermissions?projectKey=DEMO",
        ),
    ];
    for (args, needle) in cases {
        let (reply, paths) = run_jira(args, fields_fixture());
        assert_eq!(reply["result"], "JIRA_CONTEXT_PASS", "args={args:?}");
        assert!(
            paths.iter().any(|p| p.contains(needle)),
            "args={args:?} paths={paths:?} missing {needle}"
        );
    }
}

#[test]
fn wrong_or_incomplete_jira_options_refuse() {
    let data = jira_profile();
    for bad in [
        &["--bogus"][..],
        &["--issue", "DEMO-1", "--bogus"],
        &["--issue", "DEMO-1", "--related", "unknown"],
        &["--issue", "DEMO-1", "--related", "links,links"],
        &[
            "--issue",
            "DEMO-1",
            "--related",
            "links",
            "--related",
            "parent",
        ],
        &["--backlog", "--limit", "0"],
        &["--backlog", "--limit", "101"],
        &["--find"],
        &["--find", "--order", "updated"],
        &["--find", "--status-category", "bogus"],
        &["--find", "--order", "bogus"],
        &["--find", "--epic", "not-a-key"],
        &["--find", "--parent", "not-a-key"],
        &["--find", "--linked-to", "not-a-key"],
        &["--find", "--board", "abc"],
        &["--find", "--filter", "0"],
        &["--find", "--sprint", "closed"],
    ] {
        let args = bad.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            path(&data, &args),
            Err(INVALID),
            "expected refusal for {bad:?}"
        );
    }
    let mut no_backlog = jira_profile();
    no_backlog.as_object_mut().unwrap().remove("backlog_jql");
    let err = path(&no_backlog, &["--backlog".into()]).unwrap_err();
    assert!(
        err.starts_with("CONFIG_INVALID:") && err.contains("backlog_jql"),
        "{err}"
    );
}

#[test]
fn hostile_jira_responses_and_unresolved_selectors_are_bounded() {
    let data = jira_profile();
    // Hostile customfield id does not resolve -> SELECTOR_UNAVAILABLE on --find.
    let hostile_fields = json!([
        {"id": "customfield_10010 OR 1=1", "schema": {"custom": SPRINT_SCHEMA}},
        {"id": "customfield_10012", "schema": {"custom": RANK_SCHEMA}},
        {"id": "customfield_10013", "schema": {"custom": RANK_SCHEMA}}
    ]);
    for args in [
        &["--find", "--sprint", "open"][..],
        &["--find", "--project", "DEMO", "--order", "rank"],
    ] {
        let owned = args.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let err = fetch(&data, &owned, |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/api/2/field" => Ok(hostile_fields.clone()),
            _ => panic!("unexpected {p}"),
        })
        .unwrap_err();
        assert_eq!(err, SELECTOR);
    }

    // Hostile board filter id -> SELECTOR_UNAVAILABLE.
    let err = fetch(
        &data,
        &["--find".into(), "--board".into(), "42".into()],
        |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/agile/1.0/board/42/configuration" => Ok(json!({"filter": {"id": "1 OR 1=1"}})),
            _ => panic!("unexpected {p}"),
        },
    )
    .unwrap_err();
    assert_eq!(err, SELECTOR);

    // Hostile neighbor key in issuelinks -> RESPONSE_INVALID.
    let err = fetch(
        &data,
        &[
            "--issue".into(),
            "DEMO-1".into(),
            "--related".into(),
            "links".into(),
        ],
        |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/api/2/issue/DEMO-1" => Ok(json!({
                "key": "DEMO-1",
                "fields": {"issuelinks": [{"inwardIssue": {"key": "../EVIL-1"}}]}
            })),
            _ => panic!("unexpected {p}"),
        },
    )
    .unwrap_err();
    assert_eq!(err, RESPONSE);

    // Unresolved Epic Link / Parent Link in --related lists them under not_searched.
    let (reply, _) = run_jira(&["--issue", "DEMO-1", "--related", "parent"], json!([]));
    assert_eq!(
        reply["related"]["not_searched"],
        json!(["epic", "parent link"])
    );

    // More than 50 neighbors -> RELATED_LIMIT.
    let many_links = (1..=51)
        .map(|i| json!({"inwardIssue": {"key": format!("DEMO-{i}")}}))
        .collect::<Vec<_>>();
    let err = fetch(
        &data,
        &[
            "--issue".into(),
            "DEMO-999".into(),
            "--related".into(),
            "links".into(),
        ],
        |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/api/2/issue/DEMO-999" => Ok(json!({
                "key": "DEMO-999",
                "fields": {"issuelinks": many_links}
            })),
            _ => panic!("unexpected {p}"),
        },
    )
    .unwrap_err();
    assert_eq!(err, RELATED_LIMIT);

    // Omitted issuelinks and omitted custom fields are recorded under not_searched.
    let omitted = fetch(
        &data,
        &[
            "--issue".into(),
            "DEMO-1".into(),
            "--related".into(),
            "links,parent".into(),
        ],
        |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/api/2/field" => Ok(fields_fixture()),
            "rest/api/2/issue/DEMO-1" => Ok(json!({"key": "DEMO-1", "fields": {}})),
            _ => panic!("unexpected {p}"),
        },
    )
    .unwrap();
    assert_eq!(
        omitted["related"]["not_searched"],
        json!(["links", "epic", "parent link"])
    );

    // Oversized or mismatched neighbor batch and partial child pages return RESPONSE_INVALID.
    let oversized_batch = (1..=51)
        .map(|i| json!({"key": format!("DEMO-{i}"), "fields": {}}))
        .collect::<Vec<_>>();
    for batch_resp in [
        json!({"issues": oversized_batch}),
        json!({"issues": [{"key": "DEMO-999", "fields": {}}], "total": 1}),
        json!({"issues": [{"key": "DEMO-2", "fields": {}}, {"key": "DEMO-2", "fields": {}}], "total": 2}),
    ] {
        let err = fetch(
            &data,
            &[
                "--issue".into(),
                "DEMO-1".into(),
                "--related".into(),
                "links".into(),
            ],
            |p| {
                if p == "rest/api/2/myself" {
                    Ok(json!({"name": "reader"}))
                } else if p == "rest/api/2/issue/DEMO-1" {
                    Ok(json!({
                        "key": "DEMO-1",
                        "fields": {"issuelinks": [{"inwardIssue": {"key": "DEMO-2"}}]}
                    }))
                } else {
                    Ok(batch_resp.clone())
                }
            },
        )
        .unwrap_err();
        assert_eq!(err, RESPONSE);
    }

    // Contradictory child search total (total: 2, 1 issue returned) -> RESPONSE_INVALID.
    let err = fetch(
        &data,
        &[
            "--issue".into(),
            "DEMO-1".into(),
            "--related".into(),
            "children".into(),
        ],
        |p| match p {
            "rest/api/2/myself" => Ok(json!({"name": "reader"})),
            "rest/api/2/field" => Ok(json!([])),
            "rest/api/2/issue/DEMO-1" => Ok(json!({"key": "DEMO-1", "fields": {}})),
            _ => Ok(json!({"issues": [{"key": "DEMO-2"}], "total": 2})),
        },
    )
    .unwrap_err();
    assert_eq!(err, RESPONSE);
}

fn asc(mode: &str, page: Value) -> Result<Value> {
    let data = json!({"action":"asc-read","app_id":"3"});
    fetch(&data, &[mode.into()], |path| {
        Ok(if path == "v1/apps/3" {
            json!({"data":{"id":"3"}})
        } else {
            page.clone()
        })
    })
}

#[test]
fn asc_items_carry_their_related_resources_or_say_so() {
    let link = |kind: &str, id: &str| json!({"data":{"type":kind,"id":id}});
    let reply = asc(
        "--feedback",
        json!({
            "data": [
                {"id":"f1","relationships":{"build":link("builds","b1"),"tester":link("betaTesters","t1")}},
                {"id":"f2","relationships":{"build":link("builds","gone"),"tester":{"data":null}}},
                {"id":"f3","relationships":null}
            ],
            "included": [
                {"type":"builds","id":"b1","attributes":{"version":"42"}},
                {"type":"betaTesters","id":"t1","attributes":{"firstName":"Test"}}
            ],
            "links": {"next":"https://example.invalid/next"}
        }),
    )
    .unwrap();
    assert_eq!(reply["has_more"], true);
    let related = |n: usize| reply["data"]["data"][n]["related"].clone();
    assert_eq!(
        related(0),
        json!({"build":{"id":"b1","version":"42"},"tester":{"id":"t1","firstName":"Test"}})
    );
    assert_eq!(related(1), json!({"build":"unavailable","tester":null}));
    assert_eq!(
        related(2),
        json!({"build":"unavailable","tester":"unavailable"})
    );

    // A build has several "What to Test" texts.
    let reply = asc(
        "--builds",
        json!({
            "data": [{"id":"b1","relationships":{"betaBuildLocalizations":{"data":[{"type":"l","id":"1"},{"type":"l","id":"2"}]}}}],
            "included": [{"type":"l","id":"1","attributes":{"whatsNew":"Try the list"}}]
        }),
    )
    .unwrap();
    assert_eq!(reply["has_more"], false);
    assert_eq!(
        reply["data"]["data"][0]["related"],
        json!({
            "preReleaseVersion":"unavailable",
            "buildBetaDetail":"unavailable",
            "betaBuildLocalizations":[{"id":"1","whatsNew":"Try the list"},"unavailable"]
        })
    );
    for bad in [
        json!({"data":[],"included":{}}),
        json!({"data":[],"included":[{"id":"1"}]}),
        json!({"data":["x"]}),
    ] {
        assert_eq!(asc("--releases", bad), Err(RESPONSE));
    }
}

#[test]
fn asc_limit_ends_at_fifty() {
    let data = json!({"action":"asc-read","app_id":"3"});
    for mode in ["--builds", "--feedback", "--releases"] {
        let limit = |n: &str| path(&data, &[mode.into(), "--limit".into(), n.into()]);
        assert_eq!(limit("50"), Ok(()));
        assert_eq!(limit("51"), Err(INVALID));
    }
}

#[test]
fn asc_screenshots_are_saved_or_name_their_reason() {
    use std::os::unix::fs::PermissionsExt;
    const HOST: &str = "https://tf-feedback.itunes.apple.com";
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\npixels";
    const JPEG: &[u8] = b"\xff\xd8\xffpixels";
    let dir = tempfile::tempdir().unwrap();
    let ok = |name: &str| format!("{HOST}/{name}?token=private");
    let cases = [
        (ok("late"), "NETWORK_OR_TLS_FAILED"),
        (ok("one.png"), ""),
        (ok("moved"), "HTTP_302"),
        (ok("large"), "RESPONSE_TOO_LARGE"),
        (ok("page.png"), "NOT_AN_IMAGE"),
        (ok("two.png"), ""),
        (
            "https://elsewhere.example.invalid/a.png".into(),
            "HOST_NOT_ALLOWED",
        ),
        (format!("{HOST}.example.invalid/a.png"), "HOST_NOT_ALLOWED"),
        ("https://itunes.apple.com/a.png".into(), "HOST_NOT_ALLOWED"),
        ("https://127.0.0.1/a.png".into(), "HOST_NOT_ALLOWED"),
        (
            "http://tf-feedback.itunes.apple.com/a.png".into(),
            "URL_NOT_ALLOWED",
        ),
        (
            "https://@tf-feedback.itunes.apple.com/a.png".into(),
            "URL_NOT_ALLOWED",
        ),
        (
            format!("{HOST}@elsewhere.example.invalid/a.png"),
            "URL_NOT_ALLOWED",
        ),
        (format!("{HOST}:443/a.png"), "URL_NOT_ALLOWED"),
        (format!("{HOST}?/a.png"), "URL_NOT_ALLOWED"),
        (format!("{HOST}/a\"\nheader = \"x"), "URL_NOT_ALLOWED"),
        (format!("{HOST}/a\\"), "URL_NOT_ALLOWED"),
        (format!("{HOST}/{}", "a".repeat(4097)), "URL_NOT_ALLOWED"),
        (String::new(), "URL_NOT_ALLOWED"),
        (ok("one.png"), "OUTPUT_FILE_UNSAFE"),
    ];
    // The last image meets a file that is already there.
    std::fs::write(dir.path().join("feedback-02-20.png"), "foreign").unwrap();
    let shots = cases
        .iter()
        .map(|(url, _)| json!({"url":url,"width":1,"height":2}))
        .collect::<Vec<_>>();
    let mut doc =
        json!({"data":[{"attributes":{"screenshots":null}},{"attributes":{"screenshots":shots}}]});
    let mut asked = 0;
    save_screenshots(&mut doc, dir.path(), |url, limit| {
        asked += 1;
        assert_eq!(limit, 8 * 1024 * 1024);
        let name = url.strip_prefix(HOST).unwrap().split('?').next().unwrap();
        match name {
            "/one.png" => (PNG.into(), Ok(200)),
            // The type comes from the content, not from the name.
            "/two.png" => (JPEG.into(), Ok(200)),
            "/page.png" => (b"<html>".into(), Ok(200)),
            "/moved" => (vec![], Ok(302)),
            "/large" => (vec![0; 10], Err("RESPONSE_TOO_LARGE")),
            "/late" => (vec![], Err("NETWORK_OR_TLS_FAILED")),
            _ => panic!("asked for {url}"),
        }
    })
    .unwrap();
    assert_eq!(asked, 7);
    let shots = &doc["data"][1]["attributes"]["screenshots"];
    for (i, (url, reason)) in cases.iter().enumerate() {
        let shot = &shots[i];
        assert_eq!(shot["saved"], reason.is_empty(), "{url}");
        assert_eq!(
            shot["reason"].as_str().unwrap_or_default(),
            *reason,
            "{url}"
        );
        assert!(shot.get("url").is_none() && shot["width"] == 1 && shot["height"] == 2);
        assert_eq!(shot["host"].is_string(), *reason == "HOST_NOT_ALLOWED");
    }
    assert_eq!(shots[6]["host"], "elsewhere.example.invalid");
    for (i, name, content) in [
        (1, "feedback-02-2.png", PNG),
        (5, "feedback-02-6.jpg", JPEG),
    ] {
        let path = dir.path().join(name);
        assert_eq!(shots[i]["path"], path.to_str().unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), content);
        assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
    }
    let foreign = std::fs::read(dir.path().join("feedback-02-20.png")).unwrap();
    assert_eq!(foreign, b"foreign");
    assert_eq!(dir.path().read_dir().unwrap().count(), 3);
}

#[test]
fn asc_read_limit_counts_refused_images() {
    const MIB: usize = 1024 * 1024;
    let shot = json!({"url":"https://tf-feedback.itunes.apple.com/a"});
    let mut doc = json!({"data":[{"attributes":{"screenshots":vec![shot; 11]}}]});
    let mut limits = vec![];
    let dir = tempfile::tempdir().unwrap();
    save_screenshots(&mut doc, dir.path(), |_, limit| {
        limits.push(limit);
        (
            vec![0; limit.min(7 * MIB)],
            Err(if limit == 8 * MIB {
                "NETWORK_OR_TLS_FAILED"
            } else {
                "RESPONSE_TOO_LARGE"
            }),
        )
    })
    .unwrap();
    assert_eq!(limits, [vec![8 * MIB; 9], vec![MIB]].concat());
    let reason = |i: usize| doc["data"][0]["attributes"]["screenshots"][i]["reason"].clone();
    assert_eq!(reason(8), "NETWORK_OR_TLS_FAILED");
    assert_eq!(
        (reason(9), reason(10)),
        (json!("READ_LIMIT"), json!("READ_LIMIT"))
    );
}
