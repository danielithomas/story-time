//! The second copies cloud storage makes. When a note changes on two computers before OneDrive,
//! Dropbox or the like catches up, the service can't merge them, so it keeps one version under the
//! note's name and the other beside it, under a longer one: `arrival-DESKTOP-AB12CD.md`.
//!
//! Such a copy is another version of a note, not a note of its own, so nothing lists, counts,
//! links to or compiles it (see [`crate::vault`]). It waits for the writer to choose between the
//! two, as a note synced through git does (`sync.rs`). Whatever they don't keep is handed to a
//! `discard` function: in the app, the system trash.
//!
//! Taking a note for a copy would hide it, so three things must hold: the longer name is one a
//! service gives, which Story Time never would; the note it was made from is beside it; and
//! inside, both go by the same name. Anything else stays a note like any other.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use regex::Regex;

use crate::note::{Note, split_frontmatter, write_atomically};
use crate::scaffold::write_new;
use crate::sync::Choice;
use crate::text::is_slug;
use crate::vault::{Vault, every_note};

/// What the services add to a file's name.
static ADDED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?x)^(?:
            -[A-Za-z0-9-]*[A-Z][A-Za-z0-9-]*            # OneDrive: -DESKTOP-AB12CD
          | \ \([^()]*(?i:conflict)[^()]*\)              # Dropbox, Nextcloud: (Mara's conflicted copy 2026-12-30)
          | \ \([^()]*\d{4}-\d{2}-\d{2}[^()]*\)          # the same in other languages
          | \ ?\[(?i:conflict)[^\[\]]*\]                 # Google Drive: [Conflict]
          | \ ?\(\d+\)                                   # Google Drive: (1)
          | \ \d+                                        # iCloud Drive: arrival 2
          | \.sync-conflict-\d{8}-\d{6}(?:-[A-Z0-9]+)?   # Syncthing
        )$",
    )
    .expect("a valid pattern")
});

/// A second copy of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Copy {
    /// The note it is another version of.
    pub note: PathBuf,
    pub path: PathBuf,
}

/// The shorter names `name` could be a copy of, going by the names alone, longest first.
fn made_from(name: &str) -> impl Iterator<Item = &str> {
    name.char_indices()
        .rev()
        .filter(|(at, _)| *at > 0 && ADDED.is_match(&name[*at..]))
        .map(|(at, _)| &name[..at])
}

/// Whether a service could have named a copy of `original` this (both without extensions).
pub(crate) fn could_be_copy(name: &str, original: &str) -> bool {
    made_from(name).any(|shorter| shorter == original)
}

/// The note that the file at `path` is a second copy of, or `None` if it's a note of its own.
pub(crate) fn original(path: &Path) -> Option<PathBuf> {
    let name = path.file_stem()?.to_str()?;
    // Nearly every note's name is a slug, which no service's addition leaves it.
    if is_slug(name) {
        return None;
    }
    let extension = path.extension()?.to_str()?;
    let note = made_from(name)
        .map(|shorter| path.with_file_name(format!("{shorter}.{extension}")))
        .find(|note| note.is_file() && same_name(note, path))?;
    // A copy can be copied in its turn.
    Some(original(&note).unwrap_or(note))
}

/// Whether two notes go by the same name inside: the one in their properties, else their first
/// heading, else, for a scrap, which has neither, the same properties.
fn same_name(a: &Path, b: &Path) -> bool {
    let (Ok(a_text), Ok(b_text)) = (fs::read_to_string(a), fs::read_to_string(b)) else {
        return false;
    };
    let (one, two) = (Note::parse(a, &a_text), Note::parse(b, &b_text));
    let names = [
        (one.given_name(), two.given_name()),
        (one.heading(), two.heading()),
    ];
    for (one, two) in names {
        if one.is_some() || two.is_some() {
            return one == two;
        }
    }
    let properties = split_frontmatter(&a_text).0;
    properties.is_some_and(|text| !text.trim().is_empty())
        && properties.map(str::trim) == split_frontmatter(&b_text).0.map(str::trim)
}

/// The second copies in `dir` and the folders in it, by path.
pub fn under(dir: &Path) -> Result<Vec<Copy>> {
    let mut copies: Vec<Copy> = every_note(dir)?
        .into_iter()
        .filter_map(|path| original(&path).map(|note| Copy { note, path }))
        .collect();
    copies.sort_by(|a, b| (&a.note, &a.path).cmp(&(&b.note, &b.path)));
    Ok(copies)
}

/// The second copies on the bookshelf, waiting for the writer to choose.
pub fn waiting(vault: &Vault) -> Result<Vec<Copy>> {
    under(&vault.root)
}

/// The copy at `path` of the note at `note`, if it still is one.
pub fn find(note: &Path, path: &Path) -> Result<Copy> {
    if !path.is_file() || original(path).as_deref() != Some(note) {
        bail!("the second copy of this note is no longer there");
    }
    Ok(Copy {
        note: note.to_path_buf(),
        path: path.to_path_buf(),
    })
}

