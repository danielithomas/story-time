//! World-bible checks: gaps between what a project's scenes mention and what its notes document,
//! contents that don't match the scenes, times that disagree (`continuity.rs`), links Obsidian
//! can't follow, and file names that break the naming rules. Scratchpads are left alone, apart from
//! their file names.
//!
//! All of it is suggestions: nothing here stops a writer doing anything, and what they choose to
//! ignore (`ignored.rs`) is kept apart from the rest.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::config::META_DIR;
use crate::continuity::{self, Conflict};
use crate::copies::{self, Copy};
use crate::ignored::{IGNORED_FILE, Ignored, Kind, Suggestion};
use crate::links::{LinkIndex, Resolution, links};
use crate::note::{Note, PropertyValue, section};
use crate::project::{BOOKS_HEADING, NoteKind, Project, Scene};
use crate::scratchpad;
use crate::spelling::{self, BibleName, NearMiss};
use crate::text::{contains_word, is_slug, slug_matches, slugify};
use crate::timeline;
use crate::vault::Vault;
use crate::words::prose;

/// The world bible: every kind of note except scenes.
pub const BIBLE: [NoteKind; 3] = [NoteKind::Character, NoteKind::Location, NoteKind::World];

/// Link targets, and the notes (by file name) that link to them.
pub type LinkSources = BTreeMap<String, BTreeSet<String>>;

/// A scene to look at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SceneRef {
    pub path: PathBuf,
    /// Its file name, and its own name.
    pub name: String,
    pub title: String,
}

impl SceneRef {
    fn new(scene: &Scene) -> SceneRef {
        SceneRef {
            path: scene.note.path.clone(),
            name: scene.note.name.clone(),
            title: scene.title(),
        }
    }
}

/// Something found that the writer has said to ignore.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredHere {
    pub suggestion: Suggestion,
    /// What it's about, to show the writer: a link, a note's name, or a sentence.
    pub what: String,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Links to no note or file at all.
    pub undocumented: LinkSources,
    /// Links that can mean more than one note. Several notes in the vault share the file name, so
    /// Obsidian may open the wrong one.
    pub ambiguous_links: LinkSources,
    /// Links that name a note by an alias rather than its file name. story-time follows them;
    /// Obsidian doesn't.
    pub alias_links: LinkSources,
    /// Entries in a project's `## Books` or a book's `## Contents` that aren't one of its books or
    /// scenes.
    pub broken_entries: LinkSources,
    /// Scenes listed more than once in their book's contents.
    pub repeated: Vec<SceneRef>,
    /// Bible notes whose name, title and aliases appear in no scene. Only checked once the scenes
    /// have words in them.
    pub not_on_page: Vec<(NoteKind, String)>,
    /// Words in the scenes a typo or a capital away from a world-bible name.
    pub near_misses: Vec<NearMiss>,
    /// Files and folders whose names aren't kebab-case, with the name each should have.
    pub misnamed: Vec<(PathBuf, String)>,
    /// Notes whose file name no longer matches the name in their properties, with the file name
    /// (including `.md`) each should have.
    pub drifted: Vec<(PathBuf, String)>,
    pub without_status: Vec<SceneRef>,
    pub without_synopsis: Vec<SceneRef>,
    pub empty_scenes: Vec<SceneRef>,
    /// Scenes whose times disagree with each other, or with a character's birth or death.
    pub conflicts: Vec<Conflict>,
    /// Files with a mistake in them: notes whose properties can't be read, and the list of what
    /// the writer ignores.
    pub unreadable_frontmatter: Vec<(PathBuf, String)>,
    /// Second copies of the project's notes that cloud storage made, waiting for the writer to
    /// choose between the versions. Nothing else here looks at them.
    pub copies: Vec<Copy>,
    /// What would be in the lists above, had the writer not said to ignore it.
    pub ignored: Vec<IgnoredHere>,
}

