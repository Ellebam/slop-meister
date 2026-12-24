//! The queue of the full tests of all repositories of this user on a Linux host. It has two places.
//! A gate that says so takes one, every other full test takes both.
use crate::{Result, gate::sanitize, lock::Session, profile::Hook, review};
use rustix::process::{Pid, getpid};
use serde::Deserialize;
use slop_core::api::lock::Lock;
use std::path::{Path, PathBuf};
use std::{fs, fs::File, io::ErrorKind, thread::sleep, time::Duration};

/// A gate with a longer time limit is a full test and stands in the queue.
const SHORT: u64 = 600;
/// The start of a gate command that needs one place only. An older slop runs it unchanged.
const ONE: [&str; 2] = ["env", "SLOP_FULL_TEST_PLACES=1"];

/// The running test, the gate that started it and its process group, both with their start time.
#[derive(Default, Deserialize)]
struct Holder {
    test: String,
    gate: Option<(i32, String)>,
    group: Option<(i32, String)>,
}

pub(crate) struct Places {
    held: Vec<(Lock, PathBuf)>,
    _queue: Option<File>,
    test: String,
}

/// The number of a running process and its start in ticks since the boot. It is read at once, because
/// a test that is not recorded yet outlives its gate. A process that is ending gives up its places
/// before it is gone, so its flag 4 (PF_EXITING) already counts as the end.
fn started(pid: Pid) -> Option<(i32, String)> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut fields = stat.rsplit_once(") ")?.1.split(' ');
    let running = fields.nth(6)?.parse::<u32>().ok()? & 4 == 0;
    running.then_some((pid.as_raw_nonzero().get(), fields.nth(12)?.into()))
}

/// The recorded process, unless it has ended or another one has its number now.
fn alive(process: &Option<(i32, String)>) -> Option<Pid> {
    let pid = Pid::from_raw(process.as_ref()?.0)?;
    (started(pid) == *process).then_some(pid)
}

fn holder(path: &Path) -> Holder {
    let text = fs::read(path).unwrap_or_default();
    serde_json::from_slice(&text).unwrap_or_default()
}

/// The command behind `ONE`.
pub(super) fn one(command: &[String]) -> Option<&[String]> {
    command.strip_prefix(ONE.map(String::from).as_slice())
}

fn take(path: &Path) -> Result<Option<Lock>> {
    match Lock::acquire(path) {
        Err(e) if e.kind() == ErrorKind::WouldBlock => Ok(None),
        lock => lock
            .map(Some)
            .map_err(|e| format!("no place for the full test: {e}")),
    }
}

impl Places {
    pub(crate) fn wait(s: &Session, hook: &Hook) -> Result<Option<Self>> {
        // A gate inside a full test runs in the places of that test.
        let inside = std::env::var_os("SLOP_FULL_TEST").is_some_and(|v| !v.is_empty());
        if hook.timeout_s <= SHORT || inside || !cfg!(target_os = "linux") {
            return Ok(None);
        }
        let state = crate::home()?.state();
        // The gate runs with umask 077.
        fs::create_dir_all(&state).map_err(|e| format!("no place for the full test: {e}"))?;
        let places = [1, 2].map(|n| state.join(format!("full-test-{n}.lock")));
        let mut told = false;
        let mut tell = || {
            if std::mem::replace(&mut told, true) {
                return;
            }
            let busy = places.iter().filter(|p| matches!(take(p), Ok(None)));
            let mut tests: Vec<_> = busy.map(|p| holder(p).test).collect();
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
        let queue = queue.map_err(|e| format!("no place for the full test: {e}"))?;
        let mut held = vec![];
        for paths in places.chunks(if one { 2 } else { 1 }) {
            let (lock, path) = loop {
                let free = |p: &PathBuf| Some(take(p).transpose()?.map(|lock| (lock, p.clone())));
                if let Some(place) = paths.iter().find_map(free) {
                    break place?;
                }
                tell();
                sleep(Duration::from_millis(50));
            };
            // A killed gate leaves its test running.
            let old = holder(&path);
            let ended = old.gate.is_some() && alive(&old.gate).is_none();
            if let (true, Some(group)) = (ended, alive(&old.group)) {
                review::runner::stop(group, || ());
            }
            let _ = fs::write(&path, "");
            held.push((lock, path));
        }
        let test = format!("the full test of {}", s.label());
        let places = Self {
            held,
            _queue: (!one).then_some(queue),
            test,
        };
        places.save(None);
        Ok(Some(places))
    }

    // The places are held without this text too. It names the test and lets the next gate end it.
    pub(crate) fn save(&self, group: Option<Pid>) {
        let (gate, group) = (started(getpid()), group.and_then(started));
        let text = serde_json::json!({"test": self.test, "gate": gate, "group": group}).to_string();
        for (_, path) in &self.held {
            let _ = fs::write(path, &text);
        }
    }
}
