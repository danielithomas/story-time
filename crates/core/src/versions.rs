//! Earlier versions of a note, from the daily backups (`backup.rs`), so nobody has to unzip one to
//! get a page back. [`of`] lists a note's versions, [`text`] reads one, and [`restore`] brings back
//! as much of it as the writer chose. [`missing`] lists notes the backups have and the bookshelf no
//! longer does, and [`bring_back`] returns one to its place.
//!
//! A backup knows a note only by where it was. When an older one has nothing there, the note may
//! have been renamed or moved since, so its versions carry on from a note that had gone by the
//! next backup and is the same inside ([`is_same_note`]).
//!
//! What a note is and what it's called aren't versions of it: an earlier version is always read
//! with the note's present name, type and ID, since its file and the links to it go by them.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use zip::ZipArchive;
use zip::result::ZipError;

use crate::backup;
use crate::compare::sentences;
use crate::copies;
use crate::delete::same_name_in;
use crate::home::Home;
use crate::note::{Note, PropertyValue, remove_properties, set_properties};
use crate::rename;
use crate::scaffold::write_new;
use crate::text::is_slug;
use crate::vault::{Vault, every_note, is_note};
use crate::words::{count_words, prose};

/// A note as one of the backups has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    /// The day of the backup.
    pub day: NaiveDate,
    /// Where the note was then, relative to the bookshelf, with `/` between folders.
    pub place: String,
    /// When the note had last been changed.
    pub changed: NaiveDateTime,
    pub words: usize,
}

/// A note that is in a backup and no longer on the bookshelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Missing {
    pub title: String,
    /// The version in the newest backup that has the note.
    pub version: Version,
}

/// One day's backup, open to read from.
struct Copy {
    day: NaiveDate,
    archive: ZipArchive<File>,
    /// Where each note was.
    places: HashSet<String>,
}

impl Copy {
    fn open(path: &Path) -> Result<Copy> {
        let reading = || format!("reading the backup {}", path.display());
        let day = backup::day(path).with_context(reading)?;
        let archive =
            ZipArchive::new(File::open(path).with_context(reading)?).with_context(reading)?;
        let places = archive
            .file_names()
            .filter_map(|name| Some(name.ok()?.into_owned()))
            .filter(|name| is_note(Path::new(name)) && !name.split('/').any(|p| p.starts_with('.')))
            .collect();
        Ok(Copy {
            day,
            archive,
            places,
        })
    }

    /// The note at `place` and when it had last been changed, or `None` if there was none.
    fn read(&mut self, place: &str) -> Result<Option<(String, NaiveDateTime)>> {
        let mut file = match self.archive.by_name(place) {
            Ok(file) => file,
            Err(ZipError::FileNotFound) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let changed = file
            .last_modified()
            .and_then(|at| {
                NaiveDate::from_ymd_opt(at.year().into(), at.month().into(), at.day().into())?
                    .and_hms_opt(at.hour().into(), at.minute().into(), at.second().into())
            })
            .unwrap_or_else(|| self.day.and_time(NaiveTime::MIN));
        let mut text = String::new();
        file.read_to_string(&mut text)
            .with_context(|| format!("reading {place} in the backup from {}", self.day))?;
        Ok(Some((text, changed)))
    }

    /// Whether the note at `place` was a second copy that cloud storage made of another.
    fn is_second_copy(&self, place: &str) -> bool {
        let (dir, name) = split(place);
        !is_slug(name)
            && self.places.iter().any(|other| {
                let (other_dir, other) = split(other);
                other_dir == dir && copies::could_be_copy(name, other)
            })
    }
}

/// A place's folder, and its name without the extension.
fn split(place: &str) -> (&str, &str) {
    let (dir, name) = place.rsplit_once('/').unwrap_or(("", place));
    (dir, name.rsplit_once('.').map_or(name, |(stem, _)| stem))
}

/// Goes through the backups in `folder`, newest first. One that can't be read, such as one cloud
/// storage hasn't finished bringing down, is passed over, unless none can.
fn each(folder: &Path, mut visit: impl FnMut(Copy) -> Result<()>) -> Result<()> {
    let (mut read, mut failed) = (false, None);
    for path in backup::copies(folder)? {
        match Copy::open(&path).and_then(&mut visit) {
            Ok(()) => read = true,
            Err(e) => failed = failed.or(Some(e)),
        }
    }
    match failed {
        Some(e) if !read => Err(e),
        _ => Ok(()),
    }
}

/// The text without what differs between computers.
fn unix_lines(text: &str) -> String {
    text.replace("\r\n", "\n")
}

/// What the bookshelf had next after a backup: the backup after it, or for the newest one, the
/// bookshelf as it is now.
enum Since<'a> {
    Now(&'a Vault, HashSet<String>),
    Backup(Copy),
}

impl Since<'_> {
    fn now(vault: &Vault) -> Result<Since<'_>> {
        Ok(Since::Now(vault, places(vault)?))
    }

    fn places(&self) -> &HashSet<String> {
        match self {
            Since::Now(_, places) => places,
            Since::Backup(copy) => &copy.places,
        }
    }

    fn read(&mut self, place: &str) -> Result<Option<String>> {
        match self {
            // One that can't be read is no match for anything.
            Since::Now(vault, _) => Ok(fs::read_to_string(vault.path(place)).ok()),
            Since::Backup(copy) => Ok(copy.read(place)?.map(|(text, _)| text)),
        }
    }
}

