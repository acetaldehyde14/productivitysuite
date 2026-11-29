//! Raw `.eml` files, filed by SHA-256 so the same message is stored once.

use std::path::{Path, PathBuf};

use ps_core::Result;
use sha2::{Digest, Sha256};

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// `<root>/ab/abcdef….eml`. Two hex characters per folder keep any one
/// folder small.
pub fn path_for(root: &Path, hash: &str) -> PathBuf {
    root.join(&hash[..2]).join(format!("{hash}.eml"))
}

/// Writes the message unless it is already there. Writes to a temporary
/// file first, so a crash never leaves a half written `.eml`.
pub async fn store(root: &Path, bytes: &[u8]) -> Result<String> {
    let hash = sha256_hex(bytes);
    let path = path_for(root, &hash);
    if tokio::fs::try_exists(&path).await? {
        return Ok(hash);
    }
    let dir = path.parent().expect("path has a parent");
    tokio::fs::create_dir_all(dir).await?;
    let tmp = dir.join(format!("{hash}.{}.tmp", uuid_like()));
    tokio::fs::write(&tmp, bytes).await?;
    tokio::fs::rename(&tmp, &path).await?;
    Ok(hash)
}

fn uuid_like() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    format!("{n:x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stores_once_by_hash() {
        let dir = tempfile::tempdir().unwrap();
        let h = store(dir.path(), b"hello").await.unwrap();
        assert_eq!(h, sha256_hex(b"hello"));
        let p = path_for(dir.path(), &h);
        assert_eq!(std::fs::read(&p).unwrap(), b"hello");
        assert_eq!(store(dir.path(), b"hello").await.unwrap(), h);
        let files: Vec<_> = std::fs::read_dir(p.parent().unwrap()).unwrap().collect();
        assert_eq!(files.len(), 1);
    }
}
