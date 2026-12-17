use crate::{
    WEB,
    board::{Result, web::single},
    receive::{host, snapshot::text},
};
use hyper::{Request, body::Incoming};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use slop_core::api::hex;
use std::{env, path::PathBuf, sync::LazyLock};

static BOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-zA-Z][a-zA-Z0-9_-]{0,63}$").unwrap());
static PROJECT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new("^[a-z0-9][a-z0-9._-]{0,63}$").unwrap());

pub(super) struct Config {
    pub nodes: Vec<String>,
    pub dir: PathBuf,
    pub labels: Value,
    pub client: Value,
    pub local: String,
    pub sites: Vec<String>,
    pub policy: String,
    pub digest: String,
    pub index: String,
}

fn table(key: &str) -> Result<Value> {
    let obj: Value = serde_json::from_str(&env::var(key).unwrap_or_else(|_| "{}".into()))?;
    if !obj.is_object() {
        return Err("settings".into());
    }
    Ok(obj)
}
fn site(value: &str, hosted: bool) -> Result<()> {
    let url = value.parse::<hyper::Uri>()?;
    let domain = url.host().ok_or("host")?;
    if (url.scheme_str() != Some("https")
        && (hosted || url.scheme_str() != Some("http") || domain != "127.0.0.1"))
        || !domain
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".-".contains(&b))
        || value
            != format!(
                "{}://{}",
                url.scheme_str().unwrap_or_default(),
                url.authority().ok_or("authority")?
            )
        || url
            .authority()
            .is_none_or(|a| a.as_str() != domain && url.port_u16().is_none())
    {
        return Err("origin".into());
    }
    Ok(())
}

impl Config {
    pub fn new(port: u16) -> Result<Self> {
        let local = format!("127.0.0.1:{port}");
        let mut nodes = vec![];
        let senders = env::var("IKARUS_SENDERS").unwrap_or_default();
        let viewer = env::var("IKARUS_HOST")?;
        for name in senders
            .split(',')
            .filter(|_| !senders.is_empty())
            .chain([viewer.as_str()])
        {
            if !host(name) || nodes.iter().any(|n| n == name) || nodes.len() >= 32 {
                return Err("host list".into());
            }
            nodes.push(name.to_owned())
        }
        let labels = table("IKARUS_LABELS")?;
        for (k, v) in labels.as_object().into_iter().flatten() {
            if !host(k)
                || !(1..=40).contains(&text(v).chars().count())
                || text(v).chars().any(|c| c.is_ascii_control())
            {
                return Err("label".into());
            }
        }
        let colours = table("IKARUS_COLOURS")?;
        let oversees = table("IKARUS_OVERSEES")?;
        for (k, v) in colours.as_object().into_iter().flatten() {
            if !BOT.is_match(k)
                || k != &k.to_ascii_lowercase()
                || v.as_u64().is_none_or(|i| i >= 11)
            {
                return Err("colour".into());
            }
        }
        for (k, v) in oversees.as_object().into_iter().flatten() {
            let rows = v.as_array().ok_or("projects")?;
            if !BOT.is_match(k)
                || !(2..=20).contains(&rows.len())
                || rows
                    .iter()
                    .enumerate()
                    .any(|(i, x)| !PROJECT.is_match(text(x)) || rows[..i].contains(x))
            {
                return Err("projects".into());
            }
        }
        let dir = match env::var_os("IKARUS_STATE_DIR") {
            Some(path) => PathBuf::from(path),
            None => PathBuf::from(env::var_os("HOME").ok_or("home")?).join(".local/state/ikarus"),
        };
        if !dir.is_absolute() || dir.symlink_metadata().is_ok_and(|m| !m.is_dir()) {
            return Err("state".into());
        }
        let origin = env::var("IKARUS_ORIGIN").unwrap_or_default();
        let hosted = !origin.is_empty();
        let mut sites = vec![if hosted {
            site(&origin, true)?;
            origin
        } else {
            format!("http://{local}")
        }];
        if let Ok(alias) = env::var("IKARUS_SERVICE_ORIGIN") {
            site(&alias, true)?;
            sites.push(alias)
        }
        let board = env::var("IKARUS_BOARD_ORIGIN")
            .ok()
            .filter(|v| !v.is_empty());
        if let Some(b) = &board {
            site(b, hosted)?
        }
        let policy = format!(
            "default-src 'self'; script-src 'self'; style-src 'self'; connect-src 'self'{}; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
            board.as_ref().map(|b| format!(" {b}")).unwrap_or_default()
        );
        let client = json!({"board":board,"colours":colours,"oversees":oversees});
        let mut hash = Sha256::new();
        for asset in WEB
            .iter()
            .filter(|a| a.name.starts_with("ikarus/") || a.name.starts_with("dil/"))
        {
            hash.update(asset.name);
            hash.update(asset.digest)
        }
        let digest = hex::encode(&hash.finalize());
        let base = format!("./v/{}/", &digest[..12]);
        let html = WEB
            .iter()
            .find(|a| a.name == "ikarus/index.html")
            .ok_or("index")?;
        let index = std::str::from_utf8(html.raw)?.replace("./", &base);
        Ok(Self {
            nodes,
            dir,
            labels,
            client,
            local,
            sites,
            policy,
            digest,
            index,
        })
    }

    pub fn allows(&self, req: &Request<Incoming>, control: bool) -> Result<bool> {
        let h = req.headers();
        let host = single(h, "host")?.ok_or("host")?;
        let origin = single(h, "origin")?;
        let site = single(h, "sec-fetch-site")?;
        if h.contains_key("tailscale-funnel-request") || req.uri().authority().is_some() {
            return Ok(false);
        }
        if control {
            return Ok(host == self.local
                && origin.is_none()
                && site.is_none()
                && !h.keys().any(|k| {
                    k.as_str().starts_with("x-forwarded-")
                        || k.as_str().starts_with("tailscale-")
                        || k == "forwarded"
                }));
        }
        let matches = |s: &String| {
            s.split_once("://")
                .is_some_and(|(_, authority)| authority == host)
        };
        if req.method() == "POST" {
            return Ok(self
                .sites
                .iter()
                .any(|s| matches(s) && origin == Some(s.as_str()))
                && site.is_none_or(|v| v == "same-origin")
                && single(h, "content-type")?.is_some_and(|ct| {
                    ct.split(';')
                        .next()
                        .unwrap_or("")
                        .trim()
                        .eq_ignore_ascii_case("application/json")
                }));
        }
        let nav = req.uri().path() == "/"
            && single(h, "sec-fetch-mode")? == Some("navigate")
            && single(h, "sec-fetch-dest")? == Some("document");
        // Only this static script is loaded from the opaque document.
        let runtime = req.method() == "GET"
            && req.uri().path() == crate::board::dil::RENDERER
            && req.uri().query().is_none()
            && single(h, "sec-fetch-dest")? == Some("script")
            && single(h, "sec-fetch-mode")? == Some("no-cors");
        Ok((host == self.local || self.sites.iter().any(matches))
            && origin.is_none_or(|o| self.sites.iter().any(|s| s == o))
            && (!matches!(site, Some("cross-site" | "same-site")) || nav || runtime))
    }
}
