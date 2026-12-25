use super::*;
use crate::browser::input::exchange;
use base64::prelude::*;
use slop_core::api::process;
use std::io::Read;
use std::process::Command;

const CHROME: &str = "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome";
const TIMEOUT: Duration = Duration::from_secs(30);
// The link holds the password, so it arrives on standard input and never in the arguments. The
// event names the process, because the browsers of agents share the operator's app name.
const SHOW: &str = r#"ObjC.import("AppKit");
function run(argv) {
    const pid = Number(argv[0]), Event = $.NSAppleEventDescriptor, GURL = 0x4755524c;
    const input = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
    const url = $.NSString.alloc.initWithDataEncoding(input, $.NSUTF8StringEncoding);
    const event = Event.appleEventWithEventClassEventIDTargetDescriptorReturnIDTransactionID(
        GURL, GURL, Event.descriptorWithProcessIdentifier(pid), -1, 0);
    event.setParamDescriptorForKeyword(Event.descriptorWithString(url), 0x2d2d2d2d);
    if (event.sendEventWithOptionsTimeoutError(3, 20, null).isNil()) throw new Error("refused");
    $.NSRunningApplication.runningApplicationWithProcessIdentifier(pid).activateWithOptions(0);
}"#;

/// The one Chrome that this user started, without an agent profile or headless mode.
pub(super) fn browser() -> Result<String> {
    let user = rustix::process::getuid().as_raw().to_string();
    let mut command = Command::new("ps");
    command.args(["-ww", "-x", "-U", &user, "-o", "pid=,command="]);
    let listed = process::run(&mut command, TIMEOUT, 16 * 1024 * 1024)
        .map(|result| String::from_utf8_lossy(&result.stdout).into_owned())
        .unwrap_or_default();
    let found = listed
        .lines()
        .filter_map(|row| row.trim().split_once(' '))
        .filter(|(_, command)| {
            command.trim().strip_prefix(CHROME).is_some_and(|flags| {
                (flags.is_empty() || flags.starts_with(' '))
                    && !["--user-data-dir", "--headless", "--type="]
                        .iter()
                        .any(|flag| flags.contains(flag))
            })
        })
        .collect::<Vec<_>>();
    match found.as_slice() {
        [(pid, _)] => Ok((*pid).to_owned()),
        _ => Err("DESKTOP_NO_BROWSER: open Chrome or set DESKTOP_VIEW_PASSWORD"),
    }
}

/// Eight characters, the most that the view server reads.
pub(super) fn password() -> Result<String> {
    let mut random = [0; 6];
    fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut random))
        .map_err(|_| STATE)?;
    Ok(BASE64_URL_SAFE.encode(random))
}

pub(super) fn open(browser: &str, port: u16, password: &str) -> Result<()> {
    let link = format!(
        "http://127.0.0.1:{port}/vnc.html?autoconnect=1&resize=remote&bell=off&quality=9&compression=0#password={password}"
    );
    let mut command = Command::new("osascript");
    command.args(["-l", "JavaScript", "-e", SHOW, browser]);
    exchange(&mut command, link.as_bytes(), TIMEOUT)
        .inspect_err(|e| eprintln!("View helper: {e}"))
        .map_err(|_| "DESKTOP_VIEW_NOT_OPENED")?;
    Ok(())
}
