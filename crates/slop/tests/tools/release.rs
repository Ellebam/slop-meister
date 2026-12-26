//! The three parts of a release with the real scripts, made-up answers of GitHub and a throwaway key.
use serde_json::{Value, json};
use slop_testkit::{Sandbox, write_program};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

const SCRIPTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../.github/scripts");
const MAC: &str = "ikarus-aarch64-apple-darwin";
const LINUX: &str = "ikarus-x86_64-unknown-linux-musl";

struct World {
    _sandbox: Sandbox,
    home: PathBuf,
}

impl World {
    /// A clean checkout at the tag, whose GitHub run is green on Linux and got no Mac.
    fn new() -> Self {
        let sandbox = Sandbox::new(Path::new("/usr/bin/false")).unwrap();
        let home = sandbox.home().canonicalize().unwrap();
        let w = Self {
            _sandbox: sandbox,
            home,
        };
        for dir in [
            "fake",
            "api",
            ".ssh",
            ".local/bin",
            ".local/share/slop",
            "work/.github/scripts",
            "work/crates/slop-setup/src/update",
            "work/docs",
        ] {
            fs::create_dir_all(w.home.join(dir)).unwrap();
        }
        w.put(".ssh/slopmeister-remote.conf", "Host pair\n");
        for name in ["release", "other"] {
            let out = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "", "-f"])
                .arg(w.home.join(name))
                .output()
                .unwrap();
            assert!(out.status.success());
        }
        w.fakes();
        w.put("work/LICENSE", "test license\n");
        for name in ["release.sh", "sign.sh", "install.sh"] {
            fs::copy(
                Path::new(SCRIPTS).join(name),
                w.home.join("work/.github/scripts").join(name),
            )
            .unwrap();
        }
        // Stands in for the tests and the build. The hook is one wrong case.
        w.put(
            "work/.github/scripts/mac-job.sh",
            r#"set -e
printf '%s\n' "$TARGET $GIT_CONFIG_GLOBAL $(umask) ${GH_TOKEN-none} ${OP_SERVICE_ACCOUNT_TOKEN-none} ${SSH_AUTH_SOCK-none} ${GH_HOST-none}" > "$HOME/ran"
printf '%s\n' "$CARGO_ENCODED_RUSTFLAGS" >> "$HOME/ran"
git rev-parse HEAD >> "$HOME/ran"
version="slop 9.9.9 ($(git rev-parse --short=7 HEAD))"
# The user has the name of the GitHub owner. A public address is no leak.
extra="https://github.com/QuietFox/tool of QuietFox/tool"
[ ! -e "$HOME/job" ] || . "$HOME/job"
printf '#!/bin/sh\necho "%s"\n# %s\n' "$version" "$extra" > "ikarus-$TARGET"
chmod 755 "ikarus-$TARGET"
"#,
        );
        fs::copy(
            w.home.join("release.pub"),
            w.home.join("work/crates/slop-setup/src/update/release.pub"),
        )
        .unwrap();
        w.put(
            "work/docs/releases.md",
            "The source is QuietFox/tool or github.com/QuietFox/tool.\n\n## Upgrading to 9.9.9\n\nNew things.\n\n## Upgrading to 9.9.8\n",
        );
        w.git(&["init", "-q", "-b", "main"]);
        w.git(&["add", "-A"]);
        w.git(&["commit", "-q", "-m", "release"]);
        w.git(&["tag", "v9.9.9"]);
        let sha = w.sha();
        w.answer("", json!({"full_name": "owner/tool"}));
        w.answer("commits_tags_v9.9.9", json!({"sha": sha}));
        w.answer(&format!("compare_{sha}...main"), json!({"status": "ahead"}));
        w.answer(
            "actions_runs_7",
            json!({"event": "push", "head_branch": "v9.9.9", "head_sha": sha, "status": "completed",
                "path": ".github/workflows/slop.yml", "conclusion": "failure"}),
        );
        w.jobs("success", "success");
        w.mac_checks(&["cancelled"]);
        w
    }
    fn fakes(&self) {
        self.program(
            "fake/uname",
            r#"case "$1" in -s) echo Darwin ;; *) echo Darwin arm64 ;; esac"#,
        );
        // Made-up names of the user and the computer.
        self.program(
            "fake/id",
            r#"case "$1" in -F) echo Quiet Fox ;; *) echo quietfox ;; esac"#,
        );
        self.program("fake/hostname", "echo bluelamp");
        self.program("fake/scutil", "echo 'Fox’s Blue Lamp'");
        self.program(
            "fake/gh",
            r#"[ "$GH_HOST" = github.com ] || exit 1
case "$1 $2" in
'config get') cat "$HOME/$3" 2>/dev/null; exit 0 ;;
'run download')
    mkdir -p "$9"
    [ "$3 $6 $7" != "7 --name signed-binaries" ] || { cp -P "$HOME/signed"/* "$9"; exit; }
    [ "$3 $6 $7" = "7 --name binary-x86_64-unknown-linux-musl" ] || exit 1
    printf 'slop 9.9.9 (%.7s)\0' "$(git rev-parse HEAD)" > "$9/ikarus-x86_64-unknown-linux-musl"
    [ ! -e "$HOME/linux" ] || cp "$HOME/linux" "$9/ikarus-x86_64-unknown-linux-musl"
    exit ;;
'release create')
    [ ! -e "$HOME/publishing" ] || . "$HOME/publishing"
    echo "publish $*" >> "$HOME/log"; exit ;;
esac
path=$(echo "$2" | cut -d / -f 4-)
file="$HOME/api/$(echo "$path" | cut -d '?' -f 1 | tr / _).json"
[ -e "$file" ] || { echo "no answer for $path" >&2; exit 1; }
# Each line is one page.
pages=1
[ "${5-}" != --paginate ] || pages='$'
if [ "${3-}" = --jq ]; then sed -n "1,${pages}p" "$file" | jq -r "$4"; else cat "$file"; fi"#,
        );
        self.program(
            "fake/ssh",
            r#"cat > "$HOME/sent.tar"; echo 'install linux' >> "$HOME/log""#,
        );
        self.program("fake/cargo", r#"echo "$*" >> "$HOME/log""#);
        self.program("fake/rustc", r#"echo "$HOME/rust""#);
        self.program(
            "fake/op",
            r#"echo sign >> "$HOME/log"
[ "$1 $2 $3" = "run --env-file=signing.env --" ] || exit 1
[ -z "${OP_SERVICE_ACCOUNT_TOKEN-}" ] || exit 1
[ ! -e "$HOME/approval" ] || . "$HOME/approval"
shift 3
SIGNING_KEY=$(cat "$HOME/${KEY:-release}")
export SIGNING_KEY
exec "$@""#,
        );
        // Checks the signature like the installed program, see crates/slop-setup/tests/local.sh.
        self.program(
            ".local/bin/slop",
            r#"[ "$1 $2 $4" = "update --signed --revision" ] || exit 1
echo "slop $(cat "$HOME/release.pub")" > "$HOME/signers"
ssh-keygen -Y verify -q -f "$HOME/signers" -I slop -n "slop-release-aarch64-apple-darwin-$5" -s "$3.sig" < "$3" || exit 1
echo 'install mac' >> "$HOME/log"
ln -sfn "releases/$(shasum -a 256 "$3" | cut -d ' ' -f 1)" "$HOME/.local/share/slop/current""#,
        );
    }
    fn put(&self, file: &str, text: &str) {
        fs::write(self.home.join(file), text).unwrap();
    }
    fn program(&self, file: &str, body: &str) {
        write_program(&self.home.join(file), format!("#!/bin/sh\n{body}\n"), 0o755);
    }
    fn answer(&self, name: &str, value: Value) {
        self.put(&format!("api/{name}.json"), &value.to_string());
    }
    fn jobs(&self, dependencies: &str, build: &str) {
        self.answer(
            "actions_runs_7_jobs",
            json!({"jobs": [{"name": "dependencies", "conclusion": dependencies},
                {"name": "build", "conclusion": build}, {"name": "tests", "conclusion": "failure"}]}),
        );
    }
    fn mac_checks(&self, conclusions: &[&str]) {
        let runs: Vec<_> = conclusions
            .iter()
            .map(|c| json!({"conclusion": c}))
            .collect();
        self.answer(
            &format!("commits_{}_check-runs", self.sha()),
            json!({"check_runs": runs}),
        );
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.test"])
            .args(args)
            .current_dir(self.home.join("work"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }
    fn sha(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }
    fn log(&self) -> String {
        fs::read_to_string(self.home.join("log")).unwrap_or_default()
    }
    fn stage(&self) -> PathBuf {
        self.home.join(".local/state/ikarus/release/v9.9.9")
    }
    /// GitHub built and signed both files in run 7, and every job is green.
    fn signed_by_github(&self) {
        self.run_of_tag("push", "v9.9.9", &self.sha(), "slop.yml", Some("success"));
        fs::create_dir(self.home.join("signed")).unwrap();
        for file in [MAC, LINUX] {
            self.put(&format!("signed/{file}"), file);
            self.sign(file, "release", &self.sha());
            self.put("signed/ikarus", file);
            let archive = format!("{file}.tar.gz");
            let status = Command::new("tar")
                .current_dir(self.home.join("signed"))
                .args(["-czf", &archive, "ikarus"])
                .status()
                .unwrap();
            assert!(status.success());
            self.sign(&archive, "release", &self.sha());
        }
    }
    fn sign(&self, file: &str, key: &str, sha: &str) {
        let target = file.strip_prefix("ikarus-").unwrap();
        let (kind, target) = match target.strip_suffix(".tar.gz") {
            Some(target) => ("archive", target),
            None => ("release", target),
        };
        let _ = fs::remove_file(self.home.join(format!("signed/{file}.sig")));
        let out = Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-f"])
            .arg(self.home.join(key))
            .args(["-n", &format!("slop-{kind}-{target}-{sha}")])
            .arg(self.home.join("signed").join(file))
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out));
    }
    fn run_of_tag(&self, event: &str, tag: &str, sha: &str, file: &str, end: Option<&str>) {
        self.answer(
            "actions_runs_7",
            json!({"event": event, "head_branch": tag, "head_sha": sha,
                "path": format!(".github/workflows/{file}"), "conclusion": end}),
        );
    }
    /// Runs one part in a terminal and types `answer` into it.
    fn part(&self, part: &str, answer: &str, extra: &[(&str, &str)]) -> Output {
        let rest = match part {
            "build" => "v9.9.9 7".to_owned(),
            // "publish 7" takes the files of run 7.
            _ if part.starts_with("publish") => part.replacen("publish", "v9.9.9 pair", 1),
            _ => "v9.9.9".to_owned(),
        };
        let part = part.split(' ').next().unwrap();
        let line = format!("bash .github/scripts/release.sh --{part} {rest}");
        let mut command = Command::new("/usr/bin/script");
        if cfg!(target_os = "macos") {
            // No shell reads the line here, so an empty argument loses its quotes by hand.
            let args = line
                .split(' ')
                .map(|arg| if arg == "''" { "" } else { arg });
            command.args(["-q", "/dev/null"]).args(args);
        } else {
            command.args(["-qec", &line, "/dev/null"]);
        }
        let mut path = vec![self.home.join("fake")];
        path.extend(std::env::split_paths(&std::env::var_os("PATH").unwrap()));
        command
            .current_dir(self.home.join("work"))
            .env("HOME", &self.home)
            .env("TMPDIR", self.home.join("tmp"))
            .env("SHELL", "/bin/sh")
            .env("PATH", std::env::join_paths(path).unwrap())
            .env("GH_TOKEN", "a login")
            .env("GH_HOST", "mirror.example.test")
            .env("OP_SERVICE_ACCOUNT_TOKEN", "a login");
        for name in [
            "SLOPMEISTER_SECRET_BROKER",
            "SLOPMEISTER_SESSION_WORKSPACE",
            "ORCA_TERMINAL_HANDLE",
        ] {
            command.env_remove(name);
        }
        command.envs(extra.iter().copied());
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A part that stops early reads no answer. With a closed input `script` then waits two seconds.
        let mut keys = child.stdin.take().unwrap();
        let _ = writeln!(keys, "{answer}");
        let out = child.wait_with_output().unwrap();
        drop(keys);
        out
    }
    /// The owner signs. A launched worker does the rest.
    fn usual(&self, part: &str) -> Output {
        let worker = [
            ("SLOPMEISTER_SECRET_BROKER", "1"),
            ("SLOPMEISTER_SESSION_WORKSPACE", "/work"),
            ("ORCA_TERMINAL_HANDLE", "term"),
        ];
        self.part(part, "sign", if part == "sign" { &[] } else { &worker })
    }
    fn passes(&self, part: &str) {
        let out = self.usual(part);
        assert!(out.status.success(), "{part}: {}", text(&out));
    }
    fn stops(&self, name: &str, part: &str, reason: &str) {
        let out = self.usual(part);
        assert!(!out.status.success(), "{name}: {}", text(&out));
        assert!(text(&out).contains(reason), "{name}: {}", text(&out));
    }
}

fn text(out: &Output) -> String {
    String::from_utf8_lossy(&[&out.stdout[..], &out.stderr].concat()).into_owned()
}

type Case<'a> = (&'a str, &'a str, &'a dyn Fn(&World));

#[test]
fn a_release_is_built_signed_and_published_in_three_parts() {
    let w = World::new();
    w.put("job", "extra=\"$extra QuietFox/toolQuietFox/tool macos\"\n");
    // A Mac without a fixed name is no leak.
    w.program("fake/hostname", "echo Mac");
    w.passes("build");
    assert_eq!(
        fs::read_to_string(w.home.join("ran")).unwrap(),
        format!(
            "aarch64-apple-darwin /dev/null 0022 none none none none\n--remap-path-prefix={}/rust=/rust\n{}\n",
            w.home.display(),
            w.sha()
        )
    );
    let record = fs::read_to_string(w.stage().join("record")).unwrap();
    assert!(
        record.starts_with(&format!(
            "version 9.9.9\ncommit {}\nmac test passed\n",
            w.sha()
        )) && record.lines().count() == 5,
        "{record}"
    );
    assert_eq!(
        w.log(),
        "",
        "the build asks for no key and installs nothing"
    );
    let out = w.part("sign", "sign", &[]);
    assert!(out.status.success(), "{}", text(&out));
    for line in record.lines() {
        assert!(text(&out).contains(line), "the owner sees {line}");
    }
    assert_eq!(w.log(), "sign\n");
    w.passes("publish");
    let log = w.log();
    let steps: Vec<_> = log
        .lines()
        .map(|l| l.split(' ').take(2).collect::<Vec<_>>().join(" "))
        .collect();
    assert_eq!(
        steps,
        [
            "sign",
            "install linux",
            "install mac",
            "run --locked",
            "publish release"
        ],
        "{log}"
    );
    assert!(log.contains("/install.sh "), "{log}");
    assert!(log.contains("/checksums"), "{log}");
    for file in [MAC, LINUX] {
        assert!(log.contains(&format!("/{file}.sig")), "{log}");
        assert!(log.contains(&format!("/{file}.tar.gz ")), "{log}");
        assert!(log.contains(&format!("/{file}.tar.gz.sig")), "{log}");
    }
    assert_eq!(left_in(&w.home.join("tmp")), [""; 0]);
}

/// What the scripts left behind. An older ssh-agent removes its folder up to 10 seconds after its command.
/// On a Mac with Xcode the system's own tools keep a cache there.
fn left_in(tmp: &Path) -> Vec<String> {
    let end = Instant::now() + Duration::from_secs(15);
    loop {
        let left: Vec<_> = fs::read_dir(tmp)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| !name.starts_with("xcrun_db"))
            .collect();
        if left.is_empty() || Instant::now() > end {
            return left;
        }
        sleep(Duration::from_millis(100));
    }
}

/// The tag names another commit at GitHub from now on.
fn moved() -> String {
    format!(
        "echo '{{\"sha\":\"{}\"}}' > \"$HOME/api/commits_tags_v9.9.9.json\"\n",
        "b".repeat(40)
    )
}

#[test]
fn a_stop_leaves_no_half_build_and_no_hidden_publication() {
    let w = World::new();
    // An error leaves nothing of the folder, a stop leaves all of it.
    w.program("fake/mv", "exit 1");
    w.stops("a folder that cannot be filled", "build", "");
    assert!(!w.stage().exists());
    fs::remove_file(w.home.join("fake/mv")).unwrap();
    w.program(
        "fake/mkdir",
        r#"/bin/mkdir "$@" || exit
case "$*" in "$HOME"*/v9.9.9) kill -TERM "$PPID"; sleep 1 ;; esac"#,
    );
    w.passes("build");
    w.passes("sign");
    w.put("publishing", "kill -TERM \"$PPID\"; sleep 1\n");
    w.passes("publish");
    assert!(w.log().contains("publish release create"), "{}", w.log());
}

