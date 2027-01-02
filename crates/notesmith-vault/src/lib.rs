//! notesmith-vault: VaultEngine trait and native filesystem adapters

mod change_file;
mod change_note;
mod comment_check;
pub mod engine;
mod frontmatter;
pub mod index_changes;
mod link_rewrite;
mod list_edit;
pub mod managed_section;
mod new_folder;
mod new_note;
pub mod parser;
mod properties;
mod property_edit;
mod rename;
pub mod save_pipeline;
pub mod syntax;
pub mod task_changes;
mod temp_file;
mod toggle;

pub use change_file::{change_file, copy_file, replace_file};
pub use change_note::{change_note, change_note_if};
pub use engine::{
    FileStamp, InFolder, NativeVaultEngine, can_be_other_file, check_move, delete_unchanged,
    file_paths, is_gone, links_on_disk, note_paths, note_stamps, notes_and_files, notes_in_folder,
    real_folder, real_place,
};
pub use frontmatter::extract_frontmatter;
pub use link_rewrite::{Known, Move, Moved, Rewritten, UpdatedLinks, title_order, update_links};
pub use managed_section::{
    ManagedSectionError, ManagedSectionUpdate, begin_marker, end_marker, update_managed_section,
};
pub use new_note::{CreatedNote, create_note, create_note_at, numbered};
pub use parser::{parse_note, parse_note_with};
pub use properties::Properties;
pub use property_edit::{
    Changes, NotChangeable, append_text, change_properties, ends_with_line, keep_negative_zeros,
    line_ending, note_with, set_properties, set_told_properties,
};
pub use rename::{rename_new, same_entry};
pub use save_pipeline::{
    apply_save_pipeline, apply_save_pipeline_with_timestamp, parse_frontmatter_mapping,
};
pub use toggle::{NotToggled, TaskPlace, replace_mark, toggle_at};
