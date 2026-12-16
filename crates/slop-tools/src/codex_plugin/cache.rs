use super::*;
use sha2::{Digest, Sha256};

fn hex(hash: Sha256) -> String {
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}
pub(super) fn key(raw: &[u8], plugins: &str) -> String {
    hex(Sha256::new().chain_update(raw).chain_update(plugins))
}
fn nanos(m: &fs::Metadata) -> i64 {
    m.mtime() * 1_000_000_000 + m.mtime_nsec()
}
pub(super) fn plugins(path: Option<&Path>, known: &BTreeSet<String>) -> Result<String> {
    let mut hash = Sha256::new();
    let Some(path) = path else {
        return Ok(hex(hash));
    };
    if let Ok(m) = path.join("installed_plugins.json").symlink_metadata() {
        hash.update(format!("installed:{}:{}\n", m.len(), nanos(&m)));
    }
    for id in known {
        hash.update(format!("plugin:{id}\n"));
        let Some((name, market)) = id.split_once('@') else {
            continue;
        };
        if [name, market]
            .iter()
            .any(|s| matches!(*s, "" | "." | "..") || s.contains(['/', '\\']))
        {
            continue;
        }
        let folder = path.join("cache").join(market).join(name);
        if !folder.is_dir() {
            continue;
        }
        let mut stack = vec![folder.clone()];
        while let Some(dir) = stack.pop() {
            let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                let path = entry.path();
                let m = path.symlink_metadata()?;
                hash.update(format!(
                    "{}:{}:{}:{}\n",
                    path.strip_prefix(&folder)?.display(),
                    m.mode(),
                    m.len(),
                    nanos(&m)
                ));
                if m.is_dir() {
                    stack.push(path)
                }
            }
        }
    }
    Ok(hex(hash))
}