#[test]
fn wrong_builds_leave_nothing_to_sign() {
    let cases: [Case; 31] = [
        ("a tag that is not on main", "not on main", &|w| {
            w.answer(
                &format!("compare_{}...main", w.sha()),
                json!({"status": "diverged"}),
            )
        }),
        ("another commit at GitHub", "another commit", &|w| {
            w.answer("commits_tags_v9.9.9", json!({"sha": "b".repeat(40)}))
        }),
        ("a run of another tag", "no build of v9.9.9", &|w| {
            w.answer(
                "actions_runs_7",
                json!({"event": "push", "head_branch": "v9.9.8", "head_sha": w.sha(),
                    "path": ".github/workflows/slop.yml", "conclusion": "success"}),
            )
        }),
        ("a red Linux build", "not both green", &|w| {
            w.jobs("success", "failure")
        }),
        ("a red dependency check", "not both green", &|w| {
            w.jobs("failure", "success")
        }),
        ("a red Mac test at GitHub", "failed on GitHub", &|w| {
            w.mac_checks(&["failure", "cancelled", "success"])
        }),
        (
            "a red Mac test on the second page",
            "failed on GitHub",
            &|w| {
                let file = format!("api/commits_{}_check-runs.json", w.sha());
                let page = |c| json!({"check_runs": [{"conclusion": c}]});
                w.put(
                    &file,
                    &format!("{}\n{}\n", page("success"), page("failure")),
                );
            },
        ),
        ("a hanging Mac test at GitHub", "failed on GitHub", &|w| {
            w.mac_checks(&["timed_out"])
        }),
        (
            "a Linux file of another commit",
            "no build of v9.9.9",
            &|w| w.put("linux", "slop 9.9.9 (0123456)"),
        ),
        ("a longer version", "no build of v9.9.9", &|w| {
            w.put("linux", &format!("slop 19.9.9 ({:.7})", w.sha()))
        }),
        ("a leak in the Linux file", "contains the home path", &|w| {
            w.put(
                "linux",
                &format!("slop 9.9.9 ({:.7})\0at bluelamp", w.sha()),
            )
        }),
        ("a release without notes", "has no notes", &|w| {
            w.put(
                "work/docs/releases.md",
                "## Upgrading to 9.9.8\n\nOld things.\n",
            );
            w.git(&["commit", "-qam", "no notes"]);
            w.git(&["tag", "-f", "v9.9.9"]);
        }),
        ("a changed checkout", "clean checkout", &|w| {
            w.put("work/new", "x")
        }),
        ("a red Mac test", "test is red", &|w| {
            w.put("job", "exit 1\n")
        }),
        ("a missing program", "left no program", &|w| {
            w.put("job", "exit 0\n")
        }),
        ("a build of another commit", "no build of v9.9.9", &|w| {
            w.put("job", "version='slop 9.9.9 (0123456)'\n")
        }),
        ("a home path", "contains the home path", &|w| {
            w.put("job", "extra=$HOME/.cargo/registry\n")
        }),
        ("a user name", "contains the home path", &|w| {
            w.put("job", "extra=/Users/QuietFox/x\n")
        }),
        ("a user name alone", "contains the home path", &|w| {
            w.put("job", "extra=/tmp/QuietFox\n")
        }),
        ("a computer name", "contains the home path", &|w| {
            w.put("job", "extra='on Fox’s Blue Lamp'\n")
        }),
        (
            "a user name at another host",
            "contains the home path",
            &|w| w.put("job", "extra=https://files.example.test/QuietFox/tool\n"),
        ),
        (
            "a user name at a longer host",
            "contains the home path",
            &|w| w.put("job", "extra=files-github.com/QuietFox/tool\n"),
        ),
        ("another address of the GitHub API", "api_host", &|w| {
            w.put("api_host", "api.example.test\n")
        }),
        (
            "a computer name in capitals",
            "contains the home path",
            &|w| {
                w.program("fake/scutil", "echo 'Grüne Lämpe'");
                w.put("job", "extra='on GRüNE LÄMPE'\n")
            },
        ),
        (
            "a computer name with mac in it",
            "contains the home path",
            &|w| {
                w.program("fake/hostname", "echo mac-studio-7");
                w.put("job", "extra='on mac-studio-7'\n")
            },
        ),
        (
            "a user name on a Mac without a name",
            "contains the home path",
            &|w| {
                w.program("fake/hostname", "echo Mac");
                w.put("job", "extra=/tmp/QuietFox\n")
            },
        ),
        ("a computer without any name", "tells no name", &|w| {
            w.program("fake/id", "echo mac");
            w.program("fake/hostname", "echo localhost");
            w.program("fake/scutil", "echo Mac")
        }),
        ("a tag that moves during the test", "another commit", &|w| {
            w.put("job", &moved())
        }),
        ("a second build", "exists", &|w| {
            fs::create_dir_all(w.stage()).unwrap()
        }),
        ("two builds at the same time", "exists", &|w| {
            w.put(
                "job",
                "mkdir -p \"$HOME/.local/state/ikarus/release/v9.9.9\"\n",
            )
        }),
        ("a checkout without the tag", "has no tag", &|w| {
            w.git(&["tag", "-d", "v9.9.9"]);
        }),
    ];
    for (name, reason, change) in cases {
        let w = World::new();
        change(&w);
        w.stops(name, "build", reason);
        assert!(!w.stage().join("record").exists(), "{name}");
        assert_eq!(w.log(), "", "{name}");
    }
}

