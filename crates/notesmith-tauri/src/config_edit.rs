//! Reading `config.toml` to show or change a part of it.
//!
//! The rest of the app goes on with empty settings when the file has an error. Here that would
//! lose all that is in it, because a change writes the whole file.

use std::path::{Path, PathBuf};

use notesmith_config::{ConfigError, GlobalConfig};

pub fn path() -> Result<PathBuf, String> {
    GlobalConfig::default_path().ok_or_else(|| "could not determine the config directory".into())
}

/// The settings in the file, which are empty if there is none.
pub fn read(path: &Path) -> Result<GlobalConfig, String> {
    GlobalConfig::load_from(path).map_err(|error| match (&error, error.line()) {
        (_, Some(line)) => format!("config.toml has an error in line {line}"),
        (ConfigError::ParseError { .. }, None) => "config.toml has an error".to_string(),
        (ConfigError::ReadError { source, .. }, None) => {
            format!("config.toml cannot be read: {source}")
        }
        _ => error.to_string(),
    })
}

/// [`read`], if the file may be written back with a change.
///
/// A file without vaults while the local daemon has some is probably one that somebody is just
/// writing, or that lost its content.
pub async fn read_to_change<D: Future<Output = bool>>(
    path: &Path,
    daemon_has_vaults: impl Fn() -> D,
) -> Result<GlobalConfig, String> {
    let read = || read(path).map_err(|error| format!("{error}; nothing was saved"));
    let config = read()?;
    if !config.vaults.is_empty() || !path.exists() {
        return Ok(config);
    }
    if daemon_has_vaults().await {
        return Err(
            "config.toml has no vaults, but the running daemon has some; nothing was saved. \
             Try again, or restart the daemon if you removed them."
                .to_string(),
        );
    }
    // The answer can take seconds, and somebody may have changed the file meanwhile.
    read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_change_while_the_daemon_is_asked_is_not_undone() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(&path, "default_vault = \"old\"\n").unwrap();
        let change = async || {
            std::fs::write(&path, "default_vault = \"new\"\n").unwrap();
            false
        };
        let config = read_to_change(&path, change).await.unwrap();
        assert_eq!(config.default_vault.as_deref(), Some("new"));
    }

    #[test]
    fn a_config_that_cannot_be_read_is_an_error_without_its_text() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert_eq!(read(&path), Ok(GlobalConfig::default()));

        std::fs::write(&path, "[daemon]\ntoken = secret\n").unwrap();
        assert_eq!(
            read(&path),
            Err("config.toml has an error in line 2".to_string())
        );

        std::fs::write(&path, b"# \xff").unwrap();
        let error = read(&path).unwrap_err();
        assert!(error.starts_with("config.toml cannot be read: "), "{error}");
    }
}
