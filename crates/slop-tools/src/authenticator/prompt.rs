use super::*;
use regex::Regex;
use std::{collections::BTreeMap, sync::LazyLock};

static ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"^([a-zA-Z0-9_:-]+)="([^"<]*)""#).unwrap());
static BOUNDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\[([0-9]{1,5}),([0-9]{1,5})\]\[([0-9]{1,5}),([0-9]{1,5})\]$").unwrap()
});

pub(super) const MISSING: &str = "AUTHENTICATOR_NO_PROMPT";
pub(super) const COVERED: &str = "AUTHENTICATOR_KEYBOARD_COVERS";
const SCREEN: &str = "AUTHENTICATOR_NO_SCREEN";
const TITLE: &str = "titleTextView";
const FIELD: &str = "auth_enter_correct_num_text_input";
const YES: &str = "positiveButton";
const MESSAGE: &str = "auth_message_text_view";
/// The controls of a request with a number, for a work account.
pub(super) const WORK: &[&str] = &[TITLE, MESSAGE, FIELD, YES];
// PLACEHOLDER: nobody has seen the personal screen yet. These names exist on no phone, so every
// personal request ends with a refusal.
const OWNER: &str = "PLACEHOLDER_account";
const CODE: &str = "PLACEHOLDER_code";
const APPROVE: &str = "PLACEHOLDER_approve";
/// The controls of a request with a code, for a personal account.
pub(super) const PERSONAL: &[&str] = &[OWNER, CODE, APPROVE];
type Node<'a> = BTreeMap<&'a str, &'a str>;

pub(super) struct Prompt<'a> {
    controls: BTreeMap<&'a str, Node<'a>>,
    app: bool,
}
impl<'a> Prompt<'a> {
    // Accept only Android's hierarchy of node tags. Reject ambiguous attributes,
    // extra packages and repeated controls before interpreting any coordinates.
    pub(super) fn parse(text: &'a str, names: &[&str]) -> Result<Self> {
        let (_, body) = text.split_once("<?xml").ok_or(SCREEN)?;
        let (_, body) = body.split_once("?>").ok_or(SCREEN)?;
        let (header, mut body) = body
            .trim_start()
            .strip_prefix("<hierarchy")
            .and_then(|s| s.split_once('>'))
            .ok_or(SCREEN)?;
        if header.contains('<') {
            return Err(SCREEN);
        }
        let attr = &*ATTR;
        let mut depth = 0;
        let mut app = true;
        let mut found = false;
        let mut controls = BTreeMap::new();
        loop {
            body = body.trim_start();
            if let Some(tail) = body.strip_prefix("</hierarchy>") {
                if depth != 0 || !found || tail.contains('<') {
                    return Err(SCREEN);
                }
                return Ok(Self { controls, app });
            }
            if let Some(rest) = body.strip_prefix("</node>") {
                if depth == 0 {
                    return Err(SCREEN);
                }
                depth -= 1;
                body = rest;
                continue;
            }
            body = body.strip_prefix("<node ").ok_or(SCREEN)?;
            found = true;
            let mut node = Node::new();
            loop {
                body = body.trim_start();
                if let Some(rest) = body.strip_prefix("/>") {
                    body = rest;
                    break;
                }
                if let Some(rest) = body.strip_prefix('>') {
                    body = rest;
                    depth += 1;
                    break;
                }
                let (raw, [key, value]) = attr.captures(body).ok_or(SCREEN)?.extract();
                if node.insert(key, value).is_some() {
                    return Err(SCREEN);
                }
                body = &body[raw.len()..];
            }
            app &= node.get("package") == Some(&"com.azure.authenticator");
            if let Some(id) = node
                .get("resource-id")
                .and_then(|v| v.strip_prefix("com.azure.authenticator:id/"))
                && names.contains(&id)
                && controls.insert(id, node).is_some()
            {
                return Err(MISSING);
            }
        }
    }
    /// Nothing of the request is left on the screen.
    pub(super) fn closed(&self) -> bool {
        self.controls.is_empty()
    }
    pub(super) fn complete(&self) -> Result<bool> {
        if self.controls.contains_key(TITLE) {
            return Ok(false);
        }
        if !self.app {
            return Err("AUTHENTICATOR_LOCKED");
        }
        Ok(true)
    }
    pub(super) fn target(
        &self,
        account: &str,
        number: Option<&str>,
        keyboard: Option<i32>,
    ) -> Result<(i32, i32)> {
        if !self.app || self.controls.len() != 4 {
            return Err(MISSING);
        }
        let message = self.controls[MESSAGE]
            .get("text")
            .ok_or(ACCOUNT)?
            .replace("&#10;", "\n")
            .replace("&#xA;", "\n");
        if !message
            .lines()
            .next_back()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case(account))
        {
            return Err(ACCOUNT);
        }
        let key = if let Some(value) = number {
            if self.controls[FIELD].get("text") != Some(&value)
                || self.controls[YES].get("enabled") != Some(&"true")
            {
                return Err("AUTHENTICATOR_INPUT_UNCONFIRMED");
            }
            YES
        } else {
            FIELD
        };
        self.point(key, keyboard)
    }
    /// Where to press, once the screen shows exactly this account and this code.
    pub(super) fn personal(
        &self,
        account: &str,
        code: &str,
        keyboard: Option<i32>,
    ) -> Result<(i32, i32)> {
        if !self.app || self.controls.len() != PERSONAL.len() {
            return Err(MISSING);
        }
        let text = |id| self.controls[id].get("text").copied().unwrap_or_default();
        if !text(OWNER).eq_ignore_ascii_case(account) {
            return Err(ACCOUNT);
        }
        if text(CODE) != code {
            return Err("AUTHENTICATOR_WRONG_REQUEST_CODE");
        }
        if self.controls[APPROVE].get("enabled") != Some(&"true") {
            return Err("AUTHENTICATOR_BUTTON_DISABLED");
        }
        self.point(APPROVE, keyboard)
    }
    fn point(&self, key: &str, keyboard: Option<i32>) -> Result<(i32, i32)> {
        let rect = self.controls[key].get("bounds").ok_or(SCREEN)?;
        let (_, coords) = BOUNDS.captures(rect).ok_or(SCREEN)?.extract();
        let [left, top, right, bottom] = coords.map(|v| v.parse::<i32>().unwrap());
        let bottom = keyboard.map_or(bottom, |k| bottom.min(k.saturating_sub(4)));
        if right <= left || bottom < top + 8 {
            return Err(COVERED);
        }
        Ok(((left + right) / 2, (top + bottom) / 2))
    }
}
#[test]
fn rejects_partial_and_mixed_screen_data() {
    for raw in [
        "",
        "<?xml?><hierarchy></hierarchy>",
        r#"<?xml?><hierarchy><node package="a" package="b"/></hierarchy>"#,
        "<?xml?><hierarchy><node ></hierarchy>",
    ] {
        assert!(Prompt::parse(raw, WORK).is_err());
    }
    let raw = r#"<?xml?><hierarchy><node package="other"/></hierarchy>"#;
    assert_eq!(
        Prompt::parse(raw, WORK).unwrap().complete(),
        Err("AUTHENTICATOR_LOCKED")
    );
}