#[test]
fn a_change_between_the_parts_stops_the_release() {
    let change = |w: &World, file: &str| {
        let file = w.stage().join(file);
        let mut bytes = fs::read(&file).unwrap();
        bytes.push(b'x');
        fs::write(file, bytes).unwrap();
    };
    let cases: [Case; 9] = [
        ("a changed Mac file", "not the tested ones", &|w| {
            change(w, MAC)
        }),
        ("a changed Linux file", "not the tested ones", &|w| {
            change(w, LINUX)
        }),
        ("a link", "is a link", &|w| {
            let file = w.stage().join(MAC);
            fs::rename(&file, w.home.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(w.home.join("elsewhere"), file).unwrap();
        }),
        ("no passed Mac test", "not the tested ones", &|w| {
            let file = w.stage().join("record");
            let record = fs::read_to_string(&file).unwrap();
            fs::write(file, record.replace("mac test passed\n", "")).unwrap();
        }),
        ("no build", "is missing", &|w| {
            fs::remove_dir_all(w.stage()).unwrap()
        }),
        ("a build of another commit", "not the tested ones", &|w| {
            let file = w.stage().join("record");
            let record = fs::read_to_string(&file).unwrap();
            fs::write(file, record.replace(&w.sha(), &"b".repeat(40))).unwrap();
        }),
        ("a hash that fails", "not the tested ones", &|w| {
            let file = w.stage().join("record");
            let record = fs::read_to_string(&file).unwrap();
            let head: Vec<_> = record.lines().take(3).collect();
            fs::write(file, head.join("\n")).unwrap();
            change(w, MAC);
            w.program("fake/shasum", "exit 1");
        }),
        ("a checkout that Git cannot read", "clean checkout", &|w| {
            w.put("work/.git/index", "x")
        }),
        ("a Mac job that turned red", "failed on GitHub", &|w| {
            w.mac_checks(&["failure"])
        }),
    ];
    for (name, reason, change) in cases {
        let w = World::new();
        w.passes("build");
        change(&w);
        w.stops(name, "sign", reason);
        assert_eq!(w.log(), "", "{name} asks for no key");
        let w = World::new();
        w.passes("build");
        w.passes("sign");
        change(&w);
        w.stops(name, "publish", reason);
        assert_eq!(w.log(), "sign\n", "{name} installs nothing");
    }
    for (name, reason, approval) in [
        (
            "a change while the owner approves",
            "not the tested ones",
            format!("echo x >> {MAC}\n"),
        ),
        (
            "a tag that moves while the owner approves",
            "another commit",
            moved(),
        ),
        ("a wrong key", "Nothing is signed", "KEY=other\n".to_owned()),
    ] {
        let w = World::new();
        w.passes("build");
        w.put("approval", &approval);
        w.stops(name, "sign", reason);
        for file in [MAC, LINUX] {
            assert!(!w.stage().join(format!("{file}.sig")).exists(), "{name}");
        }
        w.stops(name, "publish", "");
        assert_eq!(w.log(), "sign\n", "{name} installs nothing");
    }
}

#[test]
fn a_signature_that_is_missing_or_foreign_is_not_published() {
    let w = World::new();
    w.passes("build");
    w.stops("no signature", "publish", "has not signed");
    // The right key signs the same bytes for another commit.
    for file in [MAC, LINUX] {
        let out = Command::new("ssh-keygen")
            .args(["-q", "-Y", "sign", "-f"])
            .arg(w.home.join("release"))
            .arg("-n")
            .arg(format!(
                "slop-release-{}-{}",
                file.strip_prefix("ikarus-").unwrap(),
                "b".repeat(40)
            ))
            .arg(w.stage().join(file))
            .output()
            .unwrap();
        assert!(out.status.success());
    }
    w.stops("another commit", "publish", "signature");
    assert_eq!(w.log(), "");
}

#[test]
fn files_signed_by_github_are_published_from_a_green_run() {
    let w = World::new();
    w.signed_by_github();
    // A repeated Mac job is fine here, and a stop does not hide the publication.
    w.mac_checks(&["failure", "success"]);
    w.put(
        "publishing",
        "kill -INT \"$PPID\"; kill -TERM \"$PPID\"; sleep 1\n",
    );
    w.passes("publish 7");
    let log = w.log();
    let steps: Vec<_> = log.lines().map(|l| &l[..11]).collect();
    assert_eq!(
        steps,
        ["install lin", "install mac", "run --locke", "publish rel"],
        "{log}"
    );
    assert!(log.contains("/install.sh "), "{log}");
    assert!(log.contains("/checksums"), "{log}");
    for file in [MAC, LINUX] {
        assert!(log.contains(&format!("/{file} ")), "{log}");
        assert!(log.contains(&format!("/{file}.sig")), "{log}");
        assert!(log.contains(&format!("/{file}.tar.gz ")), "{log}");
        assert!(log.contains(&format!("/{file}.tar.gz.sig")), "{log}");
    }
    assert!(!w.stage().exists());
    assert_eq!(left_in(&w.home.join("tmp")), [""; 0]);
}

#[test]
fn a_wrong_run_of_github_installs_nothing() {
    let cases: [Case; 19] = [
        ("a red run", "no green build", &|w| {
            w.run_of_tag("push", "v9.9.9", &w.sha(), "slop.yml", Some("failure"))
        }),
        ("a run that is not over", "no green build", &|w| {
            w.run_of_tag("push", "v9.9.9", &w.sha(), "slop.yml", None)
        }),
        ("a run of another tag", "no green build", &|w| {
            w.run_of_tag("push", "v9.9.8", &w.sha(), "slop.yml", Some("success"))
        }),
        ("a run of another commit", "no green build", &|w| {
            w.run_of_tag(
                "push",
                "v9.9.9",
                &"b".repeat(40),
                "slop.yml",
                Some("success"),
            )
        }),
        ("another workflow", "no green build", &|w| {
            w.run_of_tag("push", "v9.9.9", &w.sha(), "check.yml", Some("success"))
        }),
        ("a pull request", "no green build", &|w| {
            w.run_of_tag(
                "pull_request",
                "v9.9.9",
                &w.sha(),
                "slop.yml",
                Some("success"),
            )
        }),
        ("an unknown run", "no green build", &|w| {
            fs::remove_file(w.home.join("api/actions_runs_7.json")).unwrap()
        }),
        ("files that are gone", "no signed files", &|w| {
            fs::remove_dir_all(w.home.join("signed")).unwrap()
        }),
        ("a missing signature", "is missing", &|w| {
            fs::remove_file(w.home.join(format!("signed/{LINUX}.sig"))).unwrap()
        }),
        ("a link", "is a link", &|w| {
            let file = w.home.join("signed").join(MAC);
            fs::rename(&file, w.home.join("elsewhere")).unwrap();
            std::os::unix::fs::symlink(w.home.join("elsewhere"), file).unwrap();
        }),
        ("a missing archive", "Missing archive", &|w| {
            fs::remove_file(w.home.join(format!("signed/{MAC}.tar.gz"))).unwrap()
        }),
        ("an archive signature link", "Missing archive", &|w| {
            let path = w.home.join(format!("signed/{MAC}.tar.gz.sig"));
            fs::rename(&path, w.home.join("sig")).unwrap();
            std::os::unix::fs::symlink(w.home.join("sig"), path).unwrap();
        }),
        ("a changed archive", "signature", &|w| {
            w.put(&format!("signed/{LINUX}.tar.gz"), "changed")
        }),
        ("a different signed binary", "archive differs", &|w| {
            w.put(&format!("signed/{MAC}"), "different");
            w.sign(MAC, "release", &w.sha());
        }),
        ("a changed file", "signature", &|w| {
            w.put(&format!("signed/{LINUX}"), "changed")
        }),
        ("another key", "signature", &|w| {
            w.sign(MAC, "other", &w.sha())
        }),
        ("a signature for another commit", "signature", &|w| {
            w.sign(MAC, "release", &"b".repeat(40))
        }),
        ("a tag that is not on main", "not on main", &|w| {
            w.answer(
                &format!("compare_{}...main", w.sha()),
                json!({"status": "diverged"}),
            )
        }),
        ("another commit at GitHub", "another commit", &|w| {
            w.answer("commits_tags_v9.9.9", json!({"sha": "b".repeat(40)}))
        }),
    ];
    for (name, reason, change) in cases {
        let w = World::new();
        w.signed_by_github();
        change(&w);
        w.stops(name, "publish 7", reason);
        assert_eq!(w.log(), "", "{name}");
    }
    let w = World::new();
    w.signed_by_github();
    for run in ["7x", "''"] {
        w.stops(
            "a wrong number",
            &format!("publish {run}"),
            "number of the tag run",
        );
    }
    w.stops("no run", "publish", "is missing");
    assert_eq!(w.log(), "");
    w.program("fake/cargo", &moved());
    w.stops(
        "a tag that moves before the end",
        "publish 7",
        "another commit",
    );
    assert!(!w.log().contains("publish"), "{}", w.log());
}

#[test]
fn only_the_owner_in_an_own_terminal_signs() {
    let w = World::new();
    w.passes("build");
    assert!(!w.part("sign", "no", &[]).status.success());
    let work = w.home.join("work");
    for extra in [
        vec![("ORCA_TERMINAL_HANDLE", "term")],
        vec![
            ("SLOPMEISTER_SECRET_BROKER", "1"),
            ("SLOPMEISTER_SESSION_WORKSPACE", work.to_str().unwrap()),
        ],
    ] {
        let out = w.part("sign", "sign", &extra);
        assert!(!out.status.success(), "{extra:?}: {}", text(&out));
    }
    assert_eq!(w.log(), "", "nobody is asked for the key");
}

#[test]
fn installer_checks_the_archive_before_writing_to_the_home() {
    let w = World::new();
    w.passes("build");
    w.passes("sign");
    w.put(
        "publishing",
        r#"cp "${9%/*}/install.sh" "${9%/*}/checksums" "$HOME/" "#,
    );
    let sig = w.stage().join(format!("{MAC}.sig"));
    let saved = w.home.join("saved");
    fs::rename(&sig, &saved).unwrap();
    std::os::unix::fs::symlink(&saved, &sig).unwrap();
    w.stops("linked signature", "publish", "has not signed");
    fs::rename(&saved, &sig).unwrap();
    w.passes("publish");
    // Run the published script in a separate home. Only the transport and computer are stand-ins.
    let home = w.home.join("empty");
    fs::create_dir(&home).unwrap();
    w.program(
        "fake/curl",
        r#"for url do :; done
case "$url" in "$FROM"/*) ;; *) exit 2 ;; esac
case ${url##*/} in
checksums) cp "$FILES/checksums" . ;;
*) cp "$STAGE/${url##*/}" . ;;
esac
case "$FAULT:${url##*/}" in
cut:*.tar.gz) exit 18 ;;
checksum:*.tar.gz) echo x >> "${url##*/}" ;;
signature:*.tar.gz.sig) cp "$STAGE/ikarus-x86_64-unknown-linux-musl.tar.gz.sig" "${url##*/}" ;;
esac"#,
    );
    let run = |fault: &str| {
        Command::new("sh")
            .arg(w.home.join("install.sh"))
            .env("HOME", &home)
            .env("PATH", format!("{}/fake:/usr/bin:/bin", w.home.display()))
            .env("FILES", &w.home)
            .env("STAGE", w.stage())
            .env("FAULT", fault)
            .env(
                "FROM",
                "https://github.com/Ellebam/ikarus/releases/download/v9.9.9",
            )
            .output()
            .unwrap()
    };
    for (fault, reason) in [
        ("checksum", "checksum"),
        ("signature", "signature"),
        ("cut", "incomplete"),
        ("unsupported", "supports"),
    ] {
        if fault == "unsupported" {
            w.program("fake/uname", "echo Linux aarch64");
        }
        let out = run(fault);
        assert!(!out.status.success(), "{fault}");
        assert_eq!(text(&out).lines().count(), 1, "{}", text(&out));
        assert!(text(&out).contains(reason), "{}", text(&out));
        assert_eq!(fs::read_dir(&home).unwrap().count(), 0, "{fault}");
    }
    w.program("fake/uname", "echo Darwin arm64");
    let script = fs::read_to_string(w.home.join("install.sh")).unwrap();
    w.put("install.sh", script.trim_end().rsplit_once('\n').unwrap().0);
    assert!(run("").status.success());
    assert_eq!(fs::read_dir(&home).unwrap().count(), 0);
    w.put("install.sh", &script);
    let bin = home.join(".local/bin");
    fs::create_dir_all(&bin).unwrap();
    fs::write(bin.join("ikarus"), "keep").unwrap();
    assert!(!run("").status.success());
    assert_eq!(fs::read(bin.join("ikarus")).unwrap(), b"keep");
    fs::remove_file(bin.join("ikarus")).unwrap();
    let out = run("");
    assert!(out.status.success(), "{}", text(&out));
    for name in ["ikarus", "slop"] {
        assert_eq!(
            fs::read(home.join(".local/bin").join(name)).unwrap(),
            fs::read(w.stage().join(MAC)).unwrap()
        );
    }
}
