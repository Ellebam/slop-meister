use crate::tier::Result;
use regex::Regex;
use std::{collections::BTreeMap, env, fs, sync::LazyLock};

const RESERVED: &[&str] = &[
    "OP_SERVICE_ACCOUNT_TOKEN",
    "OP_SESSION",
    "OP_BIOMETRIC_UNLOCK_ENABLED",
    "OP_RUN_NO_MASKING",
    "OP_CONNECT_HOST",
    "OP_CONNECT_TOKEN",
    "SLOPMEISTER_OP_ROUTE",
    "SLOPMEISTER_OP_RUN",
    "SLOPMEISTER_SESSION_WORKSPACE",
    "SLOPMEISTER_PHONE_SESSION",
    "SLOPMEISTER_SECRET_BROKER",
];
const BLOCKED: &[&str] = &[
    "ALL_PROXY",
    "BASHOPTS",
    "BASH_ENV",
    "CDPATH",
    "CLASSPATH",
    "CURL_CA_BUNDLE",
    "ENV",
    "FPATH",
    "FTP_PROXY",
    "GCONV_PATH",
    "GIT_ASKPASS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_SYSTEM",
    "GIT_EXEC_PATH",
    "GIT_PROXY_COMMAND",
    "GIT_SSH_COMMAND",
    "GIT_SSL_CAINFO",
    "GIT_SSL_NO_VERIFY",
    "GLOBIGNORE",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "IFS",
    "IKARUS_BASH_ENV",
    "IKARUS_ZDOTDIR",
    "JAVA_TOOL_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "LUA_INIT",
    "NODE_EXTRA_CA_CERTS",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NO_PROXY",
    "OPENSSL_CONF",
    "OPENSSL_MODULES",
    "PATH",
    "PERL5LIB",
    "PERL5OPT",
    "PERLLIB",
    "REQUESTS_CA_BUNDLE",
    "RUBYLIB",
    "RUBYOPT",
    "SHELLOPTS",
    "SSH_ASKPASS",
    "SSL_CERT_DIR",
    "SSL_CERT_FILE",
    "ZDOTDIR",
    "_JAVA_OPTIONS",
];
const BAD: &str = "invalid env file";
const INVALID: &str = "invalid secret reference";
static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]*$").unwrap());
static REFERENCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^op://[^/?\x00-\x1f]+(/[^/?\x00-\x1f]+){2,3}(\?[\w=.,-]+)?$").unwrap()
});
static EXPAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$(?:\{([A-Za-z_][A-Za-z0-9_]*)\}|([A-Za-z_][A-Za-z0-9_]*))").unwrap()
});
static ESCAPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\\([\\"n$])"#).unwrap());

#[derive(Default)]
pub(crate) struct Inputs {
    pub files: Vec<String>,
    pub values: BTreeMap<String, String>,
    pub references: Vec<(String, String)>,
    pub literals: Vec<String>,
}
pub(crate) fn parse(mut args: &[String]) -> Result<(Vec<String>, &[String])> {
    let mut files = vec![];
    while let Some((flag, rest)) = args.split_first() {
        args = rest;
        let file = match flag.as_str() {
            "--" if !rest.is_empty() => return Ok((files, rest)),
            "--env-file" if !rest.is_empty() => {
                args = &rest[1..];
                rest[0].as_str()
            }
            "--no-masking" => return Err("--no-masking is refused, values stay masked"),
            other => other
                .strip_prefix("--env-file=")
                .ok_or("unsupported op run argument")?,
        };
        if file.contains(char::is_control) {
            return Err(BAD);
        }
        files.push(file.into());
    }
    Err("op run needs -- followed by the command")
}

fn value(raw: &str, known: &BTreeMap<String, String>) -> Result<String> {
    if raw.contains('\0') {
        return Err(BAD);
    }
    let text = if raw.starts_with(['\'', '"']) {
        let quote = raw.as_bytes()[0];
        let mut i = 1;
        while i < raw.len() && raw.as_bytes()[i] != quote {
            i += if raw.as_bytes()[i] == b'\\' { 2 } else { 1 };
        }
        if i >= raw.len() || !raw[i + 1..].split(" #").next().unwrap().trim().is_empty() {
            return Err(BAD);
        }
        if quote == b'\'' {
            return Ok(raw[1..i].into());
        }
        ESCAPE
            .replace_all(&raw[1..i], |m: &regex::Captures| match &m[1] {
                "n" => "\n".into(),
                "$" => "\0".into(),
                s => s.to_string(),
            })
            .into_owned()
    } else {
        raw.split(" #").next().unwrap().trim_end().to_owned()
    };
    Ok(EXPAND
        .replace_all(&text, |m: &regex::Captures| {
            let key = m.get(1).or_else(|| m.get(2)).unwrap().as_str();
            known
                .get(key)
                .cloned()
                .or_else(|| env::var(key).ok())
                .unwrap_or_default()
        })
        .replace('\0', "$"))
}
pub(crate) fn collect(files: Vec<String>) -> Result<Inputs> {
    let mut values = BTreeMap::new();
    for (name, v) in env::vars_os() {
        if v.as_encoded_bytes()
            .trim_ascii_start()
            .starts_with(b"op://")
        {
            values.insert(
                name.into_string().map_err(|_| INVALID)?,
                v.into_string().map_err(|_| INVALID)?,
            );
        }
    }
    for path in &files {
        let text = fs::read_to_string(path).map_err(|_| BAD)?;
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
        {
            let (k, v) = line
                .strip_prefix("export ")
                .unwrap_or(line)
                .split_once('=')
                .ok_or(BAD)?;
            let k = k.trim();
            if !NAME.is_match(k) {
                return Err(BAD);
            }
            values.insert(k.to_owned(), value(v.trim(), &values)?);
        }
    }
    let mut references = vec![];
    let mut literals = vec![];
    for (k, v) in &values {
        if !NAME.is_match(k)
            || RESERVED.contains(&k.as_str())
            || BLOCKED.iter().any(|b| k.eq_ignore_ascii_case(b))
            || ["LD_", "DYLD_", "PYTHON", "OP_SESSION_"]
                .iter()
                .any(|b| k.starts_with(b))
        {
            return Err("name can alter execution or is reserved by op");
        }
        if v.trim().starts_with("op://") {
            if !REFERENCE.is_match(v)
                || v.trim() != v
                || v.contains(char::is_control)
                || matches!(k.as_str(), "TMPDIR" | "XDG_RUNTIME_DIR")
            {
                return Err(INVALID);
            }
            references.push((k.clone(), v.clone()));
        } else {
            literals.push(k.clone())
        }
    }
    Ok(Inputs {
        files,
        values,
        references,
        literals,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dotenv_is_data() {
        let vars = BTreeMap::from([("A".into(), "literal".into())]);
        assert_eq!(
            value(r#""\$A $A\n" # comment"#, &vars).unwrap(),
            "$A literal\n"
        );
        assert_eq!(value("'$(exit) $A'", &vars).unwrap(), "$(exit) $A");
        assert!(value("'unfinished", &vars).is_err());
    }
}
