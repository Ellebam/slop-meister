//! The queue of the full tests of all repositories of this user on a Linux host. It has two places.
//! A gate that says so takes one, every other full test takes both.
use crate::{Result, gate::sanitize, lock::Session, profile::Hook, review};
use rustix::process::{Pid, getpid, test_kill_process_group};
use serde::Deserialize;
use slop_core::api::lock::Lock;
use std::path::Path;
use std::{fs, fs::File, io, io::ErrorKind, thread::sleep, time::Duration};

/// A gate with a longer time limit is a full test and stands in the queue.
const SHORT: u64 = 600;
/// The start of a gate command that needs one place only. An older slop runs it unchanged.
const ONE: [&str; 2] = ["env", "SLOP_FULL_TEST_PLACES=1"];

/// The running test, the gate that started it and its process group, both with their start time, and
/// the session of that group.
#[derive(Default, Deserialize)]
struct Holder {
    test: String,
    gate: Option<(i32, String)>,
    group: Option<(i32, String)>,
    session: Option<i32>,
}

pub(crate) struct Places {
    held: Vec<Lock>,
    _queue: Option<File>,
    test: String,
}

/// What the system tells about a running process, from its state on. A process that is ending gives up
/// its places before it is gone, so its flag 4 (PF_EXITING) already counts as the end.
fn stat(pid: i32) -> Option<Vec<String>> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let fields = stat.rsplit_once(") ")?.1.split(' ');
    let fields: Vec<_> = fields.map(String::from).collect();
    (fields.get(6)?.parse::<u32>().ok()? & 4 == 0).then_some(fields)
}

/// The number of a running process and its start in ticks since the boot. It is read at once, because
/// a test that is not recorded yet outlives its gate.
fn started(pid: Pid) -> Option<(i32, String)> {
    let pid = pid.as_raw_nonzero().get();
    Some((pid, stat(pid)?.get(19)?.clone()))
}

/// The recorded process, unless it has ended or another one has its number now.
fn alive(process: &Option<(i32, String)>) -> Option<Pid> {
    let pid = Pid::from_raw(process.as_ref()?.0)?;
    (started(pid) == *process).then_some(pid)
}

/// The recorded group when only its first process has ended. No new process gets the number of a group
/// that still exists, and the session tells it from a later group.
fn orphans(holder: &Holder) -> Option<Pid> {
    let (group, session) = (holder.group.as_ref()?.0, holder.session?);
    let of_test = |pid: i32| {
        let fields = stat(pid)?;
        Some(fields[2] == group.to_string() && fields[3] == session.to_string())
    };
    let mut all = fs::read_dir("/proc").ok()?.flatten();
    let found = stat(group).is_none()
        && all.any(|e| {
            let pid = e.file_name().to_str().and_then(|n| n.parse().ok());
            pid.and_then(of_test) == Some(true)
        });
    found.then(|| Pid::from_raw(group))?
}

fn holder(text: io::Result<Vec<u8>>) -> Holder {
    serde_json::from_slice(&text.unwrap_or_default()).unwrap_or_default()
}

fn no_place(e: io::Error) -> String {
    format!("no place for the full test: {e}")
}

/// The command behind `ONE`.
pub(super) fn one(command: &[String]) -> Option<&[String]> {
    command.strip_prefix(ONE.map(String::from).as_slice())
}

fn take(path: &Path) -> Result<Option<Lock>> {
    match Lock::acquire(path) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
        lock => lock.map(Some).map_err(no_place),
    }
}

impl Places {
    pub(crate) fn wait(s: &Session, hook: &Hook) -> Result<Option<Self>> {
        // A gate inside a full test runs in the places of that test. A computer of GitHub has one job only.
        let free = ["SLOP_FULL_TEST", "GITHUB_ACTIONS"]
            .iter()
            .any(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()));
        if hook.timeout_s <= SHORT || free || !cfg!(target_os = "linux") {
            return Ok(None);
        }
        let state = crate::home()?.state();
        // The gate runs with umask 077.
        fs::create_dir_all(&state).map_err(no_place)?;
        let places = [1, 2].map(|n| state.join(format!("full-test-{n}.lock")));
        let mut told = false;
        let mut tell = || {
            if std::mem::replace(&mut told, true) {
                return;
            }
            let busy = places.iter().filter(|p| matches!(take(p), Ok(None)));
            let mut tests: Vec<_> = busy.map(|p| holder(fs::read(p)).test).collect();
            tests.retain(|test| !test.is_empty());
            tests.dedup();
            if tests.is_empty() {
                tests.push("another full test".into());
            }
            let tests = sanitize(&tests.join(" and "));
            eprintln!("Waiting for a place. Running now: {tests}. The time limit starts later.");
        };
        let one = one(&hook.command).is_some();
        // Only the front of the queue collects places, so no two gates wait for each other.
        let path = state.join("full-test.lock");
        if take(&path)?.is_none() {
            tell();
        }
        // Here the system keeps the order of arrival, also with `taskfiles/full-test.sh`.
        let queue = File::open(&path).and_then(|file| file.lock().map(|()| file));
        let queue = queue.map_err(no_place)?;
        let mut held = vec![];
        for paths in places.chunks(if one { 2 } else { 1 }) {
            let lock = loop {
                if let Some(place) = paths.iter().find_map(|p| take(p).transpose()) {
                    break place?;
                }
                tell();
                sleep(Duration::from_millis(50));
            };
            // A killed gate leaves its test running.
            let old = holder(lock.read());
            let ended = old.gate.is_some() && alive(&old.gate).is_none();
            let left = alive(&old.group).or_else(|| orphans(&old));
            if let (true, Some(group)) = (ended, left) {
                review::runner::stop(group, || ());
                // The record stays, so nothing starts beside this test as long as it runs.
                // Only this answer says that it is gone. Without the right to ask it can still run.
                if test_kill_process_group(group) != Err(rustix::io::Errno::SRCH) {
                    let group = group.as_raw_nonzero();
                    return Err(format!(
                        "no place for the full test: the test of a killed gate still runs as process group {group} and cannot be ended"
                    ));
                }
            }
            lock.write(b"").map_err(no_place)?;
            held.push(lock);
        }
        let test = format!("the full test of {}", s.label());
        let places = Self {
            held,
            _queue: (!one).then_some(queue),
            test,
        };
        places.save(None).map_err(no_place)?;
        Ok(Some(places))
    }

    /// Names the test and lets the next gate end it. Without this record no test may run.
    pub(crate) fn save(&self, group: Option<Pid>) -> io::Result<()> {
        let (gate, group) = (started(getpid()), group.and_then(started));
        let session = group
            .as_ref()
            .and_then(|g| stat(g.0)?[3].parse::<i32>().ok());
        let text = serde_json::json!({"test": self.test, "gate": gate, "group": group, "session": session});
        let text = text.to_string();
        self.held.iter().try_for_each(|p| p.write(text.as_bytes()))
    }
}
