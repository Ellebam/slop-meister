use serde_json::{Value, json};
use slop_core::api::process;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    process::Command,
    time::Duration,
};

const STARTUP_GRACE_SECONDS: u64 = 10;
const MAX_COMM_CHARS: usize = 40;
pub(super) const REVIEW: &str = "slop review run";
pub(super) const PR_CHECKS: &str = "gh pr checks --watch";
pub(super) const RUN_WATCH: &str = "gh run watch";
// Claude keeps this wrapper with a Git process below it from session start to end.
const FILE_WATCHER: &str = r#"/bin/sh -c exec 3<&0; "$@" & watcher=$!; (read -r _ <&3; kill 0) & stopper=$!; wait $watcher;"#;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Proc {
    pub ppid: u32,
    pub zombie: bool,
    pub age_seconds: u64,
    pub cpu_ms: u64,
    pub name: String,
    pub file_watcher: bool,
}

fn digits(s: &str) -> Option<u64> {
    (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
        .then(|| s.parse::<u64>().ok())
        .flatten()
}

pub(super) fn parse_etime(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (days, rest) = match raw.split_once('-') {
        Some((d, r)) => (digits(d)?, r),
        None => (0, raw),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, minutes, seconds) = match parts.as_slice() {
        [m, s] => (0, digits(m)?, digits(s)?),
        [h, m, s] => (digits(h)?, digits(m)?, digits(s)?),
        _ => return None,
    };
    if minutes >= 60 || seconds >= 60 {
        return None;
    }
    days.checked_mul(86_400)?
        .checked_add(hours.checked_mul(3_600)?)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(seconds)
}

pub(super) fn parse_cputime_ms(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    let (days, rest) = match raw.split_once('-') {
        Some((d, r)) => (digits(d)?, r),
        None => (0, raw),
    };
    let parts: Vec<&str> = rest.split(':').collect();
    let (hours, minutes, sec_part) = match parts.as_slice() {
        [m, s] => (0, digits(m)?, *s),
        [h, m, s] => {
            let mins = digits(m)?;
            if mins >= 60 {
                return None;
            }
            (digits(h)?, mins, *s)
        }
        _ => return None,
    };
    let (secs, frac_ms) = match sec_part.split_once('.') {
        Some((s, frac)) => {
            if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let b = frac.as_bytes();
            let d0 = u64::from(b[0] - b'0');
            let d1 = b.get(1).map_or(0, |c| u64::from(c - b'0'));
            let d2 = b.get(2).map_or(0, |c| u64::from(c - b'0'));
            (digits(s)?, d0 * 100 + d1 * 10 + d2)
        }
        None => (digits(sec_part)?, 0),
    };
    if secs >= 60 {
        return None;
    }
    days.checked_mul(86_400)?
        .checked_add(hours.checked_mul(3_600)?)?
        .checked_add(minutes.checked_mul(60)?)?
        .checked_add(secs)?
        .checked_mul(1_000)?
        .checked_add(frac_ms)
}

pub(super) fn sanitize_comm(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches(['(', ')']).trim_end_matches('/');
    let base = trimmed.rsplit('/').next().unwrap_or(trimmed);
    base.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_COMM_CHARS)
        .collect()
}

fn next_token(input: &str) -> Option<(&str, &str)> {
    let s = input.trim_start();
    if s.is_empty() {
        return None;
    }
    match s.find(char::is_whitespace) {
        Some(idx) => Some((&s[..idx], &s[idx..])),
        None => Some((s, "")),
    }
}

pub(super) fn parse_table(raw: &str) -> BTreeMap<u32, Proc> {
    let mut out = BTreeMap::new();
    for line in raw.lines() {
        let Some((pid_s, rest)) = next_token(line) else {
            continue;
        };
        let Some((ppid_s, rest)) = next_token(rest) else {
            continue;
        };
        let Some((stat, rest)) = next_token(rest) else {
            continue;
        };
        let Some((etime, rest)) = next_token(rest) else {
            continue;
        };
        let Some((cputime, rest)) = next_token(rest) else {
            continue;
        };
        let (Ok(pid), Ok(ppid), Some(age_seconds), Some(cpu_ms)) = (
            pid_s.parse::<u32>(),
            ppid_s.parse::<u32>(),
            parse_etime(etime),
            parse_cputime_ms(cputime),
        ) else {
            continue;
        };
        let name = sanitize_comm(rest);
        if name.is_empty() {
            continue;
        }
        out.insert(
            pid,
            Proc {
                ppid,
                zombie: stat.starts_with('Z'),
                age_seconds,
                cpu_ms,
                name,
                file_watcher: false,
            },
        );
    }
    out
}

