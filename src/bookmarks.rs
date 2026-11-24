//! Bookmarks: a JSON array of entry ids in `~/.local/share/rex-blocks/bookmarks.json`
//! (XDG data dir via the `directories` crate).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Result;

pub fn default_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "rex-blocks")
        .map(|d| d.data_dir().join("bookmarks.json"))
}

/// Missing or corrupt files read as empty: bookmarks are a convenience.
pub fn load(path: &Path) -> BTreeSet<String> {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Write atomically (temp file in the same directory, then rename).
pub fn save(path: &Path, ids: &BTreeSet<String>) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(ids)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_tolerates_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("sub/bookmarks.json");
        assert!(load(&p).is_empty());
        let ids: BTreeSet<String> = ["a".to_string(), "b".to_string()].into();
        save(&p, &ids).unwrap();
        assert_eq!(load(&p), ids);
        fs::write(&p, "not json").unwrap();
        assert!(load(&p).is_empty());
    }
}
