use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkType {
    WikiLink,
    Embed,
    HeadingRef,
    BlockRef,
    Anchor,
    MarkdownLink,
    ExternalLink,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    pub link_type: LinkType,
    pub target: String,
    pub display_text: Option<String>,
    /// Whether it is written as in Markdown, `[a](b.md)` or `![a](b.png)`.
    #[serde(skip)]
    pub is_markdown: bool,
    pub position: SourcePosition,
}

/// A link to a file in the text of a property. Obsidian knows only one that is all of the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyLink {
    /// Without the part of the file that it leads to. As it is in the note, so for `[a](b.md)` it starts at the folder of that.
    pub target: String,
    /// The text behind the `|`, or that in the brackets of `[a](b.md)`.
    pub display_text: Option<String>,
    /// Whether it is written as in Markdown, `[a](b.md)`.
    pub is_markdown: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InlineField {
    pub key: String,
    pub value: String,
    pub position: SourcePosition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourcePosition {
    pub line: usize,
    pub column: usize,
    pub offset: usize,
    pub length: usize,
}

impl SourcePosition {
    pub fn new(line: usize, column: usize, offset: usize, length: usize) -> Self {
        Self {
            line,
            column,
            offset,
            length,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub content: String,
    pub block_id: Option<String>,
    pub position: SourcePosition,
}
