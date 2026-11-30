//! Walks an indexed folder and brings the index up to date with it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ps_core::{Error, Result};
use ps_store::{Db, IndexRoot, NewChunk, NewDocument};
use serde::Serialize;
use specta::Type;

use crate::chunk::chunk_pages;
use crate::embed::Embedder;
use crate::extract::{extract, is_supported, MAX_FILE_BYTES};

/// Most files one folder may hold in the index.
pub const MAX_FILES: usize = 20_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Type)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub added: u32,
    pub updated: u32,
    pub removed: u32,
    pub unchanged: u32,
    pub failed: u32,
}

struct Found {
    rel: String,
    path: PathBuf,
    name: String,
    ext: String,
    size: i64,
    modified_at: i64,
}

fn hidden(name: &str) -> bool {
    // Dot files, and the lock files Office leaves next to open documents.
    name.starts_with('.') || name.starts_with("~$")
}

/// Folders that never hold the user's business files, skipped at any
/// depth. Compared without case.
const SKIP_ANYWHERE: &[&str] = &[
    "$recycle.bin",
    "system volume information",
    "appdata",
    "node_modules",
    "__pycache__",
    "site-packages",
    "windowsapps",
];

/// System folders at the top of a drive, skipped there only, so a
/// "Library" or "Applications" folder deeper down is still read.
const SKIP_AT_TOP: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "recovery",
    "perflogs",
    "msocache",
    "intel",
    "drivers",
    "library",
    "applications",
    "system",
    "private",
    "cores",
    "usr",
    "bin",
    "sbin",
    "lib",
    "lib64",
    "etc",
    "var",
    "proc",
    "sys",
    "dev",
    "run",
    "snap",
    "boot",
    "opt",
    "tmp",
];

/// True for a folder the scan should not enter. `at_top` means the folder
/// sits at the top of a drive or right inside a user's home folder, where
/// system folders live. Elsewhere only [`SKIP_ANYWHERE`] applies, so a
/// "System" folder inside the user's own business folder is still read.
fn skip_dir(name: &str, at_top: bool) -> bool {
    let n = name.to_lowercase();
    SKIP_ANYWHERE.contains(&n.as_str()) || at_top && SKIP_AT_TOP.contains(&n.as_str())
}

/// True when `dir` is a user's home folder, such as `C:\Users\max`,
/// `/Users/max` or `/home/max`.
fn is_home(dir: &Path) -> bool {
    dir.parent()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().to_lowercase())
        .is_some_and(|n| n == "users" || n == "home")
}