impl Report {
    /// Whether there's nothing to report. What the writer ignores doesn't count.
    pub fn is_clean(&self) -> bool {
        self.undocumented.is_empty()
            && self.ambiguous_links.is_empty()
            && self.alias_links.is_empty()
            && self.broken_entries.is_empty()
            && self.repeated.is_empty()
            && self.not_on_page.is_empty()
            && self.near_misses.is_empty()
            && self.misnamed.is_empty()
            && self.drifted.is_empty()
            && self.without_status.is_empty()
            && self.without_synopsis.is_empty()
            && self.empty_scenes.is_empty()
            && self.conflicts.is_empty()
            && self.unreadable_frontmatter.is_empty()
            && self.copies.is_empty()
    }

    /// Moves what the writer ignores from the lists to `ignored`. Files that can't be read and
    /// second copies stay: they're waiting for the writer, not suggestions.
    fn leave_out(&mut self, vault: &Vault, world: &str, list: &Ignored) {
        let mut ignored = Vec::new();
        let mut keep = |suggestion: Suggestion, what: String| {
            let keep = !list.has(world, &suggestion);
            if !keep {
                ignored.push(IgnoredHere { suggestion, what });
            }
            keep
        };
        self.conflicts
            .retain(|conflict| keep(conflict.suggestion(vault), conflict.describe()));
        for (kind, links) in [
            (Kind::NoNote, &mut self.undocumented),
            (Kind::AmbiguousLink, &mut self.ambiguous_links),
            (Kind::AliasLink, &mut self.alias_links),
            (Kind::BrokenEntry, &mut self.broken_entries),
        ] {
            links.retain(|target, _| keep(Suggestion::new(kind, [target]), target.clone()));
        }
        self.not_on_page
            .retain(|(_, name)| keep(Suggestion::new(Kind::NotOnPage, [name]), name.clone()));
        self.near_misses.retain(|miss| {
            let what = format!("{}, close to {}", miss.word, miss.term);
            keep(miss.suggestion(), what)
        });
        for (kind, scenes) in [
            (Kind::Repeated, &mut self.repeated),
            (Kind::NoStatus, &mut self.without_status),
            (Kind::NoSynopsis, &mut self.without_synopsis),
            (Kind::Empty, &mut self.empty_scenes),
        ] {
            scenes.retain(|scene| {
                let suggestion = Suggestion::notes(vault, kind, [scene.path.as_path()]);
                keep(suggestion, scene.title.clone())
            });
        }
        for (kind, files) in [
            (Kind::FileName, &mut self.misnamed),
            (Kind::Drifted, &mut self.drifted),
        ] {
            files.retain(|(path, _)| keep(file_name(vault, kind, path), vault.display(path)));
        }
        self.ignored = ignored;
    }
}

/// The suggestion to rename the file or folder at `path`: a [`Kind::FileName`] or [`Kind::Drifted`].
pub fn file_name(vault: &Vault, kind: Kind, path: &Path) -> Suggestion {
    match kind {
        Kind::Drifted => Suggestion::notes(vault, kind, [path]),
        _ => Suggestion::new(kind, path.file_name().map(|name| name.to_string_lossy())),
    }
}

