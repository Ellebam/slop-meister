use super::*;

#[test]
fn interrupted_takeover_competition_and_return() {
    let mut old = Roster::default();
    let mut next = Roster::default();
    let mut third = Roster::default();
    let change = Transfer {
        plot: "demo".into(),
        from: "alpha".into(),
        to: "beta".into(),
        manager: "bot:Helper".into(),
        generation: 1,
        returning: false,
    };
    let outsider = Transfer {
        to: "gamma".into(),
        ..change.clone()
    };
    assert!(old.hold(&change, "alpha", "alpha").is_err());
    old.drain("a".repeat(64));
    assert!(!old.allows("demo", "alpha", None, false));
    assert!(old.hold(&change, "alpha", "alpha").is_ok());
    assert!(old.hold(&outsider, "alpha", "alpha").is_err());
    assert!(!old.allows("demo", "alpha", None, false));
    assert!(next.hold(&change, "alpha", "beta").is_ok());
    assert!(!next.allows("demo", "beta", Some("bot:Helper"), false));
    third.hold(&change, "alpha", "gamma").unwrap();
    assert!(third.hold(&outsider, "alpha", "gamma").is_err());
    assert!(
        next.commit(&change, &["alpha", "beta", "gamma"], &["alpha", "beta"])
            .is_err()
    );
    assert!(!next.allows("demo", "beta", None, false));
    next.commit(
        &change,
        &["alpha", "beta", "gamma"],
        &["alpha", "beta", "gamma"],
    )
    .unwrap();
    assert!(next.allows("demo", "beta", Some("bot:Helper"), false));
    assert!(!next.allows("demo", "beta", Some("bot:Other"), false));
    assert!(!third.allows("demo", "gamma", None, false));
    assert!(!old.allows("demo", "alpha", None, false));
    let back = Transfer {
        from: "beta".into(),
        to: "alpha".into(),
        generation: 2,
        returning: true,
        manager: "bot:Home".into(),
        ..change.clone()
    };
    assert!(next.hold(&back, "alpha", "beta").is_err());
    next.drain("b".repeat(64));
    for (node, name) in [
        (&mut next, "beta"),
        (&mut old, "alpha"),
        (&mut third, "gamma"),
    ] {
        node.hold(&back, "alpha", name).unwrap();
        assert!(!node.allows("demo", name, None, false));
    }
    assert!(next.awaiting_return(&back, "beta"));
    assert!(!old.returned(&back));
    assert!(!old.allows("other", "alpha", None, false));
    next.drain("b".repeat(64));
    assert!(!next.awaiting_return(&back, "beta"));
    old.commit(
        &back,
        &["alpha", "beta", "gamma"],
        &["alpha", "beta", "gamma"],
    )
    .unwrap();
    assert!(old.allows("demo", "alpha", Some("bot:Home"), false));
    assert!(old.allows("other", "alpha", None, false));
    assert!(!next.allows("demo", "beta", Some("bot:Helper"), false));
    assert!(old.hold(&change, "alpha", "alpha").is_err());

    // Completing a different plot cannot count a fenced generation as active.
    old.drain("a".repeat(64));
    let other = Transfer {
        plot: "other".into(),
        ..back.clone()
    };
    old.plots.insert(other.plot.clone(), other.clone());
    old.commit(&other, &["alpha", "beta"], &["alpha", "beta"])
        .unwrap();
    assert!(old.drained.is_some());
    assert!(!old.allows("unrelated", "alpha", None, false));
}

#[test]
fn competing_local_commits_and_a_drained_successor_cannot_replay() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().canonicalize().unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    let barrier = std::sync::Barrier::new(2);
    let winners = std::thread::scope(|scope| {
        let workers = ["beta", "gamma"].map(|to| {
            let dir = &dir;
            let barrier = &barrier;
            scope.spawn(move || {
                let change = Transfer {
                    plot: "demo".into(),
                    from: "alpha".into(),
                    to: to.into(),
                    manager: "bot:Helper".into(),
                    generation: 1,
                    returning: false,
                };
                barrier.wait();
                let Ok(_lock) = lock(dir) else { return false };
                let mut r = read(dir).unwrap();
                if r.hold(&change, "alpha", "worker").is_err() {
                    return false;
                }
                write(dir, &r).unwrap();
                true
            })
        });
        workers
            .into_iter()
            .map(|t| t.join().unwrap())
            .filter(|v| *v)
            .count()
    });
    assert_eq!(winners, 1);
    let mut r = read(&dir).unwrap();
    let t = r.plots["demo"].clone();
    assert!(r.active.is_empty());
    let hosts = ["worker", "alpha", "beta", "gamma"];
    r.commit(&t, &hosts, &hosts).unwrap();
    r.drain("a".repeat(64));
    write(&dir, &r).unwrap();
    let mut restored = read(&dir).unwrap();
    assert!(restored.commit(&t, &hosts, &hosts).is_err());
}
