use slop_core::Command;

pub const COMMANDS: &[Command] = &[Command {
    path: &["onboard"],
    flags: &[("headless", 0), ("adopt-existing", 0)],
}];
