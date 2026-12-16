use std::fs;
use std::path::{Path, PathBuf};

/// A handle on a sysfs-like root (normally `/`). Reads only.
#[derive(Debug, Clone)]
pub struct Sysfs {
    root: PathBuf,
}

impl Sysfs {
    pub fn system() -> Self {
        Self { root: PathBuf::from("/") }
    }

    pub fn with_root(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// Resolve an absolute-style path (`/sys/...`) under the root.
    pub fn path(&self, p: &str) -> PathBuf {
        self.root.join(p.trim_start_matches('/'))
    }

    pub fn exists(&self, p: &str) -> bool {
        self.path(p).exists()
    }

    /// Read a file, trimmed. `None` on any error (missing, permission, ...).
    pub fn read(&self, p: &str) -> Option<String> {
        fs::read_to_string(self.path(p)).ok().map(|s| s.trim().to_string())
    }

    pub fn read_i64(&self, p: &str) -> Option<i64> {
        self.read(p)?.parse().ok()
    }

    /// Write a value to an existing file. Never creates files, so a typo
    /// can't invent a path; only the control layer should call this.
    /// Truncates first, exactly like `echo value > file` (sysfs ignores it).
    pub fn write(&self, p: &str, value: &str) -> std::io::Result<()> {
        use std::io::Write;
        let mut f = fs::OpenOptions::new().write(true).truncate(true).open(self.path(p))?;
        f.write_all(value.as_bytes())
    }

    /// Names of entries in a directory, sorted. Empty if unreadable.
    pub fn list(&self, p: &str) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(self.path(p))
            .map(|rd| {
                rd.filter_map(|e| e.ok())
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}