/// Refuses to move, rename or delete `path`, a note or a folder, while a note there has a second
/// copy: the copy would be left behind under a name that no longer says what it is.
pub(crate) fn ensure_none(path: &Path) -> Result<()> {
    let dir = match path.is_dir() {
        true => path,
        false => path.parent().context("a note is in a folder")?,
    };
    match under(dir)?.iter().find(|copy| copy.note.starts_with(path)) {
        Some(copy) => bail!(
            "{} has two versions, because cloud storage kept a second copy of it. Choose which \
             to keep first",
            Note::load(&copy.note)?.title()
        ),
        None => Ok(()),
    }
}

/// Settles a second copy with the writer's choice. The note becomes the version they chose, and
/// each version that isn't in it whole goes to `discard`, so nothing written is lost. If that
/// fails, the versions stay beside the note, still waiting.
pub fn decide(
    copy: &Copy,
    choice: Choice,
    mut discard: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let read = |path: &Path| {
        fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))
    };
    let text = match choice {
        Choice::ThisOne => read(&copy.note)?,
        Choice::TheOther => read(&copy.path)?,
        Choice::Combined(text) => text,
    };
    replace(&copy.note, &text, &mut discard)?;
    discard(&copy.path).context(STILL_THERE)
}

const STILL_THERE: &str = "your choice is saved, but the version you didn't keep is still there";