/// Whether two notes, at different places in one backup and the next, are the same one: by its ID
/// if both have one, or else by having at least half of the older one's prose, sentence for
/// sentence. Under another file name, that has to be enough words to tell, since every new note
/// starts from the same few templates.
fn is_same_note(older: (&str, &str), newer: (&str, &str)) -> bool {
    let ((was, older), (is, newer)) = (older, newer);
    let (older, newer) = (
        Note::parse(Path::new(""), older),
        Note::parse(Path::new(""), newer),
    );
    let ids = (older.frontmatter.str("id"), newer.frontmatter.str("id"));
    if let (Some(older), Some(newer)) = ids {
        return older == newer;
    }
    let newer = prose(&newer.body);
    let newer: HashSet<&str> = sentences(&newer).into_iter().map(str::trim).collect();
    let (mut total, mut shared) = (0, 0);
    for sentence in sentences(&prose(&older.body)) {
        let words = count_words(sentence);
        total += words;
        if newer.contains(sentence.trim()) {
            shared += words;
        }
    }
    shared * 2 >= total && (shared >= 10 || split(was).1 == split(is).1)
}

/// The earlier versions of the note at `path`, newest first, from the backups in `folder`: each
/// one that reads differently from the one after it, the last of them from the note as it is now.
pub fn of(vault: &Vault, folder: &Path, path: &Path) -> Result<Vec<Version>> {
    let current =
        fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let now = Note::parse(path, &current);
    let mut place = vault.display(path);
    // The version last looked at, which the next one back is compared with.
    let mut after = unix_lines(&current);
    let mut since = Since::now(vault)?;
    let mut versions: Vec<Version> = Vec::new();
    each(folder, |mut copy| {
        let mut found = copy.read(&place)?;
        if found.is_none() {
            // The notes that had gone by the next backup, any with this one's file name first.
            let mut gone: Vec<String> = copy.places.difference(since.places()).cloned().collect();
            gone.sort_by_key(|was| (split(was).1 != split(&place).1, was.clone()));
            for was in gone {
                if copy.is_second_copy(&was) {
                    continue;
                }
                if let Some((text, changed)) = copy.read(&was)?
                    && is_same_note((&was, &unix_lines(&text)), (&place, &after))
                {
                    place = was;
                    found = Some((text, changed));
                    break;
                }
            }
        }
        if let Some((text, changed)) = found {
            let text = unix_lines(&as_now(&text, &now));
            if text != after {
                versions.push(Version {
                    day: copy.day,
                    place: place.clone(),
                    changed,
                    words: Note::parse(path, &text).words(),
                });
                after = text;
            } else if let Some(version) = versions.last_mut() {
                // The same version a day earlier: it was written no later than this.
                version.changed = version.changed.min(changed);
            }
        }
        since = Since::Backup(copy);
        Ok(())
    })?;
    Ok(versions)
}

