use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["spine", "gate"],
    flags: &[],
}];

pub fn run(s: &crate::lock::Session) -> crate::Result<serde_json::Value> {
    let (hook, depth) = if s.settings.profile.stability == "high" {
        (&s.settings.mutation, "mutation")
    } else {
        (&s.settings.gate, "standard")
    };
    crate::receipt::hook(
        s,
        "gate",
        hook.as_ref()
            .ok_or_else(|| format!("missing {depth} gate"))?,
        depth,
    )
}