pub(super) fn is_wait(name: &str) -> bool {
    matches!(name, REVIEW | PR_CHECKS | RUN_WATCH)
}

// Arguments can hold private text, so only these fixed names leave this function.
pub(super) fn known_wait(args: &str) -> Option<&'static str> {
    let mut words = args.split_whitespace();
    let program = words.next()?.rsplit('/').next()?;
    match (program, words.next()?, words.next()?) {
        ("slop" | "ikarus" | "slopmeister", "review", "run") => Some(REVIEW),
        ("gh", "pr", "checks") if words.any(|w| w == "--watch") => Some(PR_CHECKS),
        ("gh", "run", "watch") => Some(RUN_WATCH),
        _ => None,
    }
}

pub(super) fn load_table() -> Result<BTreeMap<u32, Proc>, String> {
    let mut table = parse_table(&ps(&["-axo", "pid=,ppid=,stat=,etime=,time=,comm="])?);
    let pids: Vec<String> = table
        .iter()
        .filter(|(_, p)| {
            matches!(p.name.as_str(), "slop" | "ikarus" | "slopmeister" | "gh") || is_shell(&p.name)
        })
        .map(|(pid, _)| pid.to_string())
        .collect();
    // Without the arguments these commands keep the ordinary name and limit.
    if !pids.is_empty()
        && let Ok(text) = ps(&["-ww", "-o", "pid=,args=", "-p", &pids.join(",")])
    {
        read_args(&mut table, &text)
    }
    Ok(table)
}

pub(super) fn read_args(table: &mut BTreeMap<u32, Proc>, text: &str) {
    for line in text.lines() {
        if let Some((pid, args)) = next_token(line)
            && let Some(proc) = pid.parse().ok().and_then(|pid: u32| table.get_mut(&pid))
        {
            proc.file_watcher = args.trim_start().starts_with(FILE_WATCHER);
            if let Some(name) = known_wait(args) {
                proc.name = name.into()
            }
        }
    }
}

