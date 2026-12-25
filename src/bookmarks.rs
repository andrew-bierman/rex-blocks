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
    // Per-process temp name: two sidecars saving at once must not interleave
    // their writes in one temp file.
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_string_pretty(ids)?)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// Star or unstar one id against what is on disk now, and return the merged
/// set. Each pane has its own sidecar; saving a whole in-memory set would drop
/// the stars another sidecar added since this one started.
pub fn toggle(path: &Path, id: &str, on: bool) -> Result<BTreeSet<String>> {
    let mut ids = load(path);
    if on {
        ids.insert(id.to_owned());
    } else {
        ids.remove(id);
    }
    save(path, &ids)?;
    Ok(ids)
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

    #[test]
    fn toggle_merges_with_stars_saved_by_another_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bookmarks.json");
        // Two sidecars both started from an empty file.
        assert_eq!(toggle(&p, "a", true).unwrap().len(), 1);
        let merged = toggle(&p, "b", true).unwrap();
        assert_eq!(merged, ["a".to_string(), "b".to_string()].into());
        assert_eq!(load(&p), merged);
        assert_eq!(toggle(&p, "a", false).unwrap(), ["b".to_string()].into());
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["bookmarks.json"], "temp file left behind");
    }
}
