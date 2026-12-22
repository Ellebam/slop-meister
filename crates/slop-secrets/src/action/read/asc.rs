use super::{
    super::transport::{Result, exchange},
    RESPONSE,
};
use regex::Regex;
use serde_json::{Value, json};
use slop_core::api::validate;
use std::{
    collections::BTreeMap, fs::OpenOptions, io::Write, os::unix::fs::OpenOptionsExt, path::Path,
    process::Command, sync::LazyLock, time::SystemTime,
};

const BAD: &str = "CREDENTIAL_INPUT_INVALID";
const UNAVAILABLE: &str = "unavailable";
const TOO_LARGE: &str = "RESPONSE_TOO_LARGE";
// Hosts an authorized feedback read showed. Others are reported, never fetched.
const SCREENSHOT_HOSTS: &[&str] = &["tf-feedback.itunes.apple.com"];
const IMAGE_LIMIT: usize = 8 * 1024 * 1024;
const IMAGES_LIMIT: usize = 64 * 1024 * 1024;
// A bare host and then a path. Quotes and backslashes would need escapes in curl's config.
static LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://([a-z0-9.-]{1,253})/[!#-\[\]-~]{0,4096}$").unwrap());

pub(super) fn include(mode: &str) -> &'static str {
    match mode {
        "--builds" => "preReleaseVersion,buildBetaDetail,betaBuildLocalizations",
        "--feedback" => "build,tester",
        _ => "build",
    }
}

/// Puts each included resource into the item that names it, so nothing is missing without a note.
pub(super) fn relate(doc: &mut Value, names: &str) -> Result<()> {
    let included = match doc.as_object_mut().ok_or(RESPONSE)?.remove("included") {
        None | Some(Value::Null) => vec![],
        Some(Value::Array(list)) => list,
        Some(_) => return Err(RESPONSE),
    };
    let key = |v: &Value| Some((v["type"].as_str()?.to_owned(), v["id"].as_str()?.to_owned()));
    let mut known = BTreeMap::new();
    for mut entry in included {
        let id = key(&entry).ok_or(RESPONSE)?;
        let mut found = entry["attributes"].take();
        if !found.is_object() {
            found = json!({});
        }
        found["id"] = id.1.as_str().into();
        known.insert(id, found);
    }
    let find = |link: &Value| {
        key(link)
            .and_then(|id| known.get(&id).cloned())
            .unwrap_or_else(|| UNAVAILABLE.into())
    };
    for item in doc["data"].as_array_mut().ok_or(RESPONSE)? {
        let mut related = json!({});
        for name in names.split(',') {
            let link = item
                .get("relationships")
                .and_then(|r| r.get(name))
                .and_then(|r| r.get("data"));
            related[name] = match link {
                None => UNAVAILABLE.into(),
                Some(Value::Null) => Value::Null,
                Some(Value::Array(links)) => links.iter().map(find).collect(),
                Some(link) => find(link),
            };
        }
        let item = item.as_object_mut().ok_or(RESPONSE)?;
        item.insert("related".into(), related);
    }
    Ok(())
}

/// Replaces each image link with the saved file or the reason there is none.
pub(crate) fn save_screenshots(
    doc: &mut Value,
    dir: &Path,
    mut get: impl FnMut(&str, usize) -> (Vec<u8>, Result<u16>),
) -> Result<()> {
    let mut left = IMAGES_LIMIT;
    for (n, item) in (1..).zip(doc["data"].as_array_mut().ok_or(RESPONSE)?) {
        let shots = match item.pointer_mut("/attributes/screenshots") {
            None | Some(Value::Null) => continue,
            Some(Value::Array(shots)) => shots,
            Some(_) => return Err(RESPONSE),
        };
        for (i, shot) in (1..).zip(shots) {
            let url = shot["url"].as_str().unwrap_or_default();
            let mut entry =
                json!({"width": shot["width"], "height": shot["height"], "saved": false});
            let saved = download(url, &mut left, &mut get).and_then(|(bytes, kind)| {
                let path = dir.join(format!("feedback-{n:02}-{i}.{kind}"));
                write_private(&path, &bytes).map_err(|_| "OUTPUT_FILE_UNSAFE")?;
                Ok(path)
            });
            match saved {
                Ok(path) => {
                    entry["saved"] = true.into();
                    entry["path"] = path.to_string_lossy().into();
                }
                Err(reason) => {
                    if reason == "HOST_NOT_ALLOWED" {
                        entry["host"] = LINK.captures(url).map(|c| c[1].to_owned()).into();
                    }
                    entry["reason"] = reason.into();
                }
            }
            *shot = entry;
        }
    }
    Ok(())
}

fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    // Leave no half image behind.
    file.write_all(bytes).inspect_err(|_| {
        let _ = std::fs::remove_file(path);
    })
}

fn download(
    url: &str,
    left: &mut usize,
    get: &mut impl FnMut(&str, usize) -> (Vec<u8>, Result<u16>),
) -> std::result::Result<(Vec<u8>, &'static str), String> {
    let host = LINK.captures(url).ok_or("URL_NOT_ALLOWED")?;
    if !SCREENSHOT_HOSTS.contains(&&host[1]) {
        return Err("HOST_NOT_ALLOWED".into());
    }
    if *left == 0 {
        return Err("READ_LIMIT".into());
    }
    let limit = IMAGE_LIMIT.min(*left);
    let (bytes, status) = get(url, limit);
    *left = left.saturating_sub(bytes.len());
    match status {
        Ok(200) => {}
        Ok(code) => return Err(format!("HTTP_{code:03}")),
        Err(TOO_LARGE) if limit < IMAGE_LIMIT => return Err("READ_LIMIT".into()),
        Err(error) => return Err(error.into()),
    }
    let kind = if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        "png"
    } else if bytes.starts_with(b"\xff\xd8\xff") {
        "jpg"
    } else {
        return Err("NOT_AN_IMAGE".into());
    };
    Ok((bytes, kind))
}

fn encoded(input: &[u8]) -> Result<String> {
    let mut openssl = Command::new("/usr/bin/openssl");
    openssl.env_clear().args(["base64", "-A"]);
    let raw = exchange(&mut openssl, input, &[], 8192)?;
    Ok(std::str::from_utf8(&raw)
        .map_err(|_| BAD)?
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_"))
}
fn signature(der: &[u8]) -> Result<Vec<u8>> {
    if der.len() < 8 || der[0] != 48 || der[1] as usize != der.len() - 2 {
        return Err(BAD);
    }
    let mut rest = &der[2..];
    let mut bytes = Vec::new();
    for _ in 0..2 {
        if rest.first() != Some(&2) {
            return Err(BAD);
        }
        let n = *rest.get(1).ok_or(BAD)? as usize;
        let part = rest.get(2..2 + n).ok_or(BAD)?;
        let part = part.strip_prefix(&[0]).unwrap_or(part);
        if part.len() > 32 || part.is_empty() {
            return Err(BAD);
        }
        bytes.extend(std::iter::repeat_n(0, 32 - part.len()));
        bytes.extend(part);
        rest = &rest[n + 2..];
    }
    if !rest.is_empty() {
        return Err(BAD);
    }
    Ok(bytes)
}
pub(crate) fn token() -> Result<String> {
    let get = |key| std::env::var(key).map_err(|_| BAD);
    let key = get("ASC_KEY")?;
    let id = get("ASC_KEY_ID")?;
    let issuer = get("ASC_ISSUER")?;
    if key.len() > 4096
        || !key.starts_with("-----BEGIN PRIVATE KEY-----")
        || id.len() != 10
        || !id
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || !validate::is_uuid(&issuer)
    {
        return Err(BAD);
    }
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_err(|_| BAD)?
        .as_secs();
    let header = json!({"alg":"ES256","kid":id,"typ":"JWT"});
    let claims = json!({"iss":issuer,"iat":now,"exp":now+600,"aud":"appstoreconnect-v1"});
    let body = format!(
        "{}.{}",
        encoded(header.to_string().as_bytes())?,
        encoded(claims.to_string().as_bytes())?
    );
    let mut signer = Command::new("/usr/bin/openssl");
    signer
        .env_clear()
        .args(["dgst", "-sha256", "-sign", "/dev/fd/2"]);
    let raw = exchange(&mut signer, body.as_bytes(), key.as_bytes(), 128)?;
    Ok(format!("{body}.{}", encoded(&signature(&raw)?)?))
}