fn ps(args: &[&str]) -> Result<String, String> {
    let mut cmd = Command::new("ps");
    cmd.args(args);
    let out = process::run(&mut cmd, Duration::from_secs(8), 4 << 20)
        .map_err(|_| "process inventory unavailable".to_owned())?;
    if out.code != 0 {
        return Err(format!("ps failed ({})", out.code));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn is_shell(name: &str) -> bool {
    matches!(name, "sh" | "bash" | "zsh" | "dash" | "fish")
}

fn is_idle_helper(tool: &str, name: &str) -> bool {
    name == "caffeinate"
        || (tool == "codex"
            && matches!(
                name,
                "node_repl" | "MainThread" | "codex-code-mode" | "codex-code-mode-host"
            ))
}

fn has_ancestor_in(mut pid: u32, set: &BTreeSet<u32>, table: &BTreeMap<u32, Proc>) -> bool {
    for _ in 0..64 {
        let Some(proc) = table.get(&pid) else {
            return false;
        };
        if proc.ppid == 0 || proc.ppid == pid {
            return false;
        }
        if set.contains(&proc.ppid) {
            return true;
        }
        pid = proc.ppid;
    }
    false
}

// `None` means the agent's processes are unknown, `Null` that no command runs.
pub(super) fn running_in(
    ws: &Path,
    tool: Option<&str>,
    occupants: &[Value],
    table: &BTreeMap<u32, Proc>,
    self_pid: u32,
) -> Option<Value> {
    let ws_str = ws.to_str()?;
    let candidates: Vec<(u32, &str)> = occupants
        .iter()
        .filter_map(|p| {
            let cmd = p["command"].as_str()?;
            let cwd = p["cwd"].as_str()?;
            if cwd != ws_str || tool.is_some_and(|t| t != cmd) {
                return None;
            }
            let pid = u32::try_from(p["pid"].as_u64()?).ok()?;
            Some((pid, cmd))
        })
        .collect();
    let candidate_pids: BTreeSet<u32> = candidates.iter().map(|(pid, _)| *pid).collect();
    let roots: Vec<(u32, &str)> = candidates
        .into_iter()
        .filter(|(pid, _)| !has_ancestor_in(*pid, &candidate_pids, table))
        .collect();
    let [(root_pid, agent_tool)] = roots.as_slice() else {
        return None;
    };
    let agent = table.get(root_pid)?;
    if agent.zombie {
        return None;
    }
    let agent_age = agent.age_seconds;

    let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for (&pid, proc) in table {
        if pid != proc.ppid {
            children.entry(proc.ppid).or_default().push(pid);
        }
    }

    struct Subtree<'a> {
        root_pid: u32,
        max_age: u64,
        shells: Vec<(u32, &'a Proc)>,
        commands: Vec<(u32, &'a Proc)>,
    }

    let mut visited = BTreeSet::from([*root_pid]);
    let mut queue: VecDeque<(u32, Option<usize>)> = VecDeque::from([(*root_pid, None)]);
    let mut subtrees: Vec<Subtree<'_>> = Vec::new();
    let mut total_cpu_ms: u64 = 0;
    let mut cpu_entries: Vec<(u32, u64)> = Vec::new();

    while let Some((parent, subtree)) = queue.pop_front() {
        let Some(kids) = children.get(&parent) else {
            continue;
        };
        for &cid in kids {
            if cid == self_pid || !visited.insert(cid) {
                continue;
            }
            let Some(proc) = table.get(&cid) else {
                continue;
            };
            if proc.zombie || (parent == *root_pid && proc.file_watcher) {
                continue;
            }
            if is_idle_helper(agent_tool, &proc.name) {
                queue.push_back((cid, subtree));
                continue;
            }
            let idx = match subtree {
                Some(idx) => {
                    let entry = &mut subtrees[idx];
                    entry.max_age = entry.max_age.max(proc.age_seconds);
                    if is_shell(&proc.name) {
                        entry.shells.push((cid, proc));
                    } else {
                        entry.commands.push((cid, proc));
                    }
                    idx
                }
                None => {
                    if agent_age.saturating_sub(proc.age_seconds) <= STARTUP_GRACE_SECONDS {
                        // Skip startup children (direct, shell-wrapped, or beneath an idle helper).
                        continue;
                    }
                    let idx = subtrees.len();
                    let mut entry = Subtree {
                        root_pid: cid,
                        max_age: proc.age_seconds,
                        shells: Vec::new(),
                        commands: Vec::new(),
                    };
                    if is_shell(&proc.name) {
                        entry.shells.push((cid, proc));
                    } else {
                        entry.commands.push((cid, proc));
                    }
                    subtrees.push(entry);
                    idx
                }
            };
            total_cpu_ms = total_cpu_ms.saturating_add(proc.cpu_ms);
            cpu_entries.push((cid, proc.cpu_ms));
            queue.push_back((cid, Some(idx)));
        }
    }

    let Some(oldest) = subtrees
        .iter()
        .max_by_key(|s| (s.max_age, std::cmp::Reverse(s.root_pid)))
    else {
        return Some(Value::Null);
    };
    fn pick<'a>(list: &[(u32, &'a Proc)]) -> Option<&'a str> {
        list.iter()
            .max_by_key(|(pid, p)| (p.age_seconds, std::cmp::Reverse(*pid)))
            .map(|(_, p)| p.name.as_str())
    }
    // The wait names the row in any subtree, because the turn can wait on it beside an old server.
    let wait = subtrees
        .iter()
        .flat_map(|s| &s.commands)
        .filter(|(_, p)| is_wait(&p.name))
        .min_by_key(|(pid, p)| (p.age_seconds, *pid));
    let (name, age) = match wait {
        Some((_, p)) => (p.name.as_str(), p.age_seconds),
        None => (
            pick(&oldest.commands).or_else(|| pick(&oldest.shells))?,
            oldest.max_age,
        ),
    };
    cpu_entries.sort_by_key(|&(pid, cpu)| (std::cmp::Reverse(cpu), pid));
    cpu_entries.truncate(64);
    let mut cpu_pids = serde_json::Map::with_capacity(cpu_entries.len());
    for (pid, cpu) in cpu_entries {
        cpu_pids.insert(pid.to_string(), json!(cpu));
    }
    Some(json!({
        "name": name,
        "ageMinutes": age / 60,
        "ageSeconds": age,
        "cpuMs": total_cpu_ms,
        "cpuPids": cpu_pids,
    }))
}
