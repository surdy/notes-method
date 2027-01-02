use std::path::Path;

use anyhow::Context;
use arboard::Clipboard;
use clap::Args;
use notesmith_config::{GlobalConfig, VaultConfig, detect_vault};
use notesmith_core::VaultPath;
use notesmith_http::copy_note;

#[derive(Debug, Args)]
pub struct CopyHtmlCommand {
    /// Note path (relative to vault root)
    path: String,
}

impl CopyHtmlCommand {
    pub fn run(
        &self,
        global_config: &GlobalConfig,
        explicit_vault: Option<&str>,
        cwd: &Path,
    ) -> anyhow::Result<()> {
        let payload = render_clipboard_payload(global_config, explicit_vault, cwd, &self.path)?;
        let mut clipboard =
            Clipboard::new().context("failed to access the system clipboard for copy-html")?;
        clipboard
            .set_html(payload.html, Some(payload.plain_text))
            .context("failed to copy HTML to the system clipboard")?;
        println!("Copied {} as HTML to the clipboard.", self.path);
        Ok(())
    }
}

struct ClipboardPayload {
    html: String,
    plain_text: String,
}

fn render_clipboard_payload(
    global_config: &GlobalConfig,
    explicit_vault: Option<&str>,
    cwd: &Path,
    path: &str,
) -> anyhow::Result<ClipboardPayload> {
    let detected = detect_vault(cwd, explicit_vault, global_config)?;
    let config = VaultConfig::load_from_vault(&detected.root)?;
    let strict_line_breaks = config.editor.strict_line_breaks;
    let copied = copy_note(&detected.root, VaultPath::new(path), strict_line_breaks);
    let copied = copied.with_context(|| format!("failed to copy the note at {path}"))?;

    Ok(ClipboardPayload {
        html: copied.html,
        plain_text: copied.markdown,
    })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use notesmith_config::{GlobalConfig, VaultConfig};
    use tempfile::TempDir;

    use super::render_clipboard_payload;

    fn create_vault(root: &std::path::Path, name: &str) {
        let config = VaultConfig {
            name: name.to_string(),
            ..Default::default()
        };

        let config_dir = root.join(".notesmith");
        fs::create_dir_all(&config_dir).unwrap();
        config.save_to(&config_dir.join("vault.toml")).unwrap();
    }

    #[test]
    fn render_clipboard_payload_reads_note_from_detected_vault() {
        let temp_dir = TempDir::new().unwrap();
        let vault_root = temp_dir.path().join("work");
        create_vault(&vault_root, "work");
        fs::create_dir_all(vault_root.join("Inbox")).unwrap();
        fs::write(
            vault_root.join("Inbox/Rendered.md"),
            "---\nstatus: draft\n---\n# Heading\n\n[[Target|Alias]] ![[Part]]\n",
        )
        .unwrap();
        fs::write(vault_root.join("Part.md"), "*in it*").unwrap();

        let payload = render_clipboard_payload(
            &GlobalConfig::default(),
            None,
            &vault_root,
            "Inbox/Rendered.md",
        )
        .unwrap();

        let html = payload.html;
        assert!(html.starts_with("<!DOCTYPE html>"), "html was: {html}");
        assert!(!html.contains("status: draft"), "html was: {html}");
        assert!(html.contains(">Heading</h1>"), "html was: {html}");
        assert!(html.contains(">Alias <section "), "html was: {html}");
        assert!(html.contains("<em>in it</em>"), "html was: {html}");
        assert_eq!(
            payload.plain_text,
            "# Heading\n\n[[Target|Alias]] ![[Part]]\n"
        );
    }
}