/// Makes `text` the note at `note`, and hands the version it replaces, if that reads differently,
/// to `discard`. If that fails, the replaced version stays beside the note as a second copy,
/// waiting for the writer to choose; and so it is if they ever restore it from the trash.
pub(crate) fn replace(
    note: &Path,
    text: &str,
    mut discard: impl FnMut(&Path) -> Result<()>,
) -> Result<()> {
    let current =
        fs::read_to_string(note).with_context(|| format!("reading {}", note.display()))?;
    if text == current {
        return Ok(());
    }
    // Named as a copy too, so it is never taken for a note of its own.
    let stem = note.file_stem().unwrap_or_default().to_string_lossy();
    let replaced = (1..)
        .map(|n| note.with_file_name(format!("{stem} (conflicted copy, replaced {n}).md")))
        .find(|path| !path.exists())
        .expect("some number is unused");
    write_new(&replaced, &current)?;
    write_atomically(note, text)?;
    discard(&replaced).context(STILL_THERE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::META_DIR;
    use crate::scaffold::create_bookshelf;
    use tempfile::TempDir;

    #[test]
    fn knows_the_names_services_give() {
        for name in [
            "arrival-DESKTOP-AB12CD",
            "arrival-Maras-PC",
            "arrival-LAPTOP-2",
            "arrival (Mara's conflicted copy 2026-12-30)",
            "arrival (conflicted copy 2026-12-30 151158)",
            "arrival (Copie en conflit de Mara 2026-12-30)",
            "arrival (copia de Mara 2026-12-30)",
            "arrival [Conflict]",
            "arrival (1)",
            "arrival 2",
            "arrival.sync-conflict-20261230-151158-ABCDEF7",
        ] {
            assert!(could_be_copy(name, "arrival"), "{name}");
        }
        for name in [
            "arrival",
            "arrival-2",
            "arrival-again",
            "arrivals",
            "arrival (draft)",
            "arrival - Old",
            "arrival Two",
        ] {
            assert!(!could_be_copy(name, "arrival"), "{name}");
        }
    }

    struct Shelf {
        _dir: TempDir,
        vault: Vault,
    }

    impl Shelf {
        fn new() -> Shelf {
            let dir = TempDir::new().unwrap();
            let root = create_bookshelf(dir.path(), "Shelf").unwrap();
            let vault = Vault::open(root).unwrap();
            Shelf { _dir: dir, vault }
        }

        fn write(&self, name: &str, text: &str) -> PathBuf {
            let path = self.vault.root.join("research").join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, text).unwrap();
            path
        }

        fn waiting(&self) -> Vec<(String, String)> {
            let name = |path: &Path| path.file_name().unwrap().to_string_lossy().into_owned();
            waiting(&self.vault)
                .unwrap()
                .iter()
                .map(|copy| (name(&copy.note), name(&copy.path)))
                .collect()
        }
    }

    fn named(name: &str, body: &str) -> String {
        format!("---\naliases:\n  - {name}\n---\n# {name}\n\n{body}\n")
    }

    #[test]
    fn a_copy_has_its_note_beside_it_and_the_same_name_inside() {
        let shelf = Shelf::new();
        shelf.write("arrival.md", &named("Arrival", "One."));
        shelf.write("arrival-DESKTOP-AB12CD.md", &named("Arrival", "Two."));
        // Copied in its turn.
        shelf.write("arrival-DESKTOP-AB12CD (1).md", &named("Arrival", "Three."));
        // Goes by another name, so it's a note of its own.
        shelf.write("arrival-OLD.md", &named("Arrival, before", "Four."));
        shelf.write("Chapter 1.md", "# One\n");
        shelf.write("Chapter 1 2.md", "# Two\n");
        // Nothing beside it to be a copy of.
        shelf.write("leaving-DESKTOP-AB12CD.md", &named("Leaving", "Five."));
        // The other computer's copy goes with the longest name that fits.
        shelf.write("arrival-2.md", &named("Arrival at Night", "Six."));
        shelf.write("arrival-2-LAPTOP.md", &named("Arrival at Night", "Seven."));
        // Names that say nothing inside aren't enough.
        shelf.write("plain.md", "Some text.\n");
        shelf.write("plain 2.md", "Some text.\n");
        // A scrap has no name, but it has the moment it was captured.
        let scrap = |text| format!("---\ntype: scrap\ncreated: 2026-12-30T09:00\n---\n{text}\n");
        shelf.write("2026-12-30-0900.md", &scrap("Eight."));
        shelf.write("2026-12-30-0900 (1).md", &scrap("Nine."));

        let pair = |a: &str, b: &str| (a.to_string(), b.to_string());
        assert_eq!(
            shelf.waiting(),
            [
                pair("2026-12-30-0900.md", "2026-12-30-0900 (1).md"),
                pair("arrival-2.md", "arrival-2-LAPTOP.md"),
                pair("arrival.md", "arrival-DESKTOP-AB12CD (1).md"),
                pair("arrival.md", "arrival-DESKTOP-AB12CD.md"),
            ]
        );
        // Copies aren't among the bookshelf's files.
        let files = shelf.vault.files().unwrap();
        assert!(files.iter().any(|path| path.ends_with("arrival-OLD.md")));
        assert!(files.iter().any(|path| path.ends_with("plain 2.md")));
        assert!(
            !files
                .iter()
                .any(|path| path.ends_with("arrival-2-LAPTOP.md"))
        );
    }

    #[test]
    fn whatever_is_not_kept_is_discarded_whole() {
        let (one, two) = (named("Arrival", "One."), named("Arrival", "Two."));
        let both = named("Arrival", "One. Two.");
        for (choice, kept, gone) in [
            (Choice::ThisOne, &one, vec![&two]),
            (Choice::TheOther, &two, vec![&one, &two]),
            (Choice::Combined(both.clone()), &both, vec![&one, &two]),
        ] {
            let shelf = Shelf::new();
            let note = shelf.write("arrival.md", &one);
            let path = shelf.write("arrival-LAPTOP.md", &two);
            let copy = find(&note, &path).unwrap();
            let mut discarded = Vec::new();
            decide(&copy, choice, |path| {
                discarded.push(fs::read_to_string(path)?);
                fs::remove_file(path).map_err(Into::into)
            })
            .unwrap();
            assert_eq!(&fs::read_to_string(&note).unwrap(), kept);
            assert_eq!(discarded.iter().collect::<Vec<_>>(), gone);
            assert!(shelf.waiting().is_empty());
            assert!(find(&note, &path).is_err());
        }
    }

    #[test]
    fn versions_stay_when_there_is_no_trash() {
        let shelf = Shelf::new();
        let note = shelf.write("arrival.md", &named("Arrival", "One."));
        let path = shelf.write("arrival-LAPTOP.md", &named("Arrival", "Two."));
        let copy = find(&note, &path).unwrap();
        let error = decide(&copy, Choice::TheOther, |_| bail!("no trash here")).unwrap_err();
        assert!(error.to_string().contains("still there"));
        assert_eq!(fs::read_to_string(&note).unwrap(), named("Arrival", "Two."));
        // Both are still there, neither taken for a note of its own.
        assert_eq!(shelf.waiting().len(), 2);
        assert_eq!(
            crate::scratchpad::research(note.parent().unwrap())
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_note_with_a_copy_is_not_moved_from_under_it() {
        let shelf = Shelf::new();
        let note = shelf.write("arrival.md", &named("Arrival", "One."));
        let other = shelf.write("leaving.md", &named("Leaving", "One."));
        shelf.write("arrival-LAPTOP.md", &named("Arrival", "Two."));
        let refused = crate::rename::rename(&shelf.vault, &note, Some("Landing"));
        assert!(refused.unwrap_err().to_string().contains("two versions"));
        let refused = crate::delete::delete(&shelf.vault, &note, |_| Ok(()));
        assert!(refused.unwrap_err().to_string().contains("two versions"));
        assert!(note.is_file());
        assert!(ensure_none(note.parent().unwrap()).is_err());
        // Other notes are none the worse.
        crate::rename::rename(&shelf.vault, &other, Some("Going")).unwrap();
        assert!(
            !shelf
                .vault
                .root
                .join(META_DIR)
                .join("arrival-LAPTOP.md")
                .exists()
        );
    }
}
