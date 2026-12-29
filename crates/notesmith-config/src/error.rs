use std::path::PathBuf;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("Could not read config at {path}: {source}")]
    ReadError {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("Could not write config at {path}: {source}")]
    WriteError {
        path: PathBuf,
        source: std::io::Error,
    },

    #[error("Could not parse config at {path}: {message}")]
    ParseError { path: PathBuf, message: String },

    #[error("Could not serialize config: {message}")]
    SerializeError { message: String },

    #[error("No config directory found")]
    NoConfigDir,

    #[error("No data directory found")]
    NoDataDir,

    #[error("Vault not found: {name}")]
    VaultNotFound { name: String },

    #[error("No vault detected — use --vault or set default_vault in config")]
    NoVaultDetected,
}

impl ConfigError {
    /// The line of the file with the error. The message has it too, but also the text of the
    /// line, which can be a password.
    pub fn line(&self) -> Option<usize> {
        let Self::ParseError { message, .. } = self else {
            return None;
        };
        let after = message.strip_prefix("TOML parse error at line ")?;
        after.split(',').next()?.parse().ok()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::{GlobalConfig, VaultConfig};

    /// Nobody may read half a file, such as the daemon while the desktop app saves.
    #[test]
    fn a_config_is_replaced_and_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("old");
        for save in [
            |path: &Path| GlobalConfig::default().save_to(path).unwrap(),
            |path: &Path| VaultConfig::default().save_to(path).unwrap(),
        ] {
            let path = dir.path().join("folder/config.toml");
            save(&path);
            let _ = std::fs::remove_file(&old);
            std::fs::write(&path, "old").unwrap();
            std::fs::hard_link(&path, &old).unwrap();
            save(&path);
            assert_ne!(std::fs::read(&path).unwrap(), b"old");
            assert_eq!(std::fs::read(&old).unwrap(), b"old");
        }
    }

    #[test]
    fn an_error_in_a_file_has_its_line() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (content, line) in [
            ("\n[daemon", 2),
            ("[daemon]\nbind = 1\n\n[vaults]\nwork = {", 5),
            ("[mcp]\nservers = 3\n", 2),
        ] {
            std::fs::write(&path, content).unwrap();
            let error = GlobalConfig::load_from(&path).unwrap_err();
            assert_eq!(error.line(), Some(line), "{error}");
        }
    }
}