/// Where every note on the bookshelf is, second copies included.
fn places(vault: &Vault) -> Result<HashSet<String>> {
    let notes = every_note(&vault.root)?;
    Ok(notes.iter().map(|path| vault.display(path)).collect())
}

fn read(folder: &Path, day: NaiveDate, place: &str) -> Result<String> {
    let path = backup::copy_on(folder, day);
    if !path.is_file() {
        bail!("the backup from {day} is no longer there");
    }
    match Copy::open(&path)?.read(place)? {
        Some((text, _)) => Ok(text),
        None => bail!("the backup from {day} doesn't have this note"),
    }
}

/// The note at `path` as the backup from `day` has it at `place`, but with the name, type and ID it
/// has now.
pub fn text(folder: &Path, day: NaiveDate, place: &str, path: &Path) -> Result<String> {
    Ok(as_now(&read(folder, day, place)?, &Note::load(path)?))
}

/// An earlier version's text with the name, type and ID of the note as it is `now`.
fn as_now(text: &str, now: &Note) -> String {
    let then = Note::parse(&now.path, text);
    let mut text = match now.given_name() {
        Some(name) if then.given_name().as_ref() != Some(&name) => {
            rename::named(text, &then, &then.title(), &name)
        }
        _ => text.to_string(),
    };
    for key in ["type", "id"] {
        match (now.frontmatter.str(key), then.frontmatter.str(key)) {
            (now, then) if now == then => {}
            (Some(now), _) => text = set_properties(&text, &[(key, PropertyValue::Text(now))]),
            (None, _) => text = remove_properties(&text, &[key]),
        }
    }
    text
}

/// Replaces the note at `path` with `text`: an earlier version of it, or one put together from
/// that and the note as it is. The note as it is goes to `discard`, so nothing written is lost.
pub fn restore(path: &Path, text: &str, discard: impl FnMut(&Path) -> Result<()>) -> Result<()> {
    copies::replace(path, text, discard)
}

/// The notes in the backups in `folder` that aren't on the bookshelf any more, newest first: ones
/// deleted, or lost some other way. Leaves out notes that were renamed or moved, those with nothing
/// written in them, and those whose book or world has gone too, as they'd have no place to return
/// to.
pub fn missing(vault: &Vault, folder: &Path) -> Result<Vec<Missing>> {
    let here = places(vault)?;
    let templates = vault.templates_dir();
    let mut seen = HashSet::new();
    let mut missing = Vec::new();
    let mut since = Since::now(vault)?;
    each(folder, |mut copy| {
        let mut gone: Vec<String> = copy
            .places
            .iter()
            .filter(|place| !here.contains(*place) && !seen.contains(*place))
            .cloned()
            .collect();
        gone.sort();
        // The notes that were new by the next backup, read once if they're needed. A note that had
        // gone by then may have become one of them.
        let mut new: Option<Vec<(String, String)>> = None;
        for place in gone {
            seen.insert(place.clone());
            let path = vault.path(&place);
            if path.starts_with(&templates)
                || copy.is_second_copy(&place)
                || Home::of(vault, &path)?.is_none()
            {
                continue;
            }
            let Some((text, changed)) = copy.read(&place)? else {
                continue;
            };
            let note = Note::parse(&path, &text);
            if note.words() == 0 && note.frontmatter.str("synopsis").is_none() {
                continue;
            }
            if new.is_none() {
                let places: Vec<String> =
                    since.places().difference(&copy.places).cloned().collect();
                let mut read = Vec::new();
                for place in places {
                    if let Some(text) = since.read(&place)? {
                        read.push((place, unix_lines(&text)));
                    }
                }
                new = Some(read);
            }
            let text = unix_lines(&text);
            let renamed = new
                .iter()
                .flatten()
                .any(|(is, newer)| is_same_note((&place, &text), (is, newer)));
            if !renamed {
                missing.push(Missing {
                    title: note.title(),
                    version: Version {
                        day: copy.day,
                        place,
                        changed,
                        words: note.words(),
                    },
                });
            }
        }
        since = Since::Backup(copy);
        Ok(())
    })?;
    Ok(missing)
}

