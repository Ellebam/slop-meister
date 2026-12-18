use crate::hex;

/// Matches `^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$`.
pub fn is_uuid_lower(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || matches!(b, b'a'..=b'f')
            }
        })
}

/// Matches `^[0-9a-fA-F]{8}(-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}$`.
pub fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

/// Matches `^[a-z0-9][a-z0-9-]{0,max_len-1}$`.
pub fn is_slug(s: &str, max_len: usize) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max_len
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

/// Matches `^[A-Za-z0-9][A-Za-z0-9_-]{0,max_len-1}$`.
pub fn is_ident(s: &str, max_len: usize) -> bool {
    let b = s.as_bytes();
    !b.is_empty()
        && b.len() <= max_len
        && b[0].is_ascii_alphanumeric()
        && b[1..]
            .iter()
            .all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// Matches `^[A-Za-z0-9_-]{1,max_len}$`.
pub fn is_word(s: &str, max_len: usize) -> bool {
    !s.is_empty()
        && s.len() <= max_len
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// Matches `^bot:[A-Za-z0-9][A-Za-z0-9_-]{0,63}$`.
pub fn is_bot(s: &str) -> bool {
    s.strip_prefix("bot:")
        .is_some_and(|name| is_ident(name, 64))
}

/// Matches `^[a-f0-9]{40}([a-f0-9]{24})?$`.
pub fn is_git_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && hex::is_lower_hex(s, s.len())
}

/// Matches `^[0-9]{4}-(0[1-9]|1[012])-(0[1-9]|[12][0-9]|3[01])$`.
pub fn is_iso_date(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return false;
    }
    if !b[0..4].iter().all(u8::is_ascii_digit)
        || !b[5..7].iter().all(u8::is_ascii_digit)
        || !b[8..10].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    let month = (b[5] - b'0') * 10 + (b[6] - b'0');
    let day = (b[8] - b'0') * 10 + (b[9] - b'0');
    (1..=12).contains(&month) && (1..=31).contains(&day)
}

/// Load a machine profile without resolving any credential references.
pub fn service_profile(
    home: &std::path::Path,
    plot: &str,
    source: &str,
) -> Result<Option<serde_json::Value>, String> {
    use crate::state;
    use serde_json::Value;
    use std::os::unix::fs::MetadataExt;
    if !matches!(source, "jira-read" | "confluence-read" | "asc-read") || !is_word(plot, 255) {
        return Err("unsupported service profile".into());
    }
    let path = home
        .join(".config/slopmeister/access")
        .join(plot)
        .join(format!("{source}.json"));
    if matches!(path.symlink_metadata(),Err(e) if e.kind()==std::io::ErrorKind::NotFound) {
        return Ok(None);
    }
    if path.canonicalize().ok().as_deref() != Some(path.as_path())
        || !path.symlink_metadata().is_ok_and(|m| {
            m.is_file()
                && m.uid() == rustix::process::getuid().as_raw()
                && m.mode() & 0o7777 == 0o600
                && m.len() <= 16384
                && m.nlink() == 1
        })
    {
        return Err("missing or unsafe service profile".into());
    }
    let profile: Value = state::load(&path).map_err(|_| "invalid service profile")?;
    if profile["action"] != source
        || profile["plot"] != plot
        || profile.as_object().is_none_or(|obj| {
            obj.iter().any(|(k, v)| {
                !matches!(
                    k.as_str(),
                    "plot"
                        | "action"
                        | "vault_name"
                        | "vault_id"
                        | "account_id"
                        | "token_file"
                        | "key_ref"
                        | "issuer_ref"
                        | "key_id_ref"
                        | "app_id"
                        | "origin"
                        | "pat_ref"
                        | "expected_user"
                        | "certificate_document"
                        | "password_ref"
                        | "server_ca"
                        | "backlog_jql"
                ) || !v.as_str().is_some_and(|v| {
                    !v.is_empty() && (!k.ends_with("_ref") || v.starts_with("op://"))
                })
            })
        })
    {
        return Err("invalid or foreign service profile".into());
    }
    Ok(Some(profile))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_common_identifiers() {
        assert!(is_uuid_lower("01234567-89ab-cdef-0123-456789abcdef"));
        assert!(!is_uuid_lower("01234567-89AB-cdef-0123-456789abcdef"));
        assert!(is_uuid("01234567-89AB-cdef-0123-456789abcdef"));
        assert!(is_slug("slop-1", 64));
        assert!(!is_slug("-bad", 64));
        assert!(!is_slug("Upper", 64));
        assert!(is_ident("Bot_1-a", 64));
        assert!(!is_ident("_bad", 64));
        assert!(is_word("_ok-1", 128));
        assert!(is_bot("bot:Sample"));
        assert!(!is_bot("bot:-bad"));
        assert!(is_git_sha(&"a".repeat(40)));
        assert!(is_git_sha(&"0".repeat(64)));
        assert!(!is_git_sha(&"A".repeat(40)));
        assert!(is_iso_date("2026-12-31"));
        assert!(!is_iso_date("2026-13-01"));
        assert!(!is_iso_date("2026-00-10"));
    }
}
