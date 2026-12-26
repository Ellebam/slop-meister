use super::*;
use crate::browser::input::exchange;
use prompt::{COVERED, MISSING, PERSONAL, Prompt, WORK};
use regex::Regex;
use std::process::Command;
use std::time::{Duration, Instant};

const DEVICE: &str = "AUTHENTICATOR_DEVICE_ERROR";
const NUMBER: &str = "AUTHENTICATOR_NO_MATCH_NUMBER";
const CODE: &str = "AUTHENTICATOR_NO_REQUEST_CODE";
const UNKNOWN: &str = "AUTHENTICATOR_UNCONFIRMED";

/// Android's whole answer when the phone has no keyboard window. A shorter one proves nothing.
const NO_KEYBOARD: [&str; 2] = [
    "Bad window command, or no windows match: InputMethod",
    "Use -h for help.",
];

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
    fn check(&self) -> Result<()> {
        let name = self.call(&["emu", "avd", "name"], b"")?;
        if name.lines().next() != Some("authenticator") {
            return Err("AUTHENTICATOR_WRONG_DEVICE");
        }
        Ok(())
    }
    /// The activity on top, and how many request screens are open anywhere on the phone.
    fn activity(&self) -> Result<(bool, usize)> {
        static TOP: std::sync::LazyLock<Regex> =
            std::sync::LazyLock::new(|| Regex::new(r"(?m)^ *topResumedActivity=(.*)$").unwrap());
        static OPEN: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"ActivityRecord\{(\S+) u\d+ com\.azure\.authenticator/\S*\.(?:MsaSession|MfaAuthDialog)Activity t\d+\}").unwrap()
        });
        static PERSONAL: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
            Regex::new(r"^ActivityRecord\{\S+ u\d+ com\.azure\.authenticator/\.ui\.ngc\.msa\.MsaSessionActivity t\d+\}\r?$").unwrap()
        });
        let text = self.call(&["shell", "dumpsys", "activity", "activities"], b"")?;
        let top = TOP.captures_iter(&text).map(|c| c.extract::<1>().1[0]);
        let mut open = OPEN
            .captures_iter(&text)
            .map(|c| c.extract::<1>().1[0])
            .collect::<Vec<_>>();
        open.sort_unstable();
        open.dedup();
        let personal = match top.collect::<Vec<_>>().as_slice() {
            [] => return Err(MISSING),
            [one] => PERSONAL.is_match(one),
            _ => false,
        };
        Ok((personal, open.len()))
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
    /// `typed` says that a field was in use, so a keyboard window must exist.
    fn keyboard(&self, typed: bool) -> Result<Option<i32>> {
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
            // Android names no window and a state in one answer only when something is wrong.
            [_, ..] if !typed && text.contains(NO_KEYBOARD[0]) => return Err(COVERED),
            ["isVisible=false"] => return Ok(None),
            ["isVisible=true"] => {}
            [] if !typed && text.lines().eq(NO_KEYBOARD) => return Ok(None),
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

/// The code of a personal request. Only the known sentence of the page counts. Its end can name a
/// purpose in ordinary words, never a second code, an address or another sentence.
fn request_code(sentence: &str) -> Option<&str> {
    static SENTENCE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
        Regex::new(concat!(
            "^Approve request ([A-Z0-9]{4,8}) on your Microsoft Authenticator app",
            r"(?: to(?: (?:I|[A-Z]?[a-z]+)(?:['’-][a-z]+)*)+)?\.$"
        ))
        .unwrap()
    });
    Some(SENTENCE.captures(sentence)?.get(1)?.as_str())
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
    if page["origin"] == LIVE {
        return personal(browser, account, &device, &page);
    }
    let number = page["number"]
        .as_str()
        .filter(|s| matches!(s.len(), 2 | 3) && s.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(NUMBER)?;
    device.check()?;
    device.tap(Prompt::parse(&device.screen()?, WORK)?.target(account, None, None)?)?;
    device.call(
        &["shell", r#"read -r n; input text "$n""#],
        format!("{number}\n").as_bytes(),
    )?;
    if challenge(browser, account, NUMBER, &[ORIGIN])? != page {
        return Err(NUMBER);
    }
    let keyboard = device.keyboard(true)?;
    let target = Prompt::parse(&device.screen()?, WORK)?.target(account, Some(number), keyboard)?;
    device.tap(target).map_err(|_| UNKNOWN)?;
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        if Prompt::parse(&device.screen().map_err(|_| UNKNOWN)?, WORK)
            .map_err(|_| UNKNOWN)?
            .complete()?
        {
            return Ok("AUTHENTICATOR_APPROVED");
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    Err(UNKNOWN)
}

/// A personal request has a code to compare and no number to type.
fn personal(
    browser: &mut Browser,
    account: &str,
    device: &Device,
    page: &Value,
) -> Result<&'static str> {
    let code = page["number"].as_str().and_then(request_code).ok_or(CODE)?;
    // The phone must show the address exactly as the page does.
    let shown = page["account"].as_str().ok_or(ACCOUNT)?;
    let request = |keyboard| {
        if device.activity()? != (true, 1) {
            return Err(MISSING);
        }
        Prompt::parse(&device.screen()?, PERSONAL)?.personal(shown, code, keyboard)
    };
    device.check()?;
    request(None)?;
    let keyboard = device.keyboard(false)?;
    if challenge(browser, account, CODE, &[LIVE])? != *page {
        return Err(CODE);
    }
    device.tap(request(keyboard)?).map_err(|_| UNKNOWN)?;
    let mut moved = || look(browser, UNKNOWN).is_ok_and(|now| now["number"] != page["number"]);
    let pause = || std::thread::sleep(Duration::from_secs(1));
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let screen = device.screen().map_err(|_| UNKNOWN)?;
        let closed = Prompt::parse(&screen, PERSONAL)
            .map_err(|_| UNKNOWN)?
            .closed()
            && device.activity().map_err(|_| UNKNOWN)?.1 == 0;
        // The phone alone proves no approval, so the page must have moved on too. The second look
        // keeps a page that only draws itself again from counting.
        if closed && moved() {
            pause();
            if moved() {
                return Ok("AUTHENTICATOR_APPROVED");
            }
        }
        pause();
    }
    Err(UNKNOWN)
}
#[test]
fn takes_only_a_whole_code_from_the_known_sentence() {
    let known = "Approve request K7XQ2 on your Microsoft Authenticator app to access sensitive information.";
    let ending = |end: &str| known.replace(" to access sensitive information.", end);
    for end in [
        " to access sensitive information.",
        ".",
        " to sign in to your Microsoft account.",
        " to confirm I started this sign-in.",
    ] {
        assert_eq!(request_code(&ending(end)), Some("K7XQ2"), "{end}");
    }
    for end in [
        "",
        " to",
        " to.",
        " now.",
        " to sign in",
        " to replace K7XQ3.",
        " to replace ABCDE.",
        " to sign in. Or use another way.",
        " to sign in..",
        " to sign in as tester@example.test.",
        " to sign in at example.test.",
        " to sign in\nnow.",
    ] {
        assert_eq!(request_code(&ending(end)), None, "{end}");
    }
    for code in [
        "",
        "K7X",
        "k7xq2",
        "K7 XQ2",
        "K7-XQ2",
        "K7XQ2 K7XQ2",
        "K7XQ2K7XQ",
        "\u{212a}7XQ2",
    ] {
        assert_eq!(request_code(&known.replace("K7XQ2", code)), None, "{code}");
    }
    for text in [
        "K7XQ2".into(),
        format!("Not you? {known}"),
        format!("{known} Or K7XQ3."),
        format!("{known}\n"),
        known.replace("Approve", "Deny"),
        known.replace("Microsoft ", ""),
    ] {
        assert_eq!(request_code(&text), None, "{text}");
    }
}
