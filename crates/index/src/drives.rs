//! The drives and top folders the user can add for search in one click.
//!
//! On Windows these are the drive letters that exist, such as `C:\` and a
//! plugged in `E:\`. On macOS they are the home folder and each volume
//! under `/Volumes`. On Linux, the home folder and mounts under `/media`
//! and `/mnt`. Scanning skips system and program folders on its own (see
//! [`crate::scan`]), so adding a whole drive reads documents, not Windows.

use std::path::{Path, PathBuf};

use serde::Serialize;
use specta::Type;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct Drive {
    pub path: String,
    /// What to call it, such as "C:", "Home" or "USB STICK".
    pub label: String,
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
}

fn children(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn label_of(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| p.display().to_string())
}

/// Lists drives and top folders. Blocking: call it on a blocking thread.
pub fn list_drives() -> Vec<Drive> {
    let mut out = Vec::new();
    if let Some(h) = home() {
        out.push(Drive {
            path: h.display().to_string(),
            label: "Home folder".into(),
        });
    }
    if cfg!(windows) {
        // A and B are floppy letters, and probing them can stall.
        for letter in b'C'..=b'Z' {
            let path = format!("{}:\\", letter as char);
            if Path::new(&path).is_dir() {
                out.push(Drive {
                    label: format!("{}:", letter as char),
                    path,
                });
            }
        }
    } else {
        let mounts: Vec<PathBuf> = if cfg!(target_os = "macos") {
            children(Path::new("/Volumes"))
        } else {
            let mut m = Vec::new();
            for base in ["/media", "/mnt", "/run/media"] {
                for d in children(Path::new(base)) {
                    // /media/<user>/<volume> on most desktops.
                    let inner = children(&d);
                    if base != "/mnt" && !inner.is_empty() {
                        m.extend(inner);
                    } else {
                        m.push(d);
                    }
                }
            }
            m
        };
        for p in mounts {
            out.push(Drive {
                label: label_of(&p),
                path: p.display().to_string(),
            });
        }
    }
    out.dedup_by(|a, b| a.path == b.path);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_at_least_home() {
        let d = list_drives();
        if home().is_some() {
            assert_eq!(d[0].label, "Home folder");
        }
        assert!(d.iter().all(|x| Path::new(&x.path).is_dir()));
    }
}
