use super::*;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::ExitStatusExt;
use std::process::Stdio;

#[test]
fn account_resume_only_stops_the_unconfigured_parent() {
    let w = World::new();
    let ws = w.home.join("demo");
    let config = ws.join(".slopmeister-config");
    private_dir(&config);
    save(
        &config.join("state.json"),
        &json!({"task":"demo","worktree":ws,"manager_run":"bot:Demo"}),
    )
    .unwrap();
    // `account status` sees every client of the user, also those of a second run on this host.
    let session: &str = &format!("00000000-0000-4000-8000-{:012}", std::process::id());
    let file = identity(&ws, "claude", session);
    let stopped = file.with_extension("stopped");
    let calls = w.home.join("calls");
    let client = w.home.join("claude");
    // Process inspection needs the same native name and arguments on both platforms.
    let src = w.home.join("client.c");
    fs::write(
        &src,
        r#"
#include <stdlib.h>
#include <unistd.h>
#include <sys/wait.h>
int main(void) {
    char c;
    write(1, "ready\n", 6);
    if (read(0, &c, 1) != 1) return 1;
    pid_t pid = fork();
    if (pid == 0) {
        execl(getenv("TEST_SLOP"), "slop", "account", "stop", (char *)0);
        _exit(2);
    }
    int status;
    return pid < 0 || waitpid(pid, &status, 0) != pid || status != 0;
}
"#,
    )
    .unwrap();
    assert!(
        w.command("cc")
            .arg(src)
            .arg("-o")
            .arg(&client)
            .status()
            .unwrap()
            .success()
    );
    let status = || result(w.slop(&["account", "status"]).current_dir(&ws), 0)["sessions"].clone();
    let bin = w.home.join("counted");
    fs::create_dir_all(&bin).unwrap();
    let reads = w.home.join("reads");
    let old = std::env::var("PATH").unwrap();
    for tool in ["ps", "lsof"] {
        let text = format!(
            "#!/bin/sh\necho \"{tool} $*\" >> '{}'\nPATH='{old}:/usr/sbin' exec {tool} \"$@\"\n",
            reads.display()
        );
        write_file(&bin.join(tool), text, 0o700);
    }
    let path = format!("{}:{old}", bin.display());
    let expected = |state: &str| json!([{"workspace":ws,"launchConfiguration":state}]);
    for settings in [true, false] {
        let mut cmd = w.command(client.to_str().unwrap());
        cmd.current_dir(&ws)
            .env("CLAUDE_PROJECT_DIR", &ws)
            .env("TEST_SLOP", SLOP)
            .env("ORCA_TERMINAL_HANDLE", "term_demo")
            .args(["--resume", session]);
        if settings {
            cmd.arg("--settings")
                .arg(ws.join(".claude/access-settings.json"));
        }
        let mut parent = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = String::new();
        BufReader::new(parent.stdout.as_mut().unwrap())
            .read_line(&mut ready)
            .unwrap();
        assert_eq!(ready, "ready\n");
        assert_eq!(
            status(),
            expected(if settings {
                "healthy"
            } else {
                "needs-redispatch"
            })
        );
        let trees = json!({"truncated":false,"worktrees":[{"path":ws,"agents":[
            {"agentType":"claude","hasLivePty":true,"state":"working"}]}]});
        let mut cmd = w.slop(&["worker", "status"]);
        let shown = result(
            cmd.env("PATH", &path)
                .env("TEST_WORKERS", trees.to_string()),
            0,
        );
        assert_eq!(
            shown["workers"][0]["launchConfiguration"],
            status()[0]["launchConfiguration"]
        );
        // One status call reads the process list once and all signatures together.
        let reads = fs::read_to_string(&reads).unwrap();
        assert_eq!(reads.matches("lsof ").count(), 1, "{reads}");
        let alone = format!("-p {} -o stat=", parent.id());
        assert!(!reads.contains(&alone), "{reads}");
        fs::remove_file(w.home.join("reads")).unwrap();
        // The stop below must be the first to call Orca.
        fs::remove_file(&calls).unwrap();
        let payload =
            json!({"hook_event_name":"SessionStart","source":"resume","session_id":session});
        write!(parent.stdin.take().unwrap(), "!{payload}").unwrap();
        let out = parent.wait_with_output().unwrap();
        assert!(out.stdout.is_empty() && out.stderr.is_empty(), "{out:?}");
        if settings {
            assert!(out.status.success());
            assert!(!calls.exists() && !stopped.exists());
        } else {
            assert_eq!(out.status.signal(), Some(15));
        }
    }
    assert_eq!(status(), expected("needs-redispatch"));
    let stop = load::<Value>(&stopped).unwrap();
    assert_eq!(
        (&stop["session_id"], &stop["terminal"]),
        (&json!(session), &json!("term_demo"))
    );
    assert_eq!(
        fs::metadata(stopped).unwrap().permissions().mode() & 0o077,
        0
    );
    let sent = fs::read_to_string(calls).unwrap();
    assert_eq!(sent.matches("orchestration send").count(), 1);
    assert!(
        sent.contains("Account resume stopped")
            && sent.contains("bot:Demo")
            && sent.contains(session)
    );
    identity(&ws, "claude", "00000000-0000-4000-8000-000000000002");
    assert_eq!(status(), json!([]));
}
