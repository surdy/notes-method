//! Where the daemon keeps the files that belong to no vault.

use std::path::{Path, PathBuf};

use anyhow::Context;
use notesmith_index::versions::cache_file_name;

/// The data and cache folders of the daemon.
///
/// There is deliberately no `Default`: whoever builds daemon state says whether
/// it works in the user's own folders ([`Self::standard`]) or elsewhere
/// ([`Self::under`]). Tests always do the latter.
///
/// It does not cover `embeddings.db` and the transcription queue. Their crates
/// resolve those paths themselves, because CLI commands use them as well.
#[derive(Clone, Debug)]
pub struct StorageDirs {
    /// `None` is the standard folder. It is looked up on use, so that a missing
    /// home folder is an error only for those who need it.
    root: Option<PathBuf>,
}

impl StorageDirs {
    /// The folders of the user: `XDG_DATA_HOME` and `XDG_CACHE_HOME`, falling
    /// back to those of the platform.
    pub fn standard() -> Self {
        Self { root: None }
    }

    /// `root/data` and `root/cache`, whatever the environment says.
    pub fn under(root: &Path) -> Self {
        Self {
            root: Some(root.to_path_buf()),
        }
    }

    /// Durable, daemon-owned data directory (distinct from the rebuildable cache
    /// dir).
    pub fn data_dir(&self) -> anyhow::Result<PathBuf> {
        let data_root = match &self.root {
            Some(root) => root.join("data"),
            None => std::env::var_os("XDG_DATA_HOME")
                .map(PathBuf::from)
                .or_else(dirs::data_local_dir)
                .context("could not determine data directory")?,
        };
        Ok(data_root.join("notesmith"))
    }

    /// Durable per-vault data dir under [`Self::data_dir`] (alongside
    /// `embeddings.db`), used for job-run state and connector state (issue #280,
    /// ADR 0025). Created on demand by callers.
    pub fn vault_data_dir(&self, vault_name: &str) -> anyhow::Result<PathBuf> {
        Ok(self.data_dir()?.join(sanitize_vault_name(vault_name)))
    }

    /// Path to the single daemon-owned transcript database. Per ADR 0012 Decision
    /// 13 this lives in the durable data dir — not inside any vault and not in the
    /// `cache.sqlite` index DB, which is dropped on schema bumps/reindex.
    pub fn transcripts_path(&self) -> anyhow::Result<PathBuf> {
        Ok(self.data_dir()?.join("transcripts.sqlite"))
    }

    /// Path to the single daemon-owned agent-permission grant database. Per issue
    /// #189 this lives alongside the transcript store in the durable data dir so
    /// "Always Allow" grants survive daemon/app restarts.
    pub fn permissions_path(&self) -> anyhow::Result<PathBuf> {
        Ok(self.data_dir()?.join("agent-permissions.sqlite"))
    }

    pub fn cache_dir_for_vault(&self, vault_name: &str) -> anyhow::Result<PathBuf> {
        let cache_root = match &self.root {
            Some(root) => root.join("cache"),
            None => std::env::var_os("XDG_CACHE_HOME")
                .map(PathBuf::from)
                .or_else(dirs::cache_dir)
                .context("could not determine cache directory")?,
        };
        Ok(cache_root
            .join("notesmith")
            .join(sanitize_vault_name(vault_name)))
    }

    /// The file for the version of the index that this program has. Other versions have others.
    pub fn cache_path_for_vault(&self, vault_name: &str) -> anyhow::Result<PathBuf> {
        Ok(self
            .cache_dir_for_vault(vault_name)?
            .join(cache_file_name()))
    }

    pub fn search_index_path_for_vault(&self, vault_name: &str) -> anyhow::Result<PathBuf> {
        Ok(self.cache_dir_for_vault(vault_name)?.join("tantivy"))
    }
}

fn sanitize_vault_name(vault_name: &str) -> String {
    vault_name
        .chars()
        .map(|ch| match ch {
            '/' | '\\' | ':' => '_',
            _ => ch,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::StorageDirs;

    #[test]
    fn transcripts_live_outside_vault_and_cache() {
        let dirs = StorageDirs::standard();
        let tp = dirs.transcripts_path().expect("transcripts path");
        // Durable data dir, not the rebuildable cache dir.
        assert!(tp.ends_with("notesmith/transcripts.sqlite"), "{tp:?}");
        // Distinct file from any vault's index cache.
        let cp = dirs.cache_path_for_vault("anyvault").expect("cache path");
        assert_ne!(tp, cp);
        // Not scoped under a vault directory.
        assert!(!tp.to_string_lossy().contains("anyvault"));
    }

    /// Production data lives here: a change of these paths loses it.
    #[test]
    fn the_standard_folders_are_those_of_the_user() {
        let dirs = StorageDirs::standard();
        let data = std::env::var_os("XDG_DATA_HOME")
            .map(Into::into)
            .or_else(dirs::data_local_dir)
            .unwrap()
            .join("notesmith");
        let cache = std::env::var_os("XDG_CACHE_HOME")
            .map(Into::into)
            .or_else(dirs::cache_dir)
            .unwrap()
            .join("notesmith");
        assert_eq!(
            dirs.permissions_path().unwrap(),
            data.join("agent-permissions.sqlite")
        );
        assert_eq!(dirs.vault_data_dir("a/b").unwrap(), data.join("a_b"));
        assert_eq!(
            dirs.cache_path_for_vault("a:b").unwrap(),
            cache.join("a_b").join(super::cache_file_name())
        );
        assert_eq!(
            dirs.search_index_path_for_vault("work").unwrap(),
            cache.join("work/tantivy")
        );
    }

    #[test]
    fn everything_stays_under_a_given_root() {
        let root = Path::new("/some/root");
        let dirs = StorageDirs::under(root);
        for path in [
            dirs.transcripts_path(),
            dirs.permissions_path(),
            dirs.vault_data_dir("work"),
            dirs.cache_path_for_vault("work"),
            dirs.search_index_path_for_vault("work"),
        ] {
            let path = path.unwrap();
            assert!(path.starts_with(root), "{path:?}");
        }
    }
}
