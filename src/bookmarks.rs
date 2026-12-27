//! Bookmarks: a JSON array of entry ids in `~/.local/share/rex-blocks/bookmarks.json`
//! (XDG data dir via the `directories` crate).

use std::collections::BTreeSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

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
    // Rename onto the target of a symlink (a dotfiles setup), not over the link.
    let path = &fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    // Per-process temp name: two sidecars saving at once must not interleave
    // their writes in one temp file.
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let result =
        fs::write(&tmp, serde_json::to_string_pretty(ids)?).and_then(|()| fs::rename(&tmp, path));
    if result.is_err() {
        // A full disk or a permission error would otherwise leave one file per attempt's pid.
        let _ = fs::remove_file(&tmp);
    }
    Ok(result?)
}

/// Star or unstar one id against what is on disk now, and return the merged
/// set. Each pane has its own sidecar; saving a whole in-memory set would drop
/// the stars another sidecar added since this one started. A file that exists but
/// cannot be read is an error here: saving over it would erase every star in it.
pub fn toggle(path: &Path, id: &str, on: bool) -> Result<BTreeSet<String>> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    // Held until return, so two sidecars cannot both read before either saves. Best
    // effort: some filesystems have no locks, and starring should still work there.
    let lock = fs::File::create(path.with_extension("lock")).ok();
    let _held = lock.as_ref().map(|f| f.lock());
    let mut ids: BTreeSet<String> = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text)
            .with_context(|| format!("not overwriting damaged {}", path.display()))?,
        Err(e) if e.kind() == ErrorKind::NotFound => BTreeSet::new(),
        Err(e) => {
            return Err(e).with_context(|| format!("not overwriting {}", path.display()));
        }
    };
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
        let mut left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["bookmarks.json", "bookmarks.lock"],
            "temp file left behind"
        );
    }

    #[test]
    fn toggle_does_not_overwrite_a_file_it_cannot_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bookmarks.json");
        for damaged in [r#"["a","b""#, r#"["a",7]"#, ""] {
            fs::write(&p, damaged).unwrap();
            let e = toggle(&p, "c", true).unwrap_err();
            assert!(e.to_string().contains("not overwriting"), "{e}");
            assert_eq!(fs::read_to_string(&p).unwrap(), damaged);
        }
    }

    #[test]
    #[cfg(unix)]
    fn a_symlinked_file_stays_a_link() {
        let dir = tempfile::tempdir().unwrap();
        let (link, target) = (dir.path().join("bookmarks.json"), dir.path().join("real"));
        fs::write(&target, r#"["a"]"#).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();
        toggle(&link, "b", true).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(load(&target).len(), 2);
    }

    #[test]
    fn a_failed_save_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        // A directory in the way makes the final rename fail.
        let p = dir.path().join("bookmarks.json");
        fs::create_dir(&p).unwrap();
        assert!(save(&p, &["a".to_string()].into()).is_err());
        let left: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left, ["bookmarks.json"], "temp file left behind");
    }

    #[test]
    fn concurrent_toggles_all_survive() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("bookmarks.json");
        std::thread::scope(|s| {
            for i in 0..8 {
                let p = &p;
                // Same process, so `save` shares one temp name; only the lock separates them.
                s.spawn(move || toggle(p, &format!("id{i}"), true).unwrap());
            }
        });
        assert_eq!(load(&p).len(), 8);
    }
}
