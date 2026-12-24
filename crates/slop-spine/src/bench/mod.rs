use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "bench"],
    flags: &[("cwd", 1)],
}];

pub fn run(s: &crate::lock::Session) -> crate::Result<serde_json::Value> {
    match (
        &s.settings.benchmark,
        s.settings.profile.performance.as_str(),
    ) {
        (None, "high") => Err("high performance needs benchmark".into()),
        (None, _) | (_, "low") => Ok(serde_json::json!({"bench":"skipped"})),
        (Some(hook), _) => crate::receipt::hook(s, "bench", hook, "benchmark"),
    }
}
