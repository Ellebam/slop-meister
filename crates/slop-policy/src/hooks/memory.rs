use std::path::{Component, Path, PathBuf};

const HEADERS: [&str; 4] = [
    "*** Add File:",
    "*** Update File:",
    "*** Delete File:",
    "*** Move to:",
];

fn normalized(path: &Path, mut remaining: Option<&mut u8>) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.components() {
        if part == Component::ParentDir {
            out.pop();
            continue;
        }
        out.push(part);
        if let Some(budget) = remaining.as_deref_mut() {
            match out.read_link() {
                Ok(link) => {
                    out.pop();
                    *budget = budget.checked_sub(1)?;
                    out = normalized(&out.join(link), Some(budget))?;
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::NotFound
                            | std::io::ErrorKind::InvalidInput
                            | std::io::ErrorKind::NotADirectory
                    ) => {}
                _ => return None,
            }
        }
    }
    Some(out)
}

fn resolve(path: &Path) -> Option<PathBuf> {
    // Nested targets and the rest of the original path share one traversal limit.
    let mut budget = 40;
    normalized(path, Some(&mut budget))
}

fn inside(target: &Path, folder: &Path) -> bool {
    target.components().count() > folder.components().count()
        && target
            .iter()
            .zip(folder.iter())
            .all(|(a, b)| b == "*" || a.eq_ignore_ascii_case(b))
}

pub(super) fn denied(text: &str, cwd: &Path, home: &Path, patterns: &[String]) -> Option<bool> {
    if !cwd.is_absolute() {
        return Some(true);
    }
    let mut targets = Vec::new();
    for line in text.lines() {
        if let Some(path) = HEADERS.iter().find_map(|h| line.trim().strip_prefix(h)) {
            let dest = cwd.join(path.trim());
            targets.push(normalized(&dest, None)?);
            targets.push(resolve(&dest)?);
            if targets.len() > 8192 {
                return None;
            }
        }
    }
    if targets.is_empty() {
        return Some(false);
    }
    for pattern in patterns {
        let folder = if let Some(rel) = pattern.strip_prefix("~/") {
            home.join(rel)
        } else {
            PathBuf::from(pattern)
        };
        if !folder.is_absolute() {
            return None;
        }
        let resolved = resolve(&folder)?;
        if targets
            .iter()
            .any(|t| inside(t, &folder) || inside(t, &resolved))
        {
            return Some(true);
        }
        if let Some((parent, suffix)) = pattern.split_once("/*/") {
            let root = parent
                .strip_prefix("~/")
                .map_or_else(|| PathBuf::from(parent), |p| home.join(p));
            let items = match root.read_dir() {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                other => other.ok()?,
            };
            for (i, item) in items.enumerate() {
                if i >= 16384 {
                    return None;
                }
                let link = resolve(&item.ok()?.path().join(suffix))?;
                if targets.iter().any(|t| inside(t, &link)) {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}
