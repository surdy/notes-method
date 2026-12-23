# Obsidian HTML Export Plugin

Minimal Obsidian plugin that renders each OFM formatting fixture through
Obsidian's `MarkdownRenderer.render()` and writes the normalized HTML output
to `golden-html/` in the vault root.

**No test uses this output any more.** `crates/notesmith-html/tests/ofm_golden.rs` compares with
`test-fixtures/obsidian-parity/captures`, which [`../obsidian-capture`](../obsidian-capture/README.md)
makes without opening Obsidian, and which record the version of Obsidian. This plugin is for a look at
what an installed Obsidian makes of the same notes. Its output is normalized, so it does not match the
captures byte for byte.

## Purpose

Generates HTML for comparing Notesmith's rendering against Obsidian's by hand.

## Setup

1. Copy the `test-fixtures/obsidian-sandbox/` directory as a vault (or into
   an existing vault so the `Formatting/` folder is at vault root).

2. Copy this plugin into the vault's `.obsidian/plugins/notesmith-html-export/`:
   ```
   cp -r tools/obsidian-html-export/ <vault>/.obsidian/plugins/notesmith-html-export/
   ```

3. Open the vault in Obsidian and enable the plugin in Settings → Community Plugins.

## Usage

1. Open the command palette (`Cmd+P`)
2. Run **"Export golden HTML from fixtures"**
3. The plugin writes `golden-html/<fixture>.html` for each formatting fixture

To refresh what the tests compare with, run `tools/obsidian-parity/refresh.sh`.
