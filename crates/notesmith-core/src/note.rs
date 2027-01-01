use crate::frontmatter::Frontmatter;
use crate::link::{Block, InlineField, Link, PropertyLink};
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
    /// Those in its properties, which are not in `links`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_links: Vec<PropertyLink>,
    /// The tags in its text, without their `#`, in the order of the note. Those of its properties are in `property_tags`.
    #[serde(default)]
    pub text_tags: Vec<String>,
    /// The tags in its properties, without their `#`. `frontmatter` has what stands there, of which not all need be a tag.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub property_tags: Vec<String>,
    pub inline_fields: Vec<InlineField>,
    /// Those that have an id, so a link can lead to them.
    pub blocks: Vec<Block>,
    pub hash: String,
    /// Why there is no `frontmatter`, although there is something between the fences.
    #[serde(skip)]
    pub properties_unknown: Option<String>,
    /// Why nobody knows the tasks of this note. Then `tasks` is empty, but that does not say that it has none.
    #[serde(skip)]
    pub tasks_unknown: Option<String>,
    /// Why some or all of `links`, `text_tags`, `inline_fields` and `blocks` are unknown. If a part of the note is nested too deep, they have
    /// what was found, and else nothing. If nobody knows the tasks, nobody knows these.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub links_unknown: Option<String>,
}
