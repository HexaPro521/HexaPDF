//! Unsaved work on disk, so that it survives a crash.

use crate::app::write_file;
use std::path::{Path, PathBuf};

/// Unsaved work is stored here from time to time.
pub struct Recovery {
    pub file: PathBuf,
    lock_path: PathBuf,
    lock: Option<std::fs::File>,
    /// What was stored, and when.
    pub pages: Vec<crate::pdf::Page>,
    pub at: f64,
}

impl Recovery {
    pub fn new(dir: &Path) -> Option<Recovery> {
        std::fs::create_dir_all(dir).ok()?;
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
        let id = format!("{stamp}-{}", std::process::id());
        let lock_path = dir.join(format!("{id}.lock"));
        let lock = std::fs::File::create(&lock_path).ok()?;
        lock.try_lock().ok()?;
        Some(Recovery { file: dir.join(format!("{id}.work")), lock_path, lock: Some(lock), pages: vec![], at: 0.0 })
    }

    /// Files left by a session that did not close. Only one session gets each.
    pub fn orphans(dir: &Path) -> Vec<PathBuf> {
        let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
        let mut out = vec![];
        for p in rd.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "lock")) {
            let free = std::fs::OpenOptions::new().write(true).open(&p).is_ok_and(|f| f.try_lock().is_ok());
            if free {
                let doc = p.with_extension("work");
                if doc.exists() {
                    out.push(doc);
                } else {
                    let _ = std::fs::remove_file(&p);
                }
            }
        }
        out.sort();
        out
    }

    pub fn store(&self, bytes: &[u8]) -> bool {
        write_file(&self.file, bytes).is_ok()
    }

    pub fn clear(&self) {
        let _ = std::fs::remove_file(&self.file);
    }

    pub fn read(doc: &Path) -> Result<Vec<u8>, String> {
        std::fs::read(doc).map_err(|e| e.to_string())
    }

    /// When the work was stored, for the list of recovered files.
    pub fn time(doc: &Path) -> Option<String> {
        let t = std::fs::metadata(doc).and_then(|m| m.modified()).ok()?;
        let m = t.elapsed().ok()?.as_secs() / 60;
        Some(match m {
            0..=1 => "just now".into(),
            2..=119 => format!("{m} minutes ago"),
            120..=2879 => format!("{} hours ago", m / 60),
            _ => format!("{} days ago", m / 1440),
        })
    }

    pub fn discard(doc: &Path) {
        let _ = std::fs::remove_file(doc);
        let _ = std::fs::remove_file(doc.with_extension("lock"));
    }
}

impl Drop for Recovery {
    fn drop(&mut self) {
        self.lock = None;
        let _ = std::fs::remove_file(&self.file);
        let _ = std::fs::remove_file(&self.lock_path);
    }
}
