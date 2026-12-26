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
const TITLE: &str = "com.azure.authenticator:id/titleTextView";
const FIELD: &str = "com.azure.authenticator:id/auth_enter_correct_num_text_input";
const YES: &str = "com.azure.authenticator:id/positiveButton";
const MESSAGE: &str = "com.azure.authenticator:id/auth_message_text_view";
/// The controls of a request with a number, for a work account.
pub(super) const WORK: &[&str] = &[TITLE, MESSAGE, FIELD, YES];
// Three of these names are in every Android dialog, so they count only with the package, the
// activity, the whole title and the account.
const QUESTION: &str = "android:id/alertTitle";
const OWNER: &str = "com.azure.authenticator:id/auth_message";
const APPROVE: &str = "android:id/button1";
const DENY: &str = "android:id/button2";
/// The controls of a request with a code, for a personal account.
pub(super) const PERSONAL: &[&str] = &[QUESTION, OWNER, APPROVE, DENY];
type Node<'a> = BTreeMap<&'a str, &'a str>;

pub(super) struct Prompt<'a> {
    controls: BTreeMap<&'a str, Node<'a>>,
    app: bool,
    texts: usize,
    last: Option<&'a str>,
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
        let mut texts = 0;
        let mut last = None;
        let mut controls = BTreeMap::new();
        loop {
            body = body.trim_start();
            if let Some(tail) = body.strip_prefix("</hierarchy>") {
                if depth != 0 || !found || tail.contains('<') {
                    return Err(SCREEN);
                }
                return Ok(Self {
                    controls,
                    app,
                    texts,
                    last,
                });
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
            let shown = |key| node.get(key).is_some_and(|text| !text.is_empty());
            texts += usize::from(shown("text") || shown("content-desc"));
            last = node.get("resource-id").copied();
            if let Some(id) = last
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
        let message = self.controls[MESSAGE].get("text").ok_or(ACCOUNT)?;
        let message = unfold(message);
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
        // A text beside these four means another screen or a second request. What comes after the
        // button is drawn over it.
        let count = PERSONAL.len();
        if !self.app
            || self.controls.len() != count
            || self.texts != count
            || self.last != Some(APPROVE)
        {
            return Err(MISSING);
        }
        let text = |id| self.controls[id].get("text").copied().unwrap_or_default();
        let shown = text(QUESTION)
            .strip_prefix("Approve sign-in request ")
            .and_then(|s| s.strip_suffix('?'))
            .ok_or(MISSING)?;
        if text(APPROVE) != "APPROVE" || text(DENY) != "DENY" {
            return Err(MISSING);
        }
        if unfold(text(OWNER)).replace("&amp;", "&") != format!("Microsoft\n{account}") {
            return Err(ACCOUNT);
        }
        if shown != code {
            return Err("AUTHENTICATOR_WRONG_REQUEST_CODE");
        }
        if ["enabled", "clickable"].map(|key| self.controls[APPROVE].get(key)) != [Some(&"true"); 2]
        {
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
/// The phone writes the line breaks of a text as XML references.
fn unfold(text: &str) -> String {
    text.replace("&#10;", "\n").replace("&#xA;", "\n")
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
