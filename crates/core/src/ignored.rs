//! What `check` suggested and the writer chose to ignore, so Story Time doesn't bring it up again.
//! Every check is only a suggestion: the writer may mean it, or it may be the plot.
//!
//! The list is `.story-time/ignored.toml`: a table for each world, and in it, for each kind of
//! suggestion, what it was about. It says nothing of the details, such as when two scenes happen,
//! so a suggestion stays ignored however the notes change. Notes go by their file names, a scene's
//! with its book's (`sample-story/arrival`) since scenes in different books can share a name, and
//! [`follow`] keeps up when one is renamed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::META_DIR;
use crate::note::write_atomically;
use crate::project::BOOKS_DIR;
use crate::text::is_slug;
use crate::vault::Vault;

pub const IGNORED_FILE: &str = "ignored.toml";

const HEADER: &str = "\
# What Check suggested and you chose to ignore, so Story Time doesn't mention it again. To hear
# about one again, find it under \"Ignored\" at the end of Check in the app, or delete its line.
";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    /// A link to no note, by its target.
    NoNote,
    /// A link that could mean several notes, by its target.
    AmbiguousLink,
    /// A link by a note's name rather than its file name, by its target.
    AliasLink,
    /// An entry in a list of books or a book's contents that isn't one of its books or scenes.
    BrokenEntry,
    /// A scene listed more than once.
    Repeated,
    /// A world-bible note no scene mentions.
    NotOnPage,
    /// A word close to a world-bible name: the word, and the word of the name it's close to.
    Spelling,
    /// A file or folder whose name isn't kebab-case, by that name.
    FileName,
    /// A note whose file name no longer matches its name.
    Drifted,
    /// A scene without a status, a synopsis or any words.
    NoStatus,
    NoSynopsis,
    Empty,
    /// A character in two places at once: the character, then the two scenes.
    TwoPlaces,
    /// A scene told by a character before their birth or after their death: the character, then
    /// the scene.
    BeforeBirth,
    AfterDeath,
}

impl Kind {
    pub const ALL: [Kind; 15] = [
        Kind::NoNote,
        Kind::AmbiguousLink,
        Kind::AliasLink,
        Kind::BrokenEntry,
        Kind::Repeated,
        Kind::NotOnPage,
        Kind::Spelling,
        Kind::FileName,
        Kind::Drifted,
        Kind::NoStatus,
        Kind::NoSynopsis,
        Kind::Empty,
        Kind::TwoPlaces,
        Kind::BeforeBirth,
        Kind::AfterDeath,
    ];

    /// The kind as the file, `--json` and the app name it.
    pub fn key(self) -> &'static str {
        match self {
            Kind::NoNote => "no-note",
            Kind::AmbiguousLink => "ambiguous-link",
            Kind::AliasLink => "alias-link",
            Kind::BrokenEntry => "broken-entry",
            Kind::Repeated => "repeated",
            Kind::NotOnPage => "not-on-page",
            Kind::Spelling => "spelling",
            Kind::FileName => "file-name",
            Kind::Drifted => "drifted",
            Kind::NoStatus => "no-status",
            Kind::NoSynopsis => "no-synopsis",
            Kind::Empty => "empty",
            Kind::TwoPlaces => "two-places",
            Kind::BeforeBirth => "before-birth",
            Kind::AfterDeath => "after-death",
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|kind| kind.key() == key)
    }

    /// Whether what it's about is notes, rather than text.
    fn names_notes(self) -> bool {
        matches!(
            self,
            Kind::Repeated
                | Kind::NotOnPage
                | Kind::Drifted
                | Kind::NoStatus
                | Kind::NoSynopsis
                | Kind::Empty
                | Kind::TwoPlaces
                | Kind::BeforeBirth
                | Kind::AfterDeath
        )
    }
}

/// Something `check` suggests, by what it's about: enough to know it again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Suggestion {
    pub kind: Kind,
    /// See [`Kind`] for what each one is about.
    pub about: Vec<String>,
}

impl Suggestion {
    pub fn new<S: Into<String>>(kind: Kind, about: impl IntoIterator<Item = S>) -> Suggestion {
        let mut about: Vec<String> = about.into_iter().map(Into::into).collect();
        // Two scenes are the same pair in whichever order they're told.
        if kind == Kind::TwoPlaces && about.len() > 1 {
            about[1..].sort();
        }
        Suggestion { kind, about }
    }

    /// A suggestion about the notes at `paths`.
    pub fn notes<'a>(
        vault: &Vault,
        kind: Kind,
        paths: impl IntoIterator<Item = &'a Path>,
    ) -> Suggestion {
        let keys = paths.into_iter().map(|path| match key(vault, path) {
            Some((_, key)) => key,
            None => vault.display(path),
        });
        Suggestion::new(kind, keys)
    }

    /// The suggestion a front end means by its kind's key and what it's about.
    pub fn from_key(kind: &str, about: Vec<String>) -> Result<Suggestion> {
        let kind = Kind::from_key(kind)
            .with_context(|| format!("there is no kind of suggestion called {kind}"))?;
        Ok(Suggestion::new(kind, about))
    }
}

