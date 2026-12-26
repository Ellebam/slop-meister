use super::*;
use crate::browser::input::exchange;
use prompt::{COVERED, Prompt};
use regex::Regex;
use std::process::Command;
use std::time::{Duration, Instant};

const DEVICE: &str = "AUTHENTICATOR_DEVICE_ERROR";
const NUMBER: &str = "AUTHENTICATOR_NO_MATCH_NUMBER";
const UNKNOWN: &str = "AUTHENTICATOR_UNCONFIRMED";

struct Device<'a> {
    adb: &'a str,
    host: Option<&'a str>,
}
impl Device<'_> {
    fn call(&self, args: &[&str], input: &[u8]) -> Result<String> {
        let mut cmd = if let Some(host) = self.host {
            let mut cmd = Command::new("ssh");
            cmd.args([
                "-o",
                "BatchMode=yes",
                "--",
                host,
                self.adb,
                "-s",
                "emulator-5554",
            ]);
            for arg in args {
                if arg.contains('\'') {
                    return Err(DEVICE);
                }
                cmd.arg(format!("'{arg}'"));
            }
            cmd
        } else {
            let mut cmd = Command::new(self.adb);
            cmd.args(["-s", "emulator-5554"]).args(args);
            cmd
        };
        for key in [
            "BROWSER_LOGIN_USERNAME",
            "BROWSER_LOGIN_OTP",
            "BROWSER_LOGIN_PASSWORD",
        ] {
            cmd.env_remove(key);
        }
        let out = exchange(&mut cmd, input, Duration::from_secs(30))
            .inspect_err(|e| eprintln!("Phone helper: {e}"))
            .map_err(|_| DEVICE)?;
        String::from_utf8(out).map_err(|_| DEVICE)
    }
    fn screen(&self) -> Result<String> {
        self.call(&["exec-out", "uiautomator", "dump", "/dev/tty"], b"")
    }
    fn tap(&self, (x, y): (i32, i32)) -> Result<()> {
        self.call(
            &["shell", "input", "tap", &x.to_string(), &y.to_string()],
            b"",
        )?;
        Ok(())
    }
    fn keyboard(&self) -> Result<Option<i32>> {
        static VISIBLE: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new("isVisible=(true|false)").unwrap());
        static REGION: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"touchable region=SkRegion\(\(-?\d+,(-?\d+),-?\d+,-?\d+\)\)").unwrap()
        });
        let text = self.call(&["shell", "dumpsys", "window", "InputMethod"], b"")?;
        let states = VISIBLE
            .find_iter(&text)
            .map(|s| s.as_str())
            .collect::<Vec<_>>();
        match states.as_slice() {
            ["isVisible=false"] => return Ok(None),
            ["isVisible=true"] => {}
            _ => return Err(COVERED),
        }
        let mut areas = REGION.captures_iter(&text);
        let y = areas.next().ok_or(COVERED)?[1]
            .parse()
            .map_err(|_| COVERED)?;
        if areas.next().is_some() {
            return Err(COVERED);
        }
        Ok(Some(y))
    }
}

pub(super) fn approve(
    browser: &mut Browser,
    account: &str,
    args: &clap::ArgMatches,
) -> Result<&'static str> {
    let adb = args.get_one::<String>("adb").map_or("adb", String::as_str);
    let host = args.get_one::<String>("host").map(String::as_str);
    static ADB: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(r"^(?:~/|/)?[a-zA-Z0-9_.][a-zA-Z0-9_./-]*$").unwrap()
    });
    static HOST: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new("^[a-zA-Z0-9][a-zA-Z0-9._-]*$").unwrap());
    if !ADB.is_match(adb) || host.is_some_and(|s| !HOST.is_match(s)) {
        return Err(DEVICE);
    }
    let device = Device { adb, host };
    let page = challenge(browser, account, NUMBER, &[ORIGIN, LIVE])?;
    let number = page["number"]
        .as_str()
        .filter(|s| matches!(s.len(), 2 | 3) && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(NUMBER)?;
    if device.call(&["emu", "avd", "name"], b"")?.lines().next() != Some("authenticator") {
        return Err("AUTHENTICATOR_WRONG_DEVICE");
    }
    device.tap(Prompt::parse(&device.screen()?)?.target(account, None, None)?)?;
    device.call(
        &["shell", r#"read -r n; input text "$n""#],
        format!("{number}\n").as_bytes(),
    )?;
    if challenge(browser, account, NUMBER, &[ORIGIN, LIVE])? != page {
        return Err(NUMBER);
    }
    let keyboard = device.keyboard()?;
    let target = Prompt::parse(&device.screen()?)?.target(account, Some(number), keyboard)?;
    device.tap(target).map_err(|_| UNKNOWN)?;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if Prompt::parse(&device.screen().map_err(|_| UNKNOWN)?)
            .map_err(|_| UNKNOWN)?
            .complete()?
        {
            return Ok("AUTHENTICATOR_APPROVED");
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(UNKNOWN)
}