pub fn check(vault: &Vault, project: &Project) -> Result<Report> {
    let index = LinkIndex::build(vault)?;
    let books = project.books()?;
    let mut report = Report {
        copies: copies::under(&project.dir)?,
        ..Report::default()
    };
    let mut broken = HashSet::new();
    let listed = section(&project.note.body, BOOKS_HEADING).unwrap_or_default();
    for link in links(&listed.join("\n")) {
        let stem = link.target.rsplit('/').next().unwrap_or_default();
        let stem = stem.strip_suffix(".md").unwrap_or(stem).to_lowercase();
        if !books.iter().any(|book| book.slug == stem) {
            broken.insert((project.note.path.clone(), link.target));
        }
    }
    let mut scenes = Vec::new();
    let mut planning = Vec::new();
    for book in &books {
        let contents = book.contents()?;
        for target in &contents.missing {
            broken.insert((book.note.path.clone(), target.clone()));
        }
        report
            .repeated
            .extend(contents.repeated.iter().filter_map(|name| {
                let scene = contents.scenes().find(|scene| scene.note.name == *name)?;
                Some(SceneRef::new(scene))
            }));
        scenes.extend(contents.scenes().cloned());
        planning.push(book.note.clone());
        let flow = book.flow_path();
        if flow.is_file() {
            planning.push(Note::load(&flow)?);
        }
    }
    for (path, target) in &broken {
        let name = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        report
            .broken_entries
            .entry(target.clone())
            .or_default()
            .insert(name);
    }
    let timeline = project.timeline_path();
    if timeline.is_file() {
        planning.push(Note::load(&timeline)?);
    }
    let research = scratchpad::research(&project.research_dir())?;
    let mut bible = Vec::new();
    for kind in BIBLE {
        bible.extend(project.notes(kind)?.into_iter().map(|note| (kind, note)));
    }

    // Scraps are left out: fragments may mention notes that don't exist yet, and captured ones
    // are named by date.
    let notes = scenes
        .iter()
        .map(|s| &s.note)
        .chain([&project.note])
        .chain(planning.iter())
        .chain(research.iter())
        .chain(bible.iter().map(|(_, note)| note));
    for note in notes {
        if let Some(error) = &note.frontmatter_error {
            report
                .unreadable_frontmatter
                .push((note.path.clone(), error.clone()));
        }
        for link in note_links(note) {
            let list = match index.resolve(&note.path, &link.target) {
                Resolution::Missing
                    if broken.contains(&(note.path.clone(), link.target.clone())) =>
                {
                    continue;
                }
                Resolution::Missing => &mut report.undocumented,
                Resolution::Ambiguous(_) => &mut report.ambiguous_links,
                Resolution::Found(_) if !link.is_bare() || has_other_extension(&link.target) => {
                    continue;
                }
                Resolution::Found(_) => {
                    let name = link.target.strip_suffix(".md").unwrap_or(&link.target);
                    match index.notes_named(name) {
                        0 => &mut report.alias_links,
                        1 => continue,
                        _ => &mut report.ambiguous_links,
                    }
                }
            };
            list.entry(link.target)
                .or_default()
                .insert(note.name.clone());
        }
    }

    if scenes.iter().any(|scene| scene.words > 0) {
        let page = scenes
            .iter()
            .map(|scene| prose(&scene.note.body))
            .collect::<Vec<_>>()
            .join("\n");
        // Linked from a scene, or the scene's point of view or location: either way, on the page.
        let linked: HashSet<PathBuf> = scenes
            .iter()
            .flat_map(|s| {
                note_links(&s.note)
                    .into_iter()
                    .map(|link| index.resolve(&s.note.path, &link.target))
            })
            .filter_map(|resolution| match resolution {
                Resolution::Found(path) => Some(path),
                _ => None,
            })
            .collect();
        for (kind, note) in &bible {
            let mut names = vec![note.title()];
            names.extend(note.aliases());
            if !linked.contains(&note.path) && !names.iter().any(|name| contains_word(&page, name))
            {
                report.not_on_page.push((*kind, note.name.clone()));
            }
        }
    }

    let prose_by_scene: Vec<(String, String)> = scenes
        .iter()
        .map(|scene| (scene.note.name.clone(), prose(&scene.note.body)))
        .collect();
    let names: Vec<BibleName> = bible
        .iter()
        .flat_map(|(_, note)| {
            let title = note.title();
            std::iter::once(title.clone())
                .chain(note.aliases())
                .map(move |name| BibleName {
                    note: note.path.clone(),
                    title: title.clone(),
                    name,
                })
        })
        .collect();
    let known: Vec<String> = std::iter::once(project.title())
        .chain(books.iter().map(|book| book.title()))
        .chain(scenes.iter().map(|scene| scene.title()))
        .chain(research.iter().map(Note::title))
        .collect();
    report.near_misses = spelling::near_misses(&prose_by_scene, &names, &known);

    report.misnamed = misnamed(&project.dir)?;
    let all_notes = scenes
        .iter()
        .map(|s| &s.note)
        .chain([&project.note])
        .chain(books.iter().map(|book| &book.note))
        .chain(research.iter())
        .chain(bible.iter().map(|(_, note)| note));
    for note in all_notes {
        if let Some(name) = drifted(note, project) {
            report.drifted.push((note.path.clone(), name));
        }
    }

    for scene in &scenes {
        if scene.status().is_none() {
            report.without_status.push(SceneRef::new(scene));
        }
        if scene.synopsis().is_none() {
            report.without_synopsis.push(SceneRef::new(scene));
        }
        if scene.words == 0 {
            report.empty_scenes.push(SceneRef::new(scene));
        }
    }

    let of_kind = |wanted: NoteKind| -> Vec<Note> {
        let notes = bible.iter().filter(|(kind, _)| *kind == wanted);
        notes.map(|(_, note)| note.clone()).collect()
    };
    report.conflicts = continuity::conflicts(
        &timeline::timeline(project)?,
        &scenes,
        &of_kind(NoteKind::Character),
        &of_kind(NoteKind::Location),
        &index,
    );

    let ignored = Ignored::load(vault).unwrap_or_else(|error| {
        let path = vault.root.join(META_DIR).join(IGNORED_FILE);
        let why = error.root_cause().to_string();
        report.unreadable_frontmatter.push((path, why));
        Ignored::default()
    });
    report.leave_out(vault, &project.slug, &ignored);
    Ok(report)
}