/// The world a note is in, by its folder name, and what the list calls the note: its file name,
/// after its book's folder name if it's in a folder of a book's, as scenes are.
fn key(vault: &Vault, path: &Path) -> Option<(String, String)> {
    let shown = vault.display(path);
    let parts: Vec<&str> = shown
        .strip_suffix(".md")
        .unwrap_or(&shown)
        .split('/')
        .collect();
    let (world, name) = (parts.first()?, parts.last()?);
    let name = match parts[1..] {
        [BOOKS_DIR, book, _, .., name] => format!("{book}/{name}"),
        _ => name.to_string(),
    };
    (parts.len() > 1).then(|| (world.to_string(), name))
}

/// By world (its folder name), then by kind. Kinds are kept as written, so a kind that only a
/// newer Story Time knows stays in the file.
type Worlds = BTreeMap<String, BTreeMap<String, BTreeSet<Vec<String>>>>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ignored {
    worlds: Worlds,
}

fn path(vault: &Vault) -> PathBuf {
    vault.root.join(META_DIR).join(IGNORED_FILE)
}

impl Ignored {
    /// What's ignored on this bookshelf; a missing file is nothing.
    pub fn load(vault: &Vault) -> Result<Ignored> {
        let path = path(vault);
        let reading = || format!("reading {}", vault.display(&path));
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Ignored::default()),
            Err(e) => return Err(e).with_context(reading),
        };
        let worlds = toml::from_str(&text).with_context(reading)?;
        Ok(Ignored { worlds })
    }

    fn save(&self, vault: &Vault) -> Result<()> {
        // One line for each, so the file reads as a list and git compares it line by line.
        let quoted = |text: &str| toml::Value::from(text).to_string();
        let key = |text: &str| match is_slug(text) {
            true => text.to_string(),
            false => quoted(text),
        };
        let mut text = HEADER.to_string();
        for (world, kinds) in &self.worlds {
            text += &format!("\n[{}]\n", key(world));
            for (kind, all) in kinds {
                text += &format!("{} = [\n", key(kind));
                for about in all {
                    let about: Vec<String> = about.iter().map(|part| quoted(part)).collect();
                    text += &format!("    [{}],\n", about.join(", "));
                }
                text += "]\n";
            }
        }
        write_atomically(&path(vault), &text)
    }

    /// Whether the writer ignores this suggestion about `world`.
    pub fn has(&self, world: &str, suggestion: &Suggestion) -> bool {
        self.worlds
            .get(world)
            .and_then(|kinds| kinds.get(suggestion.kind.key()))
            .is_some_and(|all| all.contains(&suggestion.about))
    }

    fn insert(&mut self, world: &str, suggestion: &Suggestion) {
        self.worlds
            .entry(world.to_string())
            .or_default()
            .entry(suggestion.kind.key().to_string())
            .or_default()
            .insert(suggestion.about.clone());
    }

    fn remove(&mut self, world: &str, suggestion: &Suggestion) {
        let Some(kinds) = self.worlds.get_mut(world) else {
            return;
        };
        if let Some(all) = kinds.get_mut(suggestion.kind.key()) {
            all.remove(&suggestion.about);
        }
        kinds.retain(|_, all| !all.is_empty());
        self.worlds.retain(|_, kinds| !kinds.is_empty());
    }

    /// Changes the list for notes that have moved (paths from and to), as a rename moves them.
    fn follow(&mut self, vault: &Vault, moved: &[(PathBuf, PathBuf)]) {
        let moves: Vec<_> = moved
            .iter()
            .filter_map(|(from, to)| Some((key(vault, from)?, key(vault, to)?)))
            .collect();
        let Some(((from, _), (to, _))) = moves.first() else {
            return;
        };
        let Some(mut kinds) = self.worlds.remove(from) else {
            return;
        };
        let names: HashMap<&str, &str> = moves
            .iter()
            .map(|((_, from), (_, to))| (from.as_str(), to.as_str()))
            .collect();
        for (key, all) in &mut kinds {
            let Some(kind) = Kind::from_key(key).filter(|kind| kind.names_notes()) else {
                continue;
            };
            *all = std::mem::take(all)
                .into_iter()
                .map(|about| {
                    let now = about
                        .iter()
                        .map(|name| *names.get(name.as_str()).unwrap_or(&name.as_str()));
                    Suggestion::new(kind, now).about
                })
                .collect();
        }
        self.worlds.insert(to.clone(), kinds);
    }
}