/// Returns a missing note to the bookshelf as the backup from `day` has it, where it was. A scene
/// comes back unplaced, unless the book's contents still list it. Refused if another note has its file name, or if its book or world has
/// gone. Returns its path.
pub fn bring_back(vault: &Vault, folder: &Path, day: NaiveDate, place: &str) -> Result<PathBuf> {
    let path = vault.path(place);
    let inside = is_note(&path)
        && Path::new(place).components().all(|part| {
            matches!(part, Component::Normal(name) if !name.to_string_lossy().starts_with('.'))
        });
    let home = match inside {
        true => Home::of(vault, &path)?,
        false => None,
    };
    let taken = match &home {
        None => bail!("{place} has no book or world on this bookshelf to go back to"),
        Some(Home::Scene { project, book }) => same_name_in(project, Some(book), &path)?,
        Some(Home::Bible { project, .. })
        | Some(Home::Research {
            project: Some(project),
            ..
        })
        | Some(Home::Scrap {
            project: Some(project),
        }) => same_name_in(project, None, &path)?,
        Some(_) => None,
    };
    if let Some(other) = taken.or_else(|| path.exists().then(|| path.clone())) {
        bail!(
            "{} has the same file name: rename that note, then bring this one back",
            vault.display(&other)
        );
    }
    let text = read(folder, day, place)?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    write_new(&path, &text)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backup::back_up;
    use crate::project::{Book, Form, Project};
    use crate::scaffold::{NewBook, NewProject, add_scene, create_bookshelf, create_project};
    use crate::structures::FREEFORM;
    use std::time::{Duration, SystemTime};
    use tempfile::TempDir;

    const LONG: &str = "She waited on the wall until the last of the boats was in.";

    struct Shelf {
        _dir: TempDir,
        vault: Vault,
        project: Project,
        book: Book,
        backups: PathBuf,
        day: NaiveDate,
    }

    impl Shelf {
        fn new() -> Shelf {
            let dir = TempDir::new().unwrap();
            let root = create_bookshelf(dir.path(), "Shelf").unwrap();
            let vault = Vault::open(root).unwrap();
            let day = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
            let new = NewProject {
                world: None,
                book: NewBook {
                    title: "Sample",
                    form: Form::Novel,
                    target: None,
                    structure: &FREEFORM,
                    premise: None,
                },
            };
            let (project, book) = create_project(&vault, &new, day).unwrap();
            let backups = dir.path().join("backups");
            Shelf {
                _dir: dir,
                vault,
                project,
                book,
                backups,
                day,
            }
        }

        fn scene(&self, name: &str, body: &str) -> PathBuf {
            let book = Book::load(&self.book.dir, &self.project.slug)
                .unwrap()
                .unwrap();
            let place = crate::contents::Place::End;
            let path = add_scene(&self.vault, &self.project, &book, name, place, self.day)
                .unwrap()
                .path;
            self.write(&path, name, body);
            path
        }

        fn write(&self, path: &Path, name: &str, body: &str) {
            let text = format!(
                "---\ntype: scene\naliases:\n  - {name}\nstatus: draft\n---\n# {name}\n\n{body}\n"
            );
            fs::write(path, text).unwrap();
        }

        /// Backs up as on the next day.
        fn back_up(&mut self) {
            let at = self.day.and_hms_opt(18, 0, 0).unwrap();
            // Make the copy before look old, so this one is made.
            for copy in backup::copies(&self.backups).unwrap() {
                let old = SystemTime::now() - Duration::from_secs(3600);
                let file = File::options().write(true).open(copy).unwrap();
                file.set_modified(old).unwrap();
            }
            back_up(&self.vault, &self.backups, at)
                .unwrap()
                .expect("a copy");
            self.day = self.day.succ_opt().unwrap();
        }

        fn versions(&self, path: &Path) -> Vec<(String, usize)> {
            of(&self.vault, &self.backups, path)
                .unwrap()
                .into_iter()
                .map(|version| (version.day.to_string(), version.words))
                .collect()
        }

        fn missing(&self) -> Vec<Missing> {
            missing(&self.vault, &self.backups).unwrap()
        }
    }

    fn to_nowhere(path: &Path) -> Result<()> {
        fs::remove_file(path).map_err(Into::into)
    }

    #[test]
    fn lists_each_version_that_reads_differently() {
        let mut shelf = Shelf::new();
        let path = shelf.scene("Arrival", "One.");
        assert!(shelf.versions(&path).is_empty(), "no backups yet");
        shelf.back_up();
        shelf.back_up();
        shelf.write(&path, "Arrival", "One. Two.");
        shelf.back_up();
        // Windows line endings are no difference.
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace('\n', "\r\n")).unwrap();
        shelf.back_up();
        let day = |n: u32, words| (format!("2026-12-0{n}"), words);
        assert_eq!(
            shelf.versions(&path),
            [day(2, 1)],
            "the latest reads the same as now"
        );
        shelf.write(&path, "Arrival", "One. Two. Three.");
        assert_eq!(shelf.versions(&path), [day(4, 2), day(2, 1)]);

        // A backup that can't be read doesn't hide the others.
        fs::write(shelf.backups.join("2026-12-04.zip"), "cut short").unwrap();
        assert_eq!(shelf.versions(&path), [day(3, 2), day(2, 1)]);
        for copy in backup::copies(&shelf.backups).unwrap() {
            fs::write(copy, "cut short").unwrap();
        }
        assert!(of(&shelf.vault, &shelf.backups, &path).is_err());
    }

    #[test]
    fn follows_a_note_back_through_a_rename() {
        let mut shelf = Shelf::new();
        let path = shelf.scene("Arrival", &format!("{LONG}\n\nOne."));
        // Another note that goes the same day, and one too like it to tell apart by its template.
        let other = shelf.scene(
            "Elsewhere",
            "Nothing in common with the other one at all, not a line.",
        );
        shelf.back_up();
        fs::remove_file(other).unwrap();
        let renamed = rename::rename(&shelf.vault, &path, Some("Landfall")).unwrap();
        let versions = of(&shelf.vault, &shelf.backups, &renamed.path).unwrap();
        assert_eq!(versions, [], "a new name alone isn't a new version");
        // Edited the same day too, in the middle of a paragraph.
        shelf.write(&renamed.path, "Landfall", &format!("{LONG} Two now."));
        shelf.back_up();
        shelf.write(&renamed.path, "Landfall", "All new.");

        let versions = of(&shelf.vault, &shelf.backups, &renamed.path).unwrap();
        let places: Vec<_> = versions.iter().map(|v| split(&v.place).1).collect();
        assert_eq!(places, ["landfall", "arrival"]);
        // The version from before has the name the note has now.
        let old = &versions[1];
        let text = text(&shelf.backups, old.day, &old.place, &renamed.path).unwrap();
        assert!(
            text.contains("- Landfall\n") && text.contains("# Landfall\n"),
            "{text}"
        );
        assert!(text.contains(LONG) && !text.contains("Arrival"), "{text}");
    }

    #[test]
    fn a_short_note_is_known_by_its_file_name_when_it_moves() {
        let mut shelf = Shelf::new();
        let path = shelf.scene("Arrival", "One. Two.");
        shelf.scene("Elsewhere", "One. Two.");
        shelf.back_up();
        let scrap = shelf.project.scratchpad_dir().join("arrival.md");
        fs::create_dir_all(scrap.parent().unwrap()).unwrap();
        fs::rename(&path, &scrap).unwrap();
        fs::remove_file(shelf.book.scenes_dir().join("elsewhere.md")).unwrap();
        shelf.write(&scrap, "Arrival", "One. Two. Three.");
        let versions = of(&shelf.vault, &shelf.backups, &scrap).unwrap();
        let places: Vec<_> = versions.iter().map(|v| split(&v.place).1).collect();
        assert_eq!(places, ["arrival"]);
        // Too few words to say the other became this one: better listed than lost.
        let titles: Vec<_> = shelf.missing().into_iter().map(|m| m.title).collect();
        assert_eq!(titles, ["Elsewhere"]);
    }

    #[test]
    fn restoring_keeps_what_the_note_is_and_what_it_replaces() {
        let mut shelf = Shelf::new();
        let path = shelf.scene("Arrival", "One.");
        shelf.back_up();
        let now = "---\ntype: scrap\naliases:\n  - Arrival\n---\nTwo.\n";
        fs::write(&path, now).unwrap();
        let [version] = &of(&shelf.vault, &shelf.backups, &path).unwrap()[..] else {
            panic!("one version");
        };
        let earlier = text(&shelf.backups, version.day, &version.place, &path).unwrap();
        assert!(
            earlier.contains("type: scrap\n") && earlier.contains("One."),
            "{earlier}"
        );
        let mut discarded = Vec::new();
        restore(&path, &earlier, |path| {
            discarded.push(fs::read_to_string(path)?);
            to_nowhere(path)
        })
        .unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), earlier);
        assert_eq!(discarded, [now]);
        // The same again changes nothing, and has nothing to discard.
        restore(&path, &earlier, |_| panic!("nothing to discard")).unwrap();

        let gone = NaiveDate::from_ymd_opt(2025, 1, 1).unwrap();
        assert!(text(&shelf.backups, gone, &version.place, &path).is_err());
    }

    #[test]
    fn finds_missing_notes_and_brings_them_back() {
        let mut shelf = Shelf::new();
        let arrival = shelf.scene("Arrival", &format!("{LONG}\n\nOne."));
        let night = shelf.scene(
            "Night",
            "Dark, and nobody about but the two of them and the dog.",
        );
        shelf.scene("Blank", "");
        shelf.back_up();
        assert!(shelf.missing().is_empty());

        // Renamed, then deleted under its new name; and one with nothing in it goes too.
        let landfall = rename::rename(&shelf.vault, &arrival, Some("Landfall")).unwrap();
        rename::rename(&shelf.vault, &night, Some("Nightfall")).unwrap();
        fs::remove_file(shelf.book.scenes_dir().join("blank.md")).unwrap();
        shelf.back_up();
        // Written afresh since it was renamed, so nothing in it is like what it was.
        let nightfall = shelf.book.scenes_dir().join("nightfall.md");
        shelf.write(&nightfall, "Nightfall", "All new.");
        fs::remove_file(&landfall.path).unwrap();

        let found = shelf.missing();
        let titles: Vec<_> = found.iter().map(|m| m.title.as_str()).collect();
        assert_eq!(titles, ["Landfall"], "a renamed note isn't missing");
        let version = &found[0].version;
        let back = bring_back(&shelf.vault, &shelf.backups, version.day, &version.place).unwrap();
        assert_eq!(back, landfall.path);
        assert!(fs::read_to_string(&back).unwrap().contains(LONG));
        assert!(shelf.missing().is_empty());

        // Never over another note, nor under a name the world already has.
        let again = bring_back(&shelf.vault, &shelf.backups, version.day, &version.place);
        assert!(again.unwrap_err().to_string().contains("same file name"));
        fs::remove_file(&back).unwrap();
        let scrap = shelf.project.scratchpad_dir().join("landfall.md");
        fs::create_dir_all(scrap.parent().unwrap()).unwrap();
        fs::write(&scrap, "Another.").unwrap();
        assert!(bring_back(&shelf.vault, &shelf.backups, version.day, &version.place).is_err());
        assert!(!back.exists());
        for place in [
            "../outside.md",
            ".story-time/config.toml",
            "gone/scenes/a.md",
        ] {
            assert!(bring_back(&shelf.vault, &shelf.backups, version.day, place).is_err());
        }

        // With its book gone, there's nowhere to bring it back to.
        fs::remove_dir_all(&shelf.book.dir).unwrap();
        assert!(shelf.missing().is_empty());
    }
}
