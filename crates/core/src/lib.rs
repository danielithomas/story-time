//! The engine behind `story-time`.
//!
//! A vault is a plain folder of Markdown notes; an Obsidian vault works as-is. Each project is a
//! world: a folder at the vault root holding a note of the same name, its world bible in `bible/`
//! (characters, locations, world notes and a timeline), and its books in `books/<book>/`, each
//! with a book note listing its contents, a story flow and `scenes/`. Scratchpads and research sit
//! beside them, in the vault and in each project. Everything this crate knows comes from those
//! files and their YAML frontmatter, and everything it writes is ordinary Markdown, so the vault
//! stays readable and editable without it. `docs/bookshelf-format.md` specifies the layout.
//! Front ends (the CLI and the desktop app) sit on top of this crate.

pub mod backup;
pub mod chart;
pub mod check;
pub mod compare;
pub mod compile;
pub mod config;
pub mod contents;
pub mod continuity;
pub mod copies;
pub mod delete;
pub mod docx;
pub mod epub;
pub mod example;
pub mod git;
pub mod history;
mod home;
pub mod ideas;
pub mod ids;
pub mod ignored;
pub mod import;
pub mod links;
pub mod note;
pub mod project;
pub mod rename;
pub mod scaffold;
pub mod scratchpad;
pub mod search;
pub mod spelling;
pub mod start;
pub mod structures;
pub mod submission;
pub mod sync;
mod system;
pub mod templates;
pub mod text;
pub mod timeline;
pub mod typeset;
pub mod undo;
pub mod upgrade;
pub mod vault;
pub mod versions;
pub mod when;
pub mod word;
pub mod words;

pub use project::{Book, Form, NoteKind, Project, Scene};
pub use vault::Vault;
