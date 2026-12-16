use super::{Unavailable, sqlite};
use std::path::Path;

pub struct Binding {
    pub id: String,
    pub child: bool,
    pub workspaces: Vec<String>,
}

fn workspace(uri: &str) -> Option<String> {
    let uri = uri.strip_prefix("file://")?;
    let path = uri[uri.find('/')?..].split(['?', '#']).next()?;
    let mut bytes = Vec::new();
    let mut raw = path.bytes();
    while let Some(b) = raw.next() {
        if b == b'%' {
            let hi = char::from(raw.next()?).to_digit(16)?;
            let lo = char::from(raw.next()?).to_digit(16)?;
            bytes.push((hi * 16 + lo) as u8)
        } else {
            bytes.push(b)
        }
    }
    String::from_utf8(bytes).ok().filter(|s| !s.contains('\0'))
}

pub fn agy_bindings(db: &Path) -> Result<Vec<Binding>, Unavailable> {
    let (conn, _) = sqlite::database(db).ok_or(Unavailable)?;
    let mut query = conn
        .prepare(
            "SELECT conversation_id,coalesce(parent_conversation_id,'')!='',workspace_uris,
                    CASE WHEN octet_length(last_modified_time) BETWEEN 1 AND 64 THEN last_modified_time END
         FROM conversation_summaries LIMIT ?1",
        )
        .map_err(|_| Unavailable)?;
    let mut rows = query
        .query([(sqlite::MAX_ROWS + 1) as i64])
        .map_err(|_| Unavailable)?;
    let mut budget = super::PASS;
    let mut result = Vec::new();
    while let Some(row) = rows.next().map_err(|_| Unavailable)? {
        let id: String = row.get(0).map_err(|_| Unavailable)?;
        let child = row.get(1).map_err(|_| Unavailable)?;
        let uris: Option<String> = row.get(2).map_err(|_| Unavailable)?;
        let modified: String = row.get(3).map_err(|_| Unavailable)?;
        let text = uris.as_deref().unwrap_or("[]");
        budget = budget
            .checked_sub(id.len() + text.len())
            .ok_or(Unavailable)?;
        if result.len() >= sqlite::MAX_ROWS || !sqlite::valid_id(&id) {
            return Err(Unavailable);
        }
        let workspaces = serde_json::from_str::<Vec<serde_json::Value>>(text)
            .unwrap_or_default()
            .iter()
            .filter_map(|v| workspace(v.as_str()?))
            .collect();
        result.push((
            modified,
            Binding {
                id,
                child,
                workspaces,
            },
        ));
    }
    // The bot reads the newest conversation. Sort only after enforcing the scan budget.
    result.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(result.into_iter().map(|(_, binding)| binding).collect())
}
