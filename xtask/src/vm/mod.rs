use crate::Result;

pub(super) fn run(args: &[String]) -> Result<()> {
    let [name] = args else {
        return Err("vm-gh-login <tart machine>".into());
    };
    if name.len() > 64
        || !name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    {
        return Err("invalid Tart machine name".into());
    }
    #[cfg(not(target_os = "macos"))]
    return Err("vm-gh-login requires macOS and an owned running Tart guest".into());
    #[cfg(target_os = "macos")]
    mac::login(name)
}

#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(test, target_os = "macos"))]
mod ownership;
