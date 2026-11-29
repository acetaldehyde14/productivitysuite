use std::path::{Path, PathBuf};

/// Where the app keeps its files. The Tauri shell picks the root (the OS
/// app data folder) and everything else hangs off it.
#[derive(Debug, Clone)]
pub struct AppPaths {
    root: PathBuf,
}

impl AppPaths {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The single SQLite file that holds all app data.
    pub fn database(&self) -> PathBuf {
        self.root.join("app.db")
    }

    /// Raw `.eml` files, stored by content hash.
    pub fn mail_store(&self) -> PathBuf {
        self.root.join("mail")
    }

    /// Rendered quote and invoice PDFs.
    pub fn documents(&self) -> PathBuf {
        self.root.join("documents")
    }

    /// Rolling log files.
    pub fn logs(&self) -> PathBuf {
        self.root.join("logs")
    }

    /// Prompt templates the user can edit without a rebuild.
    pub fn prompts(&self) -> PathBuf {
        self.root.join("prompts")
    }

    /// Creates every folder above if it is missing.
    pub fn ensure(&self) -> std::io::Result<()> {
        for dir in [
            self.root.clone(),
            self.mail_store(),
            self.documents(),
            self.logs(),
            self.prompts(),
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_hang_off_root() {
        let p = AppPaths::new("/data/suite");
        assert_eq!(p.database(), PathBuf::from("/data/suite/app.db"));
        assert_eq!(p.mail_store(), PathBuf::from("/data/suite/mail"));
    }
}
