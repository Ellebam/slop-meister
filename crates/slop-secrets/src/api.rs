use slop_core::api::{Unavailable, doctor::Check, units::Unit};
use std::ffi::OsString;

pub use crate::COMMANDS;
pub const CHECKS: &[Check] = &[];
pub const UNITS: &[Unit] = &[];

pub fn run(action: &str, argv: &[OsString]) -> Result<u8, Unavailable> {
    match action {
        "op" => Ok(crate::op::run(argv)),
        "--provider" | "jira-read" | "confluence-read" | "asc-read" | "jira-write"
        | "confluence-write" => Ok(action_run(action, argv).unwrap_or_else(|e| {
            eprintln!("{e}");
            if e.ends_with("disabled") { 78 } else { 1 }
        })),
        _ => Err(Unavailable),
    }
}

fn action_run(action: &str, argv: &[OsString]) -> crate::tier::Result<u8> {
    use crate::action::{native, profile};
    use std::{
        io::Write,
        os::unix::fs::{DirBuilderExt, PermissionsExt},
    };
    if action == "--provider" {
        return if argv.is_empty() {
            profile::serve()
        } else {
            Err(native::DENIED)
        };
    }
    if action.ends_with("-write") {
        if argv.len() != 1 || argv[0] != "--native" {
            return Err(native::DENIED);
        }
        return native::serve(action);
    }
    let (data, argv) = profile::load_read(action, argv)?;
    let args = argv
        .iter()
        .map(|a| {
            a.to_str()
                .map(str::to_owned)
                .ok_or("ARGUMENTS_NOT_SUPPORTED")
        })
        .collect::<crate::tier::Result<Vec<_>>>()?;
    // The result of a session goes with its workspace. `load_read` has checked that workspace, while
    // TMPDIR can name the folder of another session. A bot has no workspace.
    let scratch = crate::approval::origin::workspace()
        .map(|ws| ws.join(".slopmeister-tmp"))
        .ok()
        .filter(|dir| profile::private_folder(dir));
    let tmp = scratch.unwrap_or_else(|| {
        if cfg!(target_os = "macos") {
            "/private/tmp".into()
        } else {
            "/tmp".into()
        }
    });
    let dir = tempfile::Builder::new()
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(tmp)
        .map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    // A failed read drops `dir`, and the images go with it.
    let files = (action == "asc-read" && args.first().is_some_and(|a| a == "--feedback"))
        .then(|| dir.path().join("screenshots"));
    if let Some(files) = &files {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(files)
            .map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    }
    let result = profile::execute(&data, &args, files.as_deref(), &|| false)?;
    if let Some(files) = &files {
        // Fails on a folder with images, which stays.
        let _ = std::fs::remove_dir(files);
    }
    let mut file = tempfile::NamedTempFile::new_in(dir.path()).map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    writeln!(file, "{result}").map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    let receipt = serde_json::json!({"result":result["result"],"result_file":file.path()});
    file.keep().map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    writeln!(std::io::stdout().lock(), "{receipt}").map_err(|_| "OUTPUT_FILE_UNSAFE")?;
    let _ = dir.keep();
    Ok(0)
}
