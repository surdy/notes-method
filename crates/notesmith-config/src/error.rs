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

    /// The message has the line with the error, which can be a password. It is not shown.
    #[error("Could not parse config at {path}: {}", without_values(message))]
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
    /// The number of the line with the error.
    pub fn line(&self) -> Option<usize> {
        let Self::ParseError { message, .. } = self else {
            return None;
        };
        let after = message.strip_prefix("TOML parse error at line ")?;
        after.split(',').next()?.parse().ok()
    }
}

/// The place and the kind of an error in a file, without what is written there: it goes to logs
/// and to other computers.
pub(crate) fn without_values(message: &str) -> String {
    let (place, error) = match message.strip_prefix("TOML parse error at ") {
        // The place, three lines that show the text there, and the error.
        Some(message) => {
            let mut lines = message.lines();
            let place = lines.next().unwrap_or_default();
            (format!("{place}: "), lines.nth(3).unwrap_or_default())
        }
        None => (String::new(), message.lines().next().unwrap_or_default()),
    };
    // These have a name from this program or the name of a setting, and no value.
    let is_name = ["missing field", "unknown field"];
    if is_name.iter().any(|kind| error.starts_with(kind)) {
        return format!("{place}{error}");
    }
    let kind = error.split(['`', '"']).next().unwrap_or_default();
    format!("{place}{}", kind.trim_end())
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
    fn an_error_in_a_file_does_not_show_what_is_written_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for (content, shown) in [
            (
                "[mcp]\nservers = 8675309\n",
                "line 2, column 11: invalid type: integer",
            ),
            (
                "default_vault = 8675309\n",
                "line 1, column 17: invalid type: integer",
            ),
            (
                "[vaults]\nwork = {}\n",
                "line 2, column 8: missing field `path`",
            ),
        ] {
            std::fs::write(&path, content).unwrap();
            let error = GlobalConfig::load_from(&path).unwrap_err().to_string();
            assert!(error.ends_with(shown), "{error}");
        }
        std::fs::write(&path, "[mcp]\ntoken = 8675309 8675309\n").unwrap();
        let error = GlobalConfig::load_from(&path).unwrap_err().to_string();
        assert!(!error.contains("8675309"), "{error}");
        assert!(error.contains("line 2, column "), "{error}");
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
