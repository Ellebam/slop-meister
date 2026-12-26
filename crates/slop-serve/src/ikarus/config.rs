use crate::{
    Asset, WEB,
    board::{Result, dil, web::single},
    receive::{
        host,
        snapshot::{iso, now, text},
    },
};
use flate2::bufread::GzDecoder;
use hyper::{Request, body::Incoming};
use regex::Regex;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use slop_core::api::hex;
use std::{collections::BTreeMap, env, io::Read, path::PathBuf, sync::LazyLock};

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
    pub version: Value,
    pub prefix: String,
    pub index: String,
}

fn table(key: &str) -> Result<Value> {
    let obj: Value = serde_json::from_str(&env::var(key).unwrap_or_else(|_| "{}".into()))?;
    if !obj.is_object() {
        return Err("settings".into());
    }
    Ok(obj)
}

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\P{C}{1,40}$").unwrap());

// The names that a person reads for the planets, by planet key. The key stays the name in every other place.
// The reason goes to the log here, because a service that fails to start only says that a setting is wrong.
pub(crate) fn planets() -> Result<Value> {
    let names = env::var("IKARUS_PLANETS").unwrap_or_default();
    check_planets(&names).map_err(|why| {
        eprintln!("Invalid IKARUS_PLANETS: {why}");
        "planets".into()
    })
}

// Two planets that read the same are refused, in capitals too, because the map writes capitals.
fn check_planets(names: &str) -> std::result::Result<Value, String> {
    let names = if names.is_empty() { "{}" } else { names };
    let table = serde_json::from_str::<Value>(names)
        .ok()
        .filter(Value::is_object)
        .ok_or("it is no JSON object from planet key to display name.")?;
    let mut seen = BTreeMap::new();
    for (key, name) in table.as_object().into_iter().flatten() {
        if !PROJECT.is_match(key) {
            return Err(format!("{key:?} is no planet key."));
        }
        let name = text(name);
        if name != name.trim() || !NAME.is_match(name) {
            return Err(format!(
                "the display name of planet {key:?} must have 1 to 40 visible characters and no space at its ends."
            ));
        }
        let same = name.to_lowercase().to_uppercase().to_lowercase();
        if let Some(first) = seen.insert(same.clone(), key) {
            return Err(format!(
                "the planets {first:?} and {key:?} have the same display name {name:?}."
            ));
        }
        if same != *key && table.get(&same).is_some() {
            return Err(format!(
                "the display name {name:?} of planet {key:?} is the key of the planet {same:?}."
            ));
        }
    }
    // Only a server that has the setting sends it, so every other answer stays as it was.
    Ok(if seen.is_empty() { Value::Null } else { table })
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

// These bytes never change after startup. Check both encodings before reporting their identity.
fn release(assets: &[Asset], renderer: &[u8]) -> Result<(String, bool)> {
    let mut hash = Sha256::new();
    let mut intact = true;
    for asset in assets
        .iter()
        .filter(|a| a.name.starts_with("ikarus/") || a.name.starts_with("dil/"))
    {
        let digest = hex::sha256(asset.raw);
        hash.update(asset.name);
        hash.update(&digest);
        let mut decoded = Vec::new();
        let mut gzip = GzDecoder::new(asset.gzip);
        intact &= digest == asset.digest
            && gzip
                .by_ref()
                .take(asset.raw.len() as u64 + 1)
                .read_to_end(&mut decoded)
                .is_ok()
            && decoded == asset.raw
            && gzip.into_inner().is_empty();
    }
    // The shared renderer is shipped as a separate, pinned gzip file.
    let pins: Value = serde_json::from_str(include_str!("../../../../host/dil/hashes.json"))?;
    let digest = hex::sha256(renderer);
    intact &= pins["hashes"]["host/dil/bloom.js.gz"] == digest;
    hash.update(dil::RENDERER);
    hash.update(digest);
    Ok((hex::encode(&hash.finalize()), intact))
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
        let mut client = json!({"board":board,"colours":colours,"oversees":oversees});
        let planets = planets()?;
        if !planets.is_null() {
            client["planets"] = planets;
        }
        let (_, renderer) = dil::asset(dil::RENDERER).ok_or("renderer")?;
        let (digest, integrity) = release(WEB, renderer)?;
        let version = json!({
            "revision": &digest[..40], "content": digest,
            "integrity": integrity, "checkedAt": iso(now())
        });
        let prefix = format!("/v/{}/", &digest[..12]);
        let html = WEB
            .iter()
            .find(|a| a.name == "ikarus/index.html")
            .ok_or("index")?;
        let index = std::str::from_utf8(html.raw)?.replace("./", &format!(".{prefix}"));
        Ok(Self {
            nodes,
            dir,
            labels,
            client,
            local,
            sites,
            policy,
            version,
            prefix,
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

#[test]
fn damaged_viewer_assets_fail_integrity() {
    let (_, renderer) = crate::board::dil::asset(crate::board::dil::RENDERER).unwrap();
    let file = WEB.iter().find(|a| a.name == "ikarus/app.mjs").unwrap();
    let mut asset = Asset { ..*file };
    let check = |file: &Asset, bytes: &[u8]| release(std::slice::from_ref(file), bytes).unwrap().1;
    assert!(check(&asset, renderer));
    assert!(!check(&asset, b"wrong renderer"));
    asset.digest = "wrong digest";
    assert!(!check(&asset, renderer));
    asset.digest = file.digest;
    asset.raw = b"wrong script";
    assert!(!check(&asset, renderer));
    asset.raw = file.raw;
    asset.gzip = WEB
        .iter()
        .find(|a| a.name == "ikarus/style.css")
        .unwrap()
        .gzip;
    assert!(!check(&asset, renderer));
}

#[test]
fn planets_that_read_the_same_are_refused() {
    let no = |names: &str, why: &str| assert_eq!(check_planets(names).unwrap_err(), why, "{names}");
    for same in ["Ikarus", "IKARUS"] {
        let names = json!({"garden":"Ikarus","shed":same}).to_string();
        let why =
            format!("the planets \"garden\" and \"shed\" have the same display name {same:?}.");
        no(&names, &why);
    }
    no(
        r#"{"garden":"Straße","shed":"Strasse"}"#,
        "the planets \"garden\" and \"shed\" have the same display name \"Strasse\".",
    );
    no(
        r#"{"garden":"Shed","shed":"Barn"}"#,
        "the display name \"Shed\" of planet \"garden\" is the key of the planet \"shed\".",
    );
    no(
        r#"{"garden":"Straße","shed":"STRAẞE"}"#,
        "the planets \"garden\" and \"shed\" have the same display name \"STRAẞE\".",
    );
    no(
        r#"{"garden":"Straße","strasse":"Barn"}"#,
        "the display name \"Straße\" of planet \"garden\" is the key of the planet \"strasse\".",
    );
    for names in ["[]", "1", "{"] {
        no(
            names,
            "it is no JSON object from planet key to display name.",
        );
    }
    no(r#"{"Garden":"x"}"#, "\"Garden\" is no planet key.");
    let long = "x".repeat(41);
    for name in ["", " x", "x ", "a\nb", "a\u{202e}b", &long] {
        no(
            &json!({"garden":name}).to_string(),
            "the display name of planet \"garden\" must have 1 to 40 visible characters and no space at its ends.",
        );
    }
    assert!(check_planets("").unwrap().is_null() && check_planets("{}").unwrap().is_null());
    let good = json!({"garden":"Garden","shed":long[1..]});
    assert_eq!(check_planets(&good.to_string()).unwrap(), good);
}