fn list_files(root: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let root_is_drive = root.parent().is_none();
    let walker = walkdir::WalkDir::new(root)
        .follow_links(false)
        .into_iter()
        .filter_entry(|e| {
            if e.depth() == 0 {
                return true;
            }
            let name = e.file_name().to_string_lossy();
            if hidden(&name) {
                return false;
            }
            if e.file_type().is_dir() {
                let at_top =
                    (root_is_drive && e.depth() == 1) || e.path().parent().is_some_and(is_home);
                return !skip_dir(&name, at_top);
            }
            true
        });
    for entry in walker.flatten() {
        if !entry.file_type().is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        let ext = entry
            .path()
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !is_supported(&ext) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if meta.len() > MAX_FILE_BYTES {
            continue;
        }
        let Ok(rel) = entry.path().strip_prefix(root) else {
            continue;
        };
        let rel = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/");
        let modified_at = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        out.push(Found {
            rel,
            path: entry.path().to_path_buf(),
            name,
            ext,
            size: meta.len() as i64,
            modified_at,
        });
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

/// Reads, hashes, extracts, chunks and embeds one file. Blocking.
fn process(
    f: &Found,
    embedder: &dyn Embedder,
) -> std::io::Result<(String, std::result::Result<Vec<NewChunk>, String>)> {
    let bytes = std::fs::read(&f.path)?;
    let hash = blake3::hash(&bytes).to_hex().to_string();
    let chunks = extract(&f.path, &f.ext, &bytes).map(|pages| {
        chunk_pages(&pages)
            .into_iter()
            .map(|c| NewChunk {
                embedding: embedder.embed(&format!("{} {}", f.name, c.text)),
                page: c.page,
                text: c.text,
            })
            .collect()
    });
    Ok((hash, chunks))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| Error::Invalid(format!("indexing task failed: {e}")))
}

/// Brings one folder's index up to date. Unchanged files (same size, time
/// and embedding model) are skipped; files whose bytes did not change are
/// not re-read twice. Files gone from disk leave the index.
pub async fn scan_root(
    db: &Db,
    root: &IndexRoot,
    embedder: Arc<dyn Embedder>,
) -> Result<ScanReport> {
    let path = PathBuf::from(&root.path);
    let p = path.clone();
    let is_dir = blocking(move || p.is_dir()).await?;
    if !is_dir {
        let msg = "The folder is missing or cannot be opened.";
        db.set_root_scanned(&root.id, Some(msg)).await?;
        return Err(Error::NotFound(format!("folder {}", root.path)));
    }
    let p = path.clone();
    let files = blocking(move || list_files(&p)).await?;
    let known = db.known_documents(&root.id).await?;
    let model = embedder.model().to_string();
    let mut report = ScanReport::default();
    let mut seen = HashSet::new();

    for f in files {
        seen.insert(f.rel.clone());
        let prior = known.get(&f.rel);
        let same_model = prior.is_some_and(|k| k.model.as_deref().is_none_or(|m| m == model));
        if let Some(k) = prior {
            if k.size == f.size && k.modified_at == f.modified_at && same_model {
                report.unchanged += 1;
                continue;
            }
        }
        let e = embedder.clone();
        let (f, res) = blocking(move || {
            let r = process(&f, e.as_ref());
            (f, r)
        })
        .await?;
        let (hash, chunks) = match res {
            Ok(r) => r,
            Err(e) => {
                tracing::debug!(file = %f.rel, error = %e, "could not read file");
                report.failed += 1;
                continue;
            }
        };
        if let Some(k) = prior {
            if k.hash == hash && same_model {
                db.touch_document(&k.id, f.modified_at).await?;
                report.unchanged += 1;
                continue;
            }
        }
        if chunks.is_err() {
            report.failed += 1;
        } else if prior.is_some() {
            report.updated += 1;
        } else {
            report.added += 1;
        }
        db.put_document(NewDocument {
            root_id: &root.id,
            rel_path: &f.rel,
            name: &f.name,
            ext: &f.ext,
            size: f.size,
            modified_at: f.modified_at,
            hash: &hash,
            chunks,
            model: &model,
        })
        .await?;
    }

    let gone: Vec<String> = known
        .iter()
        .filter(|(rel, _)| !seen.contains(*rel))
        .map(|(_, k)| k.id.clone())
        .collect();
    report.removed = gone.len() as u32;
    db.delete_documents(&gone).await?;
    db.set_root_scanned(&root.id, None).await?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::embed::HashEmbedder;

    #[test]
    fn skips_system_folders() {
        assert!(skip_dir("Windows", true));
        assert!(skip_dir("Program Files (x86)", true));
        assert!(!skip_dir("Windows", false));
        assert!(!skip_dir("System", false));
        assert!(skip_dir("AppData", false));
        assert!(skip_dir("node_modules", false));
        assert!(!skip_dir("Price lists", true));
        assert!(is_home(Path::new("/home/max")));
        assert!(is_home(Path::new("/Users/max")));
        assert!(!is_home(Path::new("/Users/max/Documents")));
        assert!(!is_home(Path::new("/srv/shop")));
    }

    #[test]
    fn walk_leaves_out_program_folders() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // The root stands in for a home folder: root/Users/max.
        let home = root.join("Users/max");
        for d in [
            "Users/max/Library/Caches",
            "Users/max/Documents/Library",
            "AppData/Local",
            "Quotes/2024",
            "Quotes/Windows",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::write(home.join("Library/Caches/c.txt"), "x").unwrap();
        std::fs::write(home.join("Documents/Library/l.txt"), "x").unwrap();
        std::fs::write(root.join("AppData/Local/log.txt"), "x").unwrap();
        std::fs::write(root.join("Quotes/2024/q1.txt"), "x").unwrap();
        std::fs::write(root.join("Quotes/Windows/w.txt"), "x").unwrap();
        let mut found: Vec<String> = list_files(&root).into_iter().map(|f| f.rel).collect();
        found.sort();
        assert_eq!(
            found,
            vec![
                "Quotes/2024/q1.txt",
                "Quotes/Windows/w.txt",
                "Users/max/Documents/Library/l.txt"
            ]
        );
    }

    struct Other;
    impl Embedder for Other {
        fn model(&self) -> &str {
            "other"
        }
        fn embed(&self, t: &str) -> Vec<f32> {
            HashEmbedder.embed(t)
        }
    }

    #[tokio::test]
    async fn scans_adds_updates_and_removes() {
        let dir = tempfile::tempdir().unwrap();
        let root_path = dir.path().canonicalize().unwrap();
        std::fs::write(root_path.join("terms.txt"), "Payment within 30 days.").unwrap();
        std::fs::create_dir(root_path.join("sub")).unwrap();
        std::fs::write(root_path.join("sub/prices.csv"), "SKU,Price\nA,1\n").unwrap();
        std::fs::write(root_path.join("photo.jpg"), "x").unwrap();
        std::fs::write(root_path.join("~$lock.docx"), "x").unwrap();
        std::fs::create_dir(root_path.join(".git")).unwrap();
        std::fs::write(root_path.join(".git/notes.txt"), "secret").unwrap();
        std::fs::write(root_path.join("bad.pdf"), "nope").unwrap();

        let db = Db::open_in_memory().await.unwrap();
        let id = db
            .add_index_root(&root_path.to_string_lossy())
            .await
            .unwrap();
        let root = db.index_root(&id).await.unwrap();
        let e: Arc<dyn Embedder> = Arc::new(HashEmbedder);

        let r = scan_root(&db, &root, e.clone()).await.unwrap();
        assert_eq!((r.added, r.failed), (2, 1));
        let docs = db.documents(&id, 10).await.unwrap();
        assert_eq!(docs.len(), 3);
        assert!(docs.iter().any(|d| d.rel_path == "sub/prices.csv"));
        assert_eq!(
            docs.iter().find(|d| d.name == "bad.pdf").unwrap().status,
            "error"
        );

        let r = scan_root(&db, &root, e.clone()).await.unwrap();
        assert_eq!(r.unchanged, 3);

        std::fs::write(
            root_path.join("terms.txt"),
            "Payment within 60 days, longer text.",
        )
        .unwrap();
        std::fs::remove_file(root_path.join("sub/prices.csv")).unwrap();
        let r = scan_root(&db, &root, e).await.unwrap();
        assert_eq!((r.updated, r.removed), (1, 1));
        assert!(!db.search_chunks_fts("60", 5).await.unwrap().is_empty());

        // A new embedding model reindexes every file.
        let r = scan_root(&db, &root, Arc::new(Other)).await.unwrap();
        assert_eq!((r.updated, r.unchanged), (1, 1));
        assert_eq!(db.chunk_vectors("other").await.unwrap().len(), 1);

        // A missing folder is reported on the root, files stay.
        let gone = ps_store::IndexRoot {
            path: root_path.join("missing").to_string_lossy().to_string(),
            ..root
        };
        assert!(scan_root(&db, &gone, Arc::new(HashEmbedder)).await.is_err());
        assert!(db.index_root(&id).await.unwrap().last_error.is_some());
        assert_eq!(db.documents(&id, 10).await.unwrap().len(), 2);
    }
}
