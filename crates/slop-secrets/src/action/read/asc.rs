use super::super::transport::{Result, exchange};
use serde_json::json;
use std::{process::Command, time::SystemTime};

const BAD: &str = "CREDENTIAL_INPUT_INVALID";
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
        || !regex::Regex::new("^[A-Z0-9]{10}$").unwrap().is_match(&id)
        || !regex::Regex::new("^[a-fA-F0-9]{8}(-[a-fA-F0-9]{4}){3}-[a-fA-F0-9]{12}$")
            .unwrap()
            .is_match(&issuer)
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
