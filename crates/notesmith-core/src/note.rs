use crate::frontmatter::Frontmatter;
use crate::link::{Block, InlineField, Link};
use crate::task::Task;
use crate::types::{VaultName, VaultPath};
use serde::{Deserialize, Serialize};

/// The canonical parsed Note
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Note {
    pub vault: VaultName,
    pub path: VaultPath,
    pub frontmatter: Option<Frontmatter>,
    pub raw_frontmatter: Option<String>,
    pub body: String,
    pub tasks: Vec<Task>,
    pub links: Vec<Link>,
    /// The tags in its text, without their `#`, in the order of the note. Those of its properties are in `frontmatter`.
    #[serde(default)]
    pub text_tags: Vec<String>,
    pub inline_fields: Vec<InlineField>,
    /// Those that have an id, so a link can lead to them.
    pub blocks: Vec<Block>,
    pub hash: String,
    /// Why nobody knows the tasks of this note. Then `tasks` is empty, but that does not say that it has none.
    #[serde(skip)]
    pub tasks_unknown: Option<String>,
    /// The same for `links`, `text_tags`, `inline_fields` and `blocks`. If nobody knows the tasks, nobody knows these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_unknown: Option<String>,
}
