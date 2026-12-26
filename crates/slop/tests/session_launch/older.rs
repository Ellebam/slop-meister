#[path = "../install/binary.rs"]
mod binary;

use super::*;

const TOOL: [&str; 4] = ["--tool", "codex", "--model", "fixture-model"];

fn bots(overlay: &Path, skill: &str) {
    put(
        overlay.join("bots.toml"),
        format!(
            "version = 1\nglobal = \"rules.md\"\nshared = \"rules.md\"\n[[bots]]\nname = \"Example\"\nhost = \"sample\"\n\
             role = \"plot\"\nplots = [\"slopmeister\"]\nskills = [\"{skill}\"]\ntool = \"codex\"\nmodel = \"default\"\njob = \"rules.md\"\n"
        ),
    );
}

/// The saved program of the worker, as the automatic restart runs it.
fn restart(t: &World, release: &str) -> Value {
    let exe = t.home.join(".local/share/slop/releases").join(release);
    let name = t.ws.file_name().unwrap().to_str().unwrap();
    let mut cmd = t.cmd(&t.home, path(&exe.join("slop")));
    cmd.args(["--json", "launch", path(&t.repo), "slopmeister", name]);
    cmd.args(["--confirm-timeout", "3", "--redispatch"])
        .args(TOOL);
    let out = run_with_input(&mut cmd, t.kickoff);
    serde_json::from_slice(&out.stdout).unwrap_or_else(|_| panic!("{out:?}"))
}

#[test]
fn a_worker_of_an_older_version_restarts_with_a_newer_overlay() {
    let t = World::new("slopmeister-older");
    let config = t.home.join(".config/slop");
    let overlay = config.join("overlay");
    put(config.join("host"), "sample");
    put(overlay.join("rules.md"), "Rules");
    bots(&overlay, "launch-agent");
    let started = t.launch(&TOOL);
    assert_eq!(started["result"]["confirmed"], true, "{started}");
    let state = t.config(&t.ws).join("state.json");
    let older = read(&state)["release"].as_str().unwrap().to_owned();

    // An update brings a version with a new skill, and the bot list names it.
    fs::remove_file(t.home.join(".local/share/slop/current")).unwrap();
    let next = release(
        &t.home,
        b"#!/bin/sh\n# next\nexec \"$TEST_SLOP\" \"$@\"\n",
        true,
    );
    assert_ne!(older, next);
    bots(&overlay, "brought-later");
    fs::remove_file(t.state.join("live")).unwrap();
    let again = restart(&t, &older);
    assert_eq!(again["result"]["confirmed"], true, "{again}");
    assert_eq!(read(&state)["release"], json!(older));

    // A later version asks this one the same way. The answer covers each planet, as a restart does.
    let show = ["plots", "show", "slopmeister"];
    t.ok(&t.home, &show);
    let foreign = overlay.join("plots/extra");
    for entry in Path::new(ROOT)
        .join("assets/plots/slopmeister")
        .read_dir()
        .unwrap()
    {
        let file = entry.unwrap().path();
        put(foreign.join(file.file_name().unwrap()), text(&file));
    }
    let planet = PLOT.replace("slopmeister", "extra");
    put(foreign.join("plot.toml"), &planet);
    t.ok(&t.home, &show);
    put(
        foreign.join("plot.toml"),
        format!("{planet}\n[future]\nkey = \"x\"\n"),
    );
    t.error(&t.home, &show, "plots/extra/plot.toml: future: unknown key");
    fs::remove_dir_all(&foreign).unwrap();

    // A bot needs the skill, and no worker may bring a name that leaves its folder.
    let slop = binary::slop(&t._sandbox);
    let out = t.cmd(&t.home, path(&slop)).arg("install").output().unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(
        !out.status.success() && error.contains("bots.toml:9: unknown skill"),
        "{error}"
    );
    bots(&overlay, "../outside");
    fs::remove_file(t.state.join("live")).unwrap();
    let unsafe_name = restart(&t, &older);
    let error = unsafe_name["error"].as_str().unwrap();
    assert!(
        error.contains("bots.toml:9: unknown skill"),
        "{unsafe_name}"
    );
}