/// Links in a note's body and in its properties, such as a scene's `pov`.
fn note_links(note: &Note) -> Vec<crate::links::Link> {
    let mut found = links(&note.body);
    for (_, value) in note.frontmatter.entries() {
        let texts = match value {
            PropertyValue::Text(text) => vec![text],
            PropertyValue::List(items) => items,
        };
        for text in texts {
            found.extend(links(&text));
        }
    }
    found
}

fn has_other_extension(target: &str) -> bool {
    Path::new(target)
        .extension()
        .is_some_and(|ext| !ext.eq_ignore_ascii_case("md"))
}

/// Files and folders under `dir`, and `dir` itself, whose names aren't kebab-case.
fn misnamed(dir: &Path) -> Result<Vec<(PathBuf, String)>> {
    let mut found = Vec::new();
    if let Some(name) = suggested_name(dir) {
        found.push((dir.to_path_buf(), name));
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(found),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    let mut paths = entries
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.sort();
    for path in paths {
        if path
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        if path.is_dir() {
            found.extend(misnamed(&path)?);
        } else if copies::original(&path).is_some() {
            // The service named it, and it goes once the writer has chosen.
        } else if let Some(name) = suggested_name(&path) {
            found.push((path, name));
        }
    }
    Ok(found)
}

/// The kebab-case name for a file or folder whose name isn't, keeping a file's extension.
fn suggested_name(path: &Path) -> Option<String> {
    let (stem, extension) = if path.is_dir() {
        (path.file_name()?, None)
    } else {
        (path.file_stem()?, path.extension())
    };
    let stem = stem.to_string_lossy();
    let extension = extension.map(|ext| ext.to_string_lossy().into_owned());
    let lowercase_extension = extension
        .as_ref()
        .is_none_or(|ext| *ext == ext.to_lowercase());
    if is_slug(&stem) && lowercase_extension {
        return None;
    }
    let slug = slugify(&stem);
    (!slug.is_empty()).then(|| match extension {
        Some(ext) => format!("{slug}.{}", ext.to_lowercase()),
        None => slug,
    })
}

/// The file name (with `.md`) a kebab-case note should have, if its name has changed since the
/// file was named. A project may carry the `-world` suffix.
fn drifted(note: &Note, project: &Project) -> Option<String> {
    if !is_slug(&note.name) {
        return None;
    }
    let slug = slugify(&note.given_name()?);
    if slug.is_empty() {
        return None;
    }
    let is_project = note.path == project.note.path;
    let matches = slug_matches(&note.name, &slug)
        || (is_project && slug_matches(&note.name, &format!("{slug}-world")));
    (!matches).then(|| format!("{slug}.md"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contents::Place;
    use crate::ignored::ignore;
    use crate::note::set_section;
    use crate::project::{Book, Form};
    use crate::scaffold::{
        NewBook, NewProject, NewResearch, add_book, add_note, add_research, add_scene, add_scrap,
        create_project, init_vault,
    };
    use crate::structures::FREEFORM;
    use chrono::NaiveDate;
    use std::fs;
    use tempfile::TempDir;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 30).unwrap()
    }

    fn spec(title: &str) -> NewProject<'_> {
        NewProject {
            world: None,
            book: NewBook {
                title,
                form: Form::ShortStory,
                target: None,
                structure: &FREEFORM,
                premise: None,
            },
        }
    }

    fn scene(vault: &Vault, project: &Project, book: &Book, name: &str) -> PathBuf {
        let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
        add_scene(vault, project, &book, name, Place::End, today())
            .unwrap()
            .path
    }

    fn names(scenes: &[SceneRef]) -> Vec<&str> {
        scenes.iter().map(|scene| scene.name.as_str()).collect()
    }

    #[test]
    fn finds_gaps_both_ways() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Other Story"), today()).unwrap();
        for (kind, name) in [
            (NoteKind::Character, "Ada Okafor"),
            (NoteKind::Character, "Old Tom"),
            (NoteKind::Location, "The Array"),
            (NoteKind::World, "Orbital Mechanics"),
        ] {
            add_note(&vault, &project, kind, name, today()).unwrap();
        }
        let ada = project.folder(NoteKind::Character).join("ada-okafor.md");
        let text = fs::read_to_string(&ada)
            .unwrap()
            .replace("  - \"Ada Okafor\"\n", "  - \"Ada Okafor\"\n  - Ada\n");
        fs::write(&ada, text).unwrap();
        let signal = scene(&vault, &project, &book, "Signal");
        fs::write(&signal, "---\nstatus: draft\nsynopsis: Ada hears it.\n---\nAda walked to [[the-array|The Array]] to meet [[Captain Reyes]] at [[Orbital Mechanics]].\n").unwrap();
        scene(&vault, &project, &book, "Empty");

        let report = check(&vault, &project).unwrap();
        assert_eq!(
            report.undocumented.keys().collect::<Vec<_>>(),
            ["Captain Reyes"]
        );
        assert_eq!(
            report.alias_links.keys().collect::<Vec<_>>(),
            ["Orbital Mechanics"],
            "story-time follows an alias; Obsidian needs the file name"
        );
        assert_eq!(
            report.not_on_page,
            [(NoteKind::Character, "old-tom".to_string())]
        );
        assert_eq!(names(&report.without_synopsis), ["empty"]);
        assert!(report.without_status.is_empty());
        assert_eq!(names(&report.empty_scenes), ["empty"]);
        assert!(report.misnamed.is_empty() && report.drifted.is_empty());
        assert!(report.broken_entries.is_empty() && report.repeated.is_empty());
        assert!(!report.is_clean());

        let pov = scene(&vault, &project, &book, "Tom's View");
        fs::write(
            &pov,
            "---\npov: \"[[old-tom|Old Tom]]\"\n---\nThe array hummed.\n",
        )
        .unwrap();
        let report = check(&vault, &project).unwrap();
        assert!(
            report.not_on_page.is_empty(),
            "a POV character is on the page"
        );
    }

    #[test]
    fn flags_near_miss_spellings_of_bible_names() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        let mara = add_note(
            &vault,
            &project,
            NoteKind::Character,
            "Mara Okafor",
            today(),
        )
        .unwrap()
        .path;
        let arrival = scene(&vault, &project, &book, "Arrival");
        let text = fs::read_to_string(&arrival).unwrap()
            + "\nMarra Okafor came ashore, and Marra slept.\n";
        fs::write(&arrival, text).unwrap();
        let report = check(&vault, &project).unwrap();
        assert_eq!(report.near_misses.len(), 1, "{:?}", report.near_misses);
        let miss = &report.near_misses[0];
        assert_eq!(
            (miss.word.as_str(), miss.term.as_str(), miss.name.as_str()),
            ("Marra", "Mara", "Mara Okafor")
        );
        assert_eq!((miss.note.clone(), miss.case_only), (mara.clone(), false));
        assert_eq!(miss.scenes.iter().collect::<Vec<_>>(), ["arrival"]);
        assert!(!report.is_clean());

        // A variant that's meant stops being flagged once it's one of the note's other names.
        let note = fs::read_to_string(&mara)
            .unwrap()
            .replace("  - \"Mara Okafor\"", "  - \"Mara Okafor\"\n  - Marra");
        fs::write(&mara, note).unwrap();
        assert!(check(&vault, &project).unwrap().near_misses.is_empty());
    }

    #[test]
    fn checks_the_timeline_and_research_but_not_scratchpads() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, _) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        let now = today().and_hms_opt(21, 9, 0).unwrap();
        let scrap = add_scrap(&vault, Some(&project), "[[Not Yet]]", None, now).unwrap();
        let text = fs::read_to_string(&scrap.path)
            .unwrap()
            .replace("type: scrap\n", "type: scrap\naliases: [A Fragment]\n");
        fs::write(&scrap.path, text).unwrap();
        let research = NewResearch {
            name: "Orbits",
            source: None,
            text: Some("See [[Kepler]]."),
            by_agent: false,
        };
        add_research(&vault, Some(&project), &research, today()).unwrap();
        let timeline = project.timeline_path();
        let text = fs::read_to_string(&timeline).unwrap() + "- Year 1: [[The Founding]]\n";
        fs::write(&timeline, text).unwrap();

        let report = check(&vault, &project).unwrap();
        assert_eq!(
            report.undocumented.keys().collect::<Vec<_>>(),
            ["Kepler", "The Founding"]
        );
        assert!(
            report.drifted.is_empty(),
            "a captured note keeps its date: {:?}",
            report.drifted
        );
        assert!(report.misnamed.is_empty());
    }

    #[test]
    fn reports_contents_that_do_not_match_the_scenes() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        scene(&vault, &project, &book, "Arrival");
        add_note(&vault, &project, NoteKind::Character, "Mara", today()).unwrap();
        let content = fs::read_to_string(&book.note.path).unwrap();
        let lines = [
            "- [[arrival]]",
            "- [[mara]]",
            "- [[not-written]]",
            "- [[arrival]]",
        ]
        .map(String::from);
        fs::write(&book.note.path, set_section(&content, "Contents", &lines)).unwrap();
        let content = fs::read_to_string(&project.note.path).unwrap();
        let lines = ["- [[sample-story|Sample Story]]", "- [[sequel]]"].map(String::from);
        fs::write(&project.note.path, set_section(&content, "Books", &lines)).unwrap();
        let project = Project::load(&project.dir).unwrap().unwrap();

        let report = check(&vault, &project).unwrap();
        assert_eq!(
            report.broken_entries.keys().collect::<Vec<_>>(),
            ["mara", "not-written", "sequel"],
            "a character isn't a scene"
        );
        assert_eq!(
            report.broken_entries["sequel"].iter().next().unwrap(),
            "sample-story-world"
        );
        assert_eq!(names(&report.repeated), ["arrival"]);
        assert!(
            report.undocumented.is_empty(),
            "reported once, as entries: {:?}",
            report.undocumented
        );
    }

    #[test]
    fn reports_names_and_links_obsidian_cannot_follow() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        let (other, _) = create_project(&vault, &spec("Other Story"), today()).unwrap();
        for project in [&project, &other] {
            add_note(&vault, project, NoteKind::Character, "Ada Okafor", today()).unwrap();
        }
        let signal = scene(&vault, &project, &book, "Signal");
        fs::write(&signal, "Ada and [[ada-okafor|her]] sister.\n").unwrap();
        let characters = project.folder(NoteKind::Character);
        fs::write(
            characters.join("Old Tom.md"),
            "---\naliases: [Old Tom]\n---\n",
        )
        .unwrap();
        fs::write(project.folder(NoteKind::World).join("Map.PNG"), "").unwrap();
        let ada = characters.join("ada-okafor.md");
        let text = fs::read_to_string(&ada)
            .unwrap()
            .replace("Ada Okafor", "Ada Mensah");
        fs::write(&ada, text).unwrap();

        let report = check(&vault, &project).unwrap();
        assert_eq!(
            report.ambiguous_links.keys().collect::<Vec<_>>(),
            ["ada-okafor"],
            "story-time knows which Ada; Obsidian sees two"
        );
        assert_eq!(
            report.misnamed,
            [
                (characters.join("Old Tom.md"), "old-tom.md".to_string()),
                (
                    project.folder(NoteKind::World).join("Map.PNG"),
                    "map.png".to_string()
                ),
            ]
        );
        assert_eq!(report.drifted, [(ada, "ada-mensah.md".to_string())]);
    }

    #[test]
    fn every_suggestion_can_be_ignored() {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        for name in ["Mara Okafor", "Old Tom"] {
            add_note(&vault, &project, NoteKind::Character, name, today()).unwrap();
        }
        let signal = scene(&vault, &project, &book, "Signal");
        fs::write(&signal, "Marra met [[Mara Okafor]] and [[nobody]].\n").unwrap();
        scene(&vault, &project, &book, "Empty");
        let characters = project.folder(NoteKind::Character);
        fs::write(characters.join("Bad Name.md"), "").unwrap();
        fs::rename(characters.join("old-tom.md"), characters.join("tom.md")).unwrap();
        let text = fs::read_to_string(&book.note.path).unwrap();
        let listed = ["signal", "empty", "signal", "gone"].map(|name| format!("- [[{name}]]"));
        fs::write(&book.note.path, set_section(&text, "Contents", &listed)).unwrap();

        let found = check(&vault, &project).unwrap();
        for count in [
            found.undocumented.len(),
            found.alias_links.len(),
            found.broken_entries.len(),
            found.repeated.len(),
            found.not_on_page.len(),
            found.near_misses.len(),
            found.misnamed.len(),
            found.drifted.len(),
            found.without_status.len(),
            found.without_synopsis.len(),
            found.empty_scenes.len(),
        ] {
            assert!(count > 0, "{found:?}");
        }
        assert!(found.ignored.is_empty());

        let everything: Vec<Suggestion> = [
            Suggestion::new(Kind::NoNote, ["nobody"]),
            Suggestion::new(Kind::AliasLink, ["Mara Okafor"]),
            Suggestion::new(Kind::BrokenEntry, ["gone"]),
            Suggestion::new(Kind::Repeated, ["sample-story/signal"]),
            Suggestion::new(Kind::NoStatus, ["sample-story/signal"]),
        ]
        .into_iter()
        .chain(
            [Kind::NoSynopsis, Kind::Empty]
                .into_iter()
                .flat_map(|kind| ["signal", "empty"].map(|s| (kind, format!("sample-story/{s}"))))
                .map(|(kind, scene)| Suggestion::new(kind, [scene])),
        )
        .chain(found.near_misses.iter().map(NearMiss::suggestion))
        .chain(
            found
                .not_on_page
                .iter()
                .map(|(_, name)| Suggestion::new(Kind::NotOnPage, [name])),
        )
        .chain(
            found
                .misnamed
                .iter()
                .map(|(path, _)| file_name(&vault, Kind::FileName, path)),
        )
        .chain(
            found
                .drifted
                .iter()
                .map(|(path, _)| file_name(&vault, Kind::Drifted, path)),
        )
        .collect();
        ignore(&vault, &project.slug, &everything, true).unwrap();
        let report = check(&vault, &project).unwrap();
        assert!(report.is_clean(), "{report:?}");
        assert!(report.ignored.len() >= 12, "{:?}", report.ignored);

        // A list with a mistake in it hides nothing, and says so.
        let list = dir.path().join(META_DIR).join(IGNORED_FILE);
        fs::write(&list, "[sample-story-world\n").unwrap();
        let report = check(&vault, &project).unwrap();
        assert!(report.ignored.is_empty() && !report.undocumented.is_empty());
        assert_eq!(report.unreadable_frontmatter[0].0, list);
    }

    #[test]
    fn ignoring_a_scene_leaves_its_namesake_in_another_book() {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let (project, book) = create_project(&vault, &spec("Sample Story"), today()).unwrap();
        let sequel = add_book(&vault, &project, &spec("The Sequel").book, today()).unwrap();
        scene(&vault, &project, &book, "Arrival");
        scene(&vault, &project, &sequel, "Arrival");
        let empty = |report: &Report| -> Vec<PathBuf> {
            let scenes = report.empty_scenes.iter();
            scenes.map(|scene| scene.path.clone()).collect()
        };
        let both = empty(&check(&vault, &project).unwrap());
        assert_eq!(both.len(), 2);
        let first = Suggestion::notes(&vault, Kind::Empty, [both[0].as_path()]);
        ignore(&vault, &project.slug, &[first], true).unwrap();
        assert_eq!(empty(&check(&vault, &project).unwrap()), both[1..]);
    }
}