/// Ignores suggestions about `world` (its folder name), or with `ignore` false, lets them be made
/// again. If the list can't be read it's left as it is, so nothing in it is lost.
pub fn ignore(vault: &Vault, world: &str, suggestions: &[Suggestion], ignore: bool) -> Result<()> {
    let before = Ignored::load(vault)
        .context("The list of what you've ignored has a mistake in it, so nothing was changed")?;
    let mut after = before.clone();
    for suggestion in suggestions {
        match ignore {
            true => after.insert(world, suggestion),
            false => after.remove(world, suggestion),
        }
    }
    match after == before {
        true => Ok(()),
        false => after.save(vault),
    }
}

/// Keeps the list true once notes have moved. The rename is already done, and at worst something
/// ignored is suggested again, so a list that can't be read or written doesn't fail it.
pub(crate) fn follow(vault: &Vault, moved: &[(PathBuf, PathBuf)]) {
    let Ok(before) = Ignored::load(vault) else {
        return;
    };
    let mut after = before.clone();
    after.follow(vault, moved);
    if after != before {
        let _ = after.save(vault);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scaffold::init_vault;
    use tempfile::TempDir;

    fn shelf() -> (TempDir, Vault) {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        (dir, vault)
    }

    fn about(kind: Kind, about: &[&str]) -> Suggestion {
        Suggestion::new(kind, about.iter().copied())
    }

    #[test]
    fn keeps_a_list_a_person_can_read() {
        let (_dir, vault) = shelf();
        assert_eq!(Ignored::load(&vault).unwrap(), Ignored::default());
        let fire = about(Kind::TwoPlaces, &["mara", "one/the-fire", "one/arrival"]);
        let odd = about(Kind::NoNote, &["The \"Old\" Tom, junior"]);
        ignore(&vault, "sample-world", &[fire.clone(), odd.clone()], true).unwrap();
        let text = fs::read_to_string(path(&vault)).unwrap();
        assert!(
            text.contains(
                "\n[sample-world]\nno-note = [\n    ['The \"Old\" Tom, junior'],\n]\n\
                 two-places = [\n    [\"mara\", \"one/arrival\", \"one/the-fire\"],\n]\n"
            ),
            "{text}"
        );
        // A folder made outside Story Time can have any name.
        let odd_world = "Sam's [World].2";
        ignore(&vault, odd_world, std::slice::from_ref(&fire), true).unwrap();
        assert!(Ignored::load(&vault).unwrap().has(odd_world, &fire));
        ignore(&vault, odd_world, std::slice::from_ref(&fire), false).unwrap();

        let list = Ignored::load(&vault).unwrap();
        assert!(list.has("sample-world", &fire) && list.has("sample-world", &odd));
        assert!(!list.has("other-world", &fire));

        ignore(&vault, "sample-world", &[fire.clone(), odd], false).unwrap();
        assert_eq!(Ignored::load(&vault).unwrap(), Ignored::default());
    }

    #[test]
    fn loses_nothing_it_cannot_read() {
        let (_dir, vault) = shelf();
        let fire = [about(Kind::Empty, &["one/the-fire"])];
        fs::write(path(&vault), "[w]\nfrom-a-newer-version = [[\"a\"]]\n").unwrap();
        ignore(&vault, "w", &fire, true).unwrap();
        let text = fs::read_to_string(path(&vault)).unwrap();
        assert!(text.contains("from-a-newer-version"), "{text}");
        assert!(Ignored::load(&vault).unwrap().has("w", &fire[0]));

        fs::write(path(&vault), "[w\n").unwrap();
        assert!(ignore(&vault, "w", &fire, true).is_err());
        assert_eq!(fs::read_to_string(path(&vault)).unwrap(), "[w\n");
    }

    #[test]
    fn follows_renamed_notes_books_and_worlds() {
        let (_dir, vault) = shelf();
        let all = [
            about(Kind::TwoPlaces, &["mara", "one/arrival", "one/the-fire"]),
            about(Kind::Empty, &["two/arrival"]),
            about(Kind::Spelling, &["mara", "Mara"]),
        ];
        ignore(&vault, "w", &all, true).unwrap();
        let moved = |from: &str, to: &str| (vault.path(from), vault.path(to));
        follow(
            &vault,
            &[moved(
                "w/bible/characters/mara.md",
                "w/bible/characters/maria.md",
            )],
        );
        follow(
            &vault,
            &[
                moved(
                    "w/books/one/scenes/arrival.md",
                    "new/books/uno/scenes/arrival.md",
                ),
                moved(
                    "w/books/one/scenes/the-fire.md",
                    "new/books/uno/scenes/a-fire.md",
                ),
            ],
        );
        let list = Ignored::load(&vault).unwrap();
        assert!(list.has(
            "new",
            &about(Kind::TwoPlaces, &["maria", "uno/arrival", "uno/a-fire"])
        ));
        assert!(list.has("new", &all[1]), "another book's scene");
        assert!(list.has("new", &all[2]), "a word isn't a note");
        assert!(!list.has("w", &all[1]));
    }

    #[test]
    fn every_kind_has_its_own_key() {
        for kind in Kind::ALL {
            assert_eq!(Kind::from_key(kind.key()), Some(kind));
        }
    }
}
