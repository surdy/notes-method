use clap::{Parser, Subcommand, ValueEnum};
use notesmith_cli::commands::{
    ai::AiCommand,
    capture::CaptureCommand,
    clip::ClipCommand,
    copy_html::CopyHtmlCommand,
    daemon::DaemonCommand,
    daily::DailyCommand,
    embed::EmbedCommand,
    ingest::IngestCommand,
    job::JobCommand,
    kit::KitCommand,
    mcp::McpCommand,
    note::NoteCommand,
    periodic::PeriodicCommand,
    query::QueryCommand,
    reindex::ReindexCommand,
    route::RouteCommand,
    search::SearchCommand,
    skill::SkillCommand,
    task::TaskCommand,
    template::TemplateCommand,
    transcribe::TranscribeCommand,
    url_open::UrlOpenCommand,
    vault::{OutputFormat, VaultCommand},
};
use notesmith_config::GlobalConfig;

#[derive(Parser)]
#[command(
    name = "notesmith",
    version,
    about = "A markdown notes app for agentic workflows"
)]
struct Cli {
    /// Vault name or path (overrides directory detection)
    #[arg(long, global = true)]
    vault: Option<String>,

    /// Target daemon base URL (e.g. https://host:8443). Overrides the local
    /// daemon; can also be set via NOTESMITH_URL. A remote daemon is never
    /// auto-started.
    #[arg(long, global = true)]
    url: Option<String>,

    /// Output format
    #[arg(long, global = true, default_value = "text")]
    format: FormatArg,

    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Clone, ValueEnum)]
enum FormatArg {
    Text,
    Json,
}

