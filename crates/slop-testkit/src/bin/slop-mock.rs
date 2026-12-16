use std::env;
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = env::args_os();
    let Some(name) = args.next() else {
        return ExitCode::FAILURE;
    };
    if Path::new(&name).file_name().is_some_and(|s| s == "git")
        && args.next().is_some_and(|s| s == "--version")
        && args.next().is_none()
    {
        println!("git version 0.0.0-synthetic");
        return ExitCode::SUCCESS;
    }
    ExitCode::FAILURE
}
