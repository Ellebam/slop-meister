mod device;
mod prompt;
use slop_core::Command;

pub const COMMANDS: &[Command] = &[
    Command {
        path: &["authenticator", "approve"],
        flags: &[("account", 1), ("host", 1), ("adb", 1)],
    },
    Command {
        path: &["authenticator", "code"],
        flags: &[("account", 1), ("host", 1), ("adb", 1)],
    },
];

use crate::browser::Browser;
use serde_json::{Value, json};
use std::process::ExitCode;
const FOREIGN: &str = "AUTHENTICATOR_FOREIGN_STATE";
const ACCOUNT: &str = "AUTHENTICATOR_WRONG_ACCOUNT";
const PAGE: &str = "AUTHENTICATOR_NO_CODE_PAGE";
const ORIGIN: &str = "https://login.microsoftonline.com";
/// The page of personal accounts. Only `approve` accepts it.
const LIVE: &str = "https://login.live.com";
type Result<T> = std::result::Result<T, &'static str>;

// Restrict the read to the sign-in page and its displayed account. Never return page text
// or a driver diagnostic to the caller. The personal page counts only what it draws, and only once.
const READ: &str = r##"() => {
    const first = names => document.querySelector(names);
    const once = names => document.querySelectorAll(names).length === 1
        && first(names).getClientRects().length ? first(names) : null;
    const [find, account, number] = {
        "https://login.microsoftonline.com": [first, "#displayName, #userDisplayName", "#idRichContext_DisplaySign"],
        "https://login.live.com": [once, "#bannerText", '[data-testid="description"]'],
    }[location.origin] ?? [];
    return JSON.stringify(!find ? {} : {
        origin: location.origin, path: location.pathname,
        account: find(account)?.innerText?.trim(),
        field: !!first("#idTxtBx_SAOTCC_OTC"),
        number: find(number)?.innerText?.trim()
    });
}"##;

fn look(browser: &mut Browser, refusal: &'static str) -> Result<Value> {
    let out = browser.page(&["eval", READ]).map_err(|_| refusal)?;
    let raw = out
        .split_once("### Result\n")
        .and_then(|(_, s)| s.split_once("\n###"))
        .ok_or(refusal)?
        .0;
    let encoded: String = serde_json::from_str(raw).map_err(|_| refusal)?;
    serde_json::from_str(&encoded).map_err(|_| refusal)
}
fn challenge(
    browser: &mut Browser,
    account: &str,
    refusal: &'static str,
    origins: &[&str],
) -> Result<Value> {
    let page = look(browser, refusal)?;
    if !origins.iter().any(|origin| page["origin"] == *origin)
        || page["path"]
            .as_str()
            .is_none_or(|s| !s.starts_with('/') || s.contains(['?', '#']))
    {
        return Err(refusal);
    }
    if !page["account"]
        .as_str()
        .is_some_and(|s| s.eq_ignore_ascii_case(account))
    {
        return Err(ACCOUNT);
    }
    Ok(page)
}
fn code(browser: &mut Browser, account: &str) -> Result<&'static str> {
    let page = challenge(browser, account, PAGE, &[ORIGIN])?;
    if page["field"] != true {
        return Err(PAGE);
    }
    let step=json!({"url":format!("{ORIGIN}{}",page["path"].as_str().ok_or(PAGE)?),
        "fields":[["#idTxtBx_SAOTCC_OTC","BROWSER_LOGIN_OTP"]],"submit":"#idSubmit_SAOTCC_Continue"}).to_string();
    match browser.steps(&[&step], true, None) {
        Ok(v) if v["result"] == "BROWSER_LOGIN_SUBMITTED" => Ok("AUTHENTICATOR_CODE_ENTERED"),
        Ok(v) if v["phase"] == "preflight" => Err("AUTHENTICATOR_CODE_NOT_ENTERED"),
        Err("BROWSER_CREDENTIAL_UNRESOLVED" | "BROWSER_OTP_REFUSED") => {
            Err("AUTHENTICATOR_CODE_NOT_ENTERED")
        }
        _ => Err("AUTHENTICATOR_CODE_UNCONFIRMED"),
    }
}
fn dispatch(action: &str, args: &clap::ArgMatches) -> Result<&'static str> {
    let mut operands = args
        .get_many::<std::ffi::OsString>("operands")
        .ok_or(FOREIGN)?;
    let state = operands.next().and_then(|s| s.to_str()).ok_or(FOREIGN)?;
    if operands.next().is_some() || std::env::var_os("SLOPMEISTER_SESSION_WORKSPACE").is_none() {
        return Err(FOREIGN);
    }
    let mut accounts = args.get_many::<String>("account").ok_or(ACCOUNT)?;
    let account = accounts
        .next()
        .filter(|s| !s.is_empty() && s.len() <= 320 && !s.contains(char::is_whitespace))
        .ok_or(ACCOUNT)?;
    if accounts.next().is_some() {
        return Err(ACCOUNT);
    }
    let mut browser = Browser::open(state).map_err(|_| FOREIGN)?;
    if action == "code" {
        code(&mut browser, account)
    } else {
        device::approve(&mut browser, account, args)
    }
}
pub fn run(action: &str, args: &clap::ArgMatches) -> ExitCode {
    let result = dispatch(action, args);
    println!("{}", json!({"result":result.unwrap_or_else(|e|e)}));
    ExitCode::from(u8::from(result.is_err()))
}