impl From<FormatArg> for OutputFormat {
    fn from(f: FormatArg) -> Self {
        match f {
            FormatArg::Text => OutputFormat::Text,
            FormatArg::Json => OutputFormat::Json,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Daemon lifecycle commands
    Daemon {
        #[command(subcommand)]
        command: DaemonCommand,
    },
    /// Query commands against the daemon cache
    Query {
        #[command(subcommand)]
        command: QueryCommand,
    },
    /// Note CRUD commands against the daemon API
    Note {
        #[command(subcommand)]
        command: NoteCommand,
    },
    /// MCP server commands
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
    /// Vault management commands
    Vault {
        #[command(subcommand)]
        command: VaultCommand,
    },
    /// Full-text search against the daemon index
    Search(SearchCommand),
    /// Rebuild daemon cache and search indexes
    Reindex(ReindexCommand),
    /// Run the embedding worker over one or more vaults
    Embed(EmbedCommand),
    /// Ingest documents from each vault's raw drop folder into notes
    Ingest(IngestCommand),
    /// Transcribe a local audio file into a timestamped Markdown note
    Transcribe(TranscribeCommand),
    /// Scheduled job commands (list, manual run) against the daemon
    Job {
        #[command(subcommand)]
        command: JobCommand,
    },
    /// Task management commands
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// Capture a note quickly
    Capture(CaptureCommand),
    /// Clip a web page into the vault
    Clip(ClipCommand),
    /// Template management commands
    Template {
        #[command(subcommand)]
        command: TemplateCommand,
    },
    /// Route notes to their destination folder
    Route {
        #[command(subcommand)]
        command: RouteCommand,
    },
    /// Daily note commands
    Daily {
        #[command(subcommand)]
        command: DailyCommand,
    },
    /// Periodic note commands
    Periodic {
        #[command(subcommand)]
        command: PeriodicCommand,
    },
    /// Vault kit commands — install a blessed vault configuration
    Kit {
        #[command(subcommand)]
        command: KitCommand,
    },
    /// Vault skill file commands
    Skill {
        #[command(subcommand)]
        command: SkillCommand,
    },
    /// Copy a note as portable HTML
    CopyHtml(CopyHtmlCommand),
    /// Open a notesmith:// deep-link URL
    UrlOpen(UrlOpenCommand),
    /// Headless ACP agent commands (summarize, weekly-digest)
    Ai {
        #[command(subcommand)]
        command: AiCommand,
    },
}

fn main() -> anyhow::Result<()> {
    let runtime = tokio::runtime::Runtime::new()?;
    let result = runtime.block_on(run());
    // What still waits for a drive that hangs, for example, must not keep the process.
    runtime.shutdown_timeout(std::time::Duration::from_secs(5));
    result
}

async fn run() -> anyhow::Result<()> {
    notesmith_index::prepare_sqlite();
    let cli = Cli::parse();
    let global_config = GlobalConfig::load().unwrap_or_default();
    let cwd = std::env::current_dir()?;
    let format: OutputFormat = cli.format.into();

    // Resolve the remote daemon override from `--url` / `NOTESMITH_URL`. The
    // `daemon` lifecycle subcommands always manage the local daemon, so the
    // override does not apply to them.
    if let Some(base) = notesmith_cli::daemon_client::resolve_override(cli.url.as_deref())? {
        if !matches!(cli.command, Command::Daemon { .. }) {
            notesmith_cli::daemon_client::set_remote_override(base);
        }
    }

    match cli.command {
        Command::Daemon { command } => {
            command.run(&global_config).await?;
        }
        Command::Query { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Note { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Mcp { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd)
                .await?;
        }
        Command::Vault { command } => {
            command.run(&global_config, cli.vault.as_deref(), &cwd, format)?;
        }
        Command::Search(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Reindex(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), format)
                .await?;
        }
        Command::Embed(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), format)
                .await?;
        }
        Command::Ingest(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), format)
                .await?;
        }
        Command::Transcribe(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), format)
                .await?;
        }
        Command::Job { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Task { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Capture(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Clip(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Template { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Route { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Daily { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Periodic { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Kit { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Skill { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::CopyHtml(command) => {
            command.run(&global_config, cli.vault.as_deref(), &cwd)?;
        }
        Command::UrlOpen(command) => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
        Command::Ai { command } => {
            command
                .run(&global_config, cli.vault.as_deref(), &cwd, format)
                .await?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use clap::{Arg, CommandFactory};

    use super::*;

    /// An argument that shares its name with a global one gets the same value: `--url` of the
    /// daemon would be the URL of the page to clip.
    #[test]
    fn no_command_reuses_the_name_of_a_global_option() {
        fn names(arg: &Arg) -> Vec<String> {
            let mut names = vec![format!("id {}", arg.get_id())];
            let long = arg.get_long_and_visible_aliases().unwrap_or_default();
            names.extend(long.iter().map(|name| format!("--{name}")));
            let short = arg.get_short_and_visible_aliases().unwrap_or_default();
            names.extend(short.iter().map(|name| format!("-{name}")));
            names
        }
        fn check(command: &clap::Command, path: &str, global: &[String], seen: &mut usize) {
            for sub in command.get_subcommands() {
                let path = format!("{path} {}", sub.get_name());
                for arg in sub.get_arguments() {
                    for name in names(arg) {
                        assert!(!global.contains(&name), "{path}: {name} is global");
                    }
                }
                *seen += 1;
                check(sub, &path, global, seen);
            }
        }

        let command = Cli::command();
        let global: Vec<_> = command
            .get_arguments()
            .filter(|arg| arg.is_global_set())
            .flat_map(names)
            .collect();
        assert!(global.contains(&"id url".to_string()), "{global:?}");
        let mut seen = 0;
        check(&command, "notesmith", &global, &mut seen);
        assert!(seen > 40, "only {seen} commands");
        command.debug_assert();
    }

    #[test]
    fn the_page_to_clip_is_not_the_daemon() {
        let page = "https://example.com/page";
        let cli = Cli::parse_from(["notesmith", "clip", page]);
        assert_eq!(cli.url, None);

        let cli = Cli::parse_from(["notesmith", "--url", "http://localhost:1", "clip", page]);
        assert_eq!(cli.url.as_deref(), Some("http://localhost:1"));
        let Command::Clip(clip) = cli.command else {
            panic!("another command");
        };
        assert!(format!("{clip:?}").contains(page));
    }
}
