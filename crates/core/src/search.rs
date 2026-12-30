//! Finding and reading notes across a bookshelf, for the app, agents and scripts: every note
//! listed with what it is and where it belongs, notes searched for words, and one note found by
//! its name or path, to read. Nothing here changes the bookshelf.

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::note::{Note, PropertyValue, split_frontmatter};
use crate::project::{BIBLE_DIR, BOOKS_DIR, NoteKind, Project, RESEARCH_DIR, SCRATCHPAD_DIR};
use crate::scratchpad;
use crate::text::natural_cmp;
use crate::vault::{Vault, canonical, markdown_files};
use crate::words::plain_text;

/// What a note is, from where it sits on the bookshelf, and the project and book it belongs to,
/// by their slugs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Placed {
    /// `project` (a project's own note), `book`, `flow`, `scene`, `character`, `location`,
    /// `world`, `timeline`, `research`, `scrap`, or `note` for the ideas file and anything else.
    pub kind: &'static str,
    pub project: Option<String>,
    pub book: Option<String>,
}

/// What the note at `path` is, and where it belongs.
pub fn place(vault: &Vault, path: &Path) -> Placed {
    let placed = |kind| Placed {
        kind,
        project: None,
        book: None,
    };
    if path == vault.ideas_path() {
        return placed("note");
    }
    if path.starts_with(vault.scratchpad_dir()) {
        return placed("scrap");
    }
    if path.starts_with(vault.research_dir()) {
        return placed("research");
    }
    let parts: Vec<String> = vault
        .relative(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let kind = match parts.as_slice() {
        [slug, file] if *file == format!("{slug}.md") => "project",
        [slug, bible, file] if bible == BIBLE_DIR && *file == format!("{slug}-timeline.md") => {
            "timeline"
        }
        [_, folder, _, ..] if folder == SCRATCHPAD_DIR => "scrap",
        [_, folder, _, ..] if folder == RESEARCH_DIR => "research",
        [_, books, book, file] if books == BOOKS_DIR && *file == format!("{book}.md") => "book",
        [_, books, book, file] if books == BOOKS_DIR && *file == format!("{book}-flow.md") => {
            "flow"
        }
        [_, books, _, folder, _, ..]
            if books == BOOKS_DIR && folder == NoteKind::Scene.folder() =>
        {
            "scene"
        }
        [_, bible, folder, _, ..] if bible == BIBLE_DIR => NoteKind::ALL
            .into_iter()
            .find(|kind| kind.is_bible() && kind.folder() == folder.as_str())
            .map_or("note", NoteKind::key),
        _ => "note",
    };
    Placed {
        kind,
        project: (parts.len() > 1).then(|| parts[0].clone()),
        book: match parts.as_slice() {
            [_, books, book, _, ..] if books == BOOKS_DIR => Some(book.clone()),
            _ => None,
        },
    }
}

/// A note on the bookshelf.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    /// Its name: its title or first alias, else its first heading or file name; for a scrap
    /// with none of those, its first few words.
    pub name: String,
    /// The other names it lists in `aliases`.
    pub aliases: Vec<String>,
    pub placed: Placed,
}

/// Every note on the bookshelf, or in one project, in the order of their paths. Templates, and
/// anything in a hidden folder, aren't notes.
pub fn notes(vault: &Vault, project: Option<&Project>) -> Result<Vec<Listed>> {
    let read = read_notes(vault, project)?;
    Ok(read.into_iter().map(|read| read.listed).collect())
}

/// A note as [`notes`] lists it, with what's in it.
struct Read {
    listed: Listed,
    note: Note,
    content: String,
}

fn read_notes(vault: &Vault, project: Option<&Project>) -> Result<Vec<Read>> {
    let dir = project.map_or(vault.root.as_path(), |project| project.dir.as_path());
    let templates = vault.templates_dir();
    let mut found = Vec::new();
    let mut paths = markdown_files(dir)?;
    paths.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    for path in paths {
        if path.starts_with(&templates) {
            continue;
        }
        found.push(read_note(vault, &path)?);
    }
    Ok(found)
}

/// The note at `path`, as [`notes`] lists it, with its text.
pub fn read(vault: &Vault, path: &Path) -> Result<(Listed, String)> {
    let read = read_note(vault, path)?;
    Ok((read.listed, read.content))
}

fn read_note(vault: &Vault, path: &Path) -> Result<Read> {
    let content =
        fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let note = Note::parse(path, &content);
    let placed = place(vault, path);
    let name = if placed.kind == "scrap" {
        scratchpad::label(&note)
    } else {
        note.title()
    };
    let listed = Listed {
        aliases: note.aliases(),
        path: path.to_path_buf(),
        name,
        placed,
    };
    Ok(Read {
        listed,
        note,
        content,
    })
}

/// A note that has every word searched for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub note: Listed,
    /// How many times the words appear in its text and properties, all told.
    pub matches: usize,
    /// A few of the lines they appear in, of its text or its properties, those with the most of
    /// the words first. None for a note with the words only in its name.
    pub excerpts: Vec<Excerpt>,
}

/// A line the words appear in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Excerpt {
    /// The line as written, shortened around the first word found if it's long. A property is
    /// shown as `when: Day 3`, with its links as the names they show.
    pub text: String,
    /// Where the words are in `text`, in bytes, in order.
    pub found: Vec<Range<usize>>,
    /// Where the first of them is in the note, unless it's in a property.
    pub spot: Option<Spot>,
}

/// A place in a note's text, after its properties, as the app's editor counts: lines from 0, and
/// UTF-16 units along the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub line: usize,
    pub column: usize,
    pub length: usize,
}

/// The lines of a note shown for a search.
const EXCERPTS: usize = 3;
/// How long an excerpt can be, in characters, and how much of it comes before the word found.
const EXCERPT_WIDTH: usize = 160;
const EXCERPT_LEAD: usize = 60;

/// The notes on the bookshelf, or in one project, that have every word of `query` (in any case;
/// a "quoted phrase" counts as one), in their name, text or properties. Notes with all the words
/// in their name come first, then those with one of them, then those with the most of them in
/// one line, then those where they appear most.
pub fn search(vault: &Vault, query: &str, project: Option<&Project>) -> Result<Vec<Found>> {
    let terms = terms(query);
    if terms.is_empty() {
        bail!("there is nothing to search for");
    }
    let mut found: Vec<((usize, usize), Found)> = read_notes(vault, project)?
        .into_iter()
        .filter_map(|read| look_in(read, &terms))
        .collect();
    found.sort_by(|(a_close, a), (b_close, b)| {
        b_close
            .cmp(a_close)
            .then(b.matches.cmp(&a.matches))
            .then_with(|| a.note.path.cmp(&b.note.path))
    });
    Ok(found.into_iter().map(|(_, found)| found).collect())
}

/// The note, if it has every one of `terms`, and how close it is to what's wanted: first whether
/// all of them (2) or any (1) are in one of its names, then the most of them in one line.
fn look_in(read: Read, terms: &[Term]) -> Option<((usize, usize), Found)> {
    let Read {
        listed,
        note,
        content,
    } = read;
    let body = fold(&note.body);
    let names: Vec<String> = std::iter::once(&listed.name)
        .chain(&listed.aliases)
        .map(|name| fold(name))
        .collect();
    let properties = properties(&note, &content, &listed.name);
    let mut matches = 0;
    for term in terms {
        let in_properties: usize = properties
            .iter()
            .map(|property| property.look(std::slice::from_ref(term)).1.len())
            .sum();
        let count = term.places(&body).count() + in_properties;
        if count == 0 && !names.iter().any(|name| term.is_in(name)) {
            return None;
        }
        matches += count;
    }
    let has = |text: &str| terms.iter().filter(|term| term.is_in(text)).count();
    let named = match names.iter().map(|name| has(name)).max() {
        Some(count) if count == terms.len() => 2,
        Some(count) if count > 0 => 1,
        _ => 0,
    };
    // A line that only gives the note's name says nothing more.
    let lines = note.body.lines().enumerate();
    let mut excerpts: Vec<(usize, Excerpt)> = lines
        .filter(|(_, line)| fold(line.trim_start_matches('#').trim()) != names[0])
        .filter_map(|(number, line)| Some((has(&fold(line)), in_line(line, number, terms)?)))
        .chain(properties.iter().filter_map(|property| {
            let excerpt = property.excerpt(terms)?;
            Some((has(&fold(&property.look(terms).0)), excerpt))
        }))
        .collect();
    excerpts.sort_by_key(|(has, _)| std::cmp::Reverse(*has));
    let together = excerpts.first().map_or(0, |(has, _)| *has);
    let excerpts = excerpts.into_iter().take(EXCERPTS);
    let found = Found {
        note: listed,
        matches,
        excerpts: excerpts.map(|(_, excerpt)| excerpt).collect(),
    };
    Some(((named, together), found))
}

/// A property to look in: its key, and its value as the writer sees it, or as written when only
/// that has the words, as with the file name in a link.
struct Property {
    key: String,
    shown: String,
    written: String,
}

/// A note's properties, apart from its name. Ones with a mistake in them are taken line by line.
fn properties(note: &Note, content: &str, name: &str) -> Vec<Property> {
    if note.frontmatter_error.is_some() {
        let lines = split_frontmatter(content).0.unwrap_or_default().lines();
        return lines
            .filter_map(|line| line.split_once(':'))
            .map(|(key, value)| Property {
                key: key.trim().to_string(),
                shown: value.trim().to_string(),
                written: value.trim().to_string(),
            })
            .collect();
    }
    note.frontmatter
        .entries()
        .into_iter()
        .filter_map(|(key, value)| {
            let written = match value {
                PropertyValue::Text(text) => text,
                PropertyValue::List(items) if key == "aliases" => {
                    let others = items.into_iter().filter(|alias| alias != name);
                    others.collect::<Vec<_>>().join(", ")
                }
                PropertyValue::List(items) => items.join(", "),
            };
            let named = matches!(key.as_str(), "title" | "aliases") && written == name;
            (!named && !written.trim().is_empty()).then(|| Property {
                shown: plain_text(&written),
                key,
                written,
            })
        })
        .collect()
}

impl Property {
    /// Where the terms are in the property, written as `text`. Its key isn't something the writer
    /// wrote, so `location` finds places rather than every scene with one, unless the words run on
    /// into the value: `"status: draft"`. A note's `type` and `id` are only found that way.
    fn occurrences_in(&self, text: &str, terms: &[Term]) -> Vec<Range<usize>> {
        let key = self.key.chars().count();
        let hidden = matches!(self.key.as_str(), "type" | "id");
        let mut found = occurrences(text, terms);
        found.retain(|at| at.end > key + 1 && (!hidden || at.start <= key));
        found
    }

    /// The property as it's shown for these terms, and where they are in it.
    fn look(&self, terms: &[Term]) -> (String, Vec<Range<usize>>) {
        let shown = format!("{}: {}", self.key, self.shown);
        let found = self.occurrences_in(&shown, terms);
        if !found.is_empty() || self.written == self.shown {
            return (shown, found);
        }
        let written = format!("{}: {}", self.key, self.written);
        let found = self.occurrences_in(&written, terms);
        (written, found)
    }

    fn excerpt(&self, terms: &[Term]) -> Option<Excerpt> {
        let (text, found) = self.look(terms);
        (!found.is_empty()).then(|| shorten(&text, &found, None))
    }
}

/// Text in lower case with plain quotes, a character for a character, so positions in it match the
/// original's.
fn fold(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '‘' | '’' => '\'',
            '“' | '”' => '"',
            _ => c.to_lowercase().next().unwrap_or(c),
        })
        .collect()
}

/// One of the words of a search, or a quoted phrase, in lower case.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Term {
    text: String,
    within: Within,
}

/// Where in a word a term can be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Within {
    /// Anywhere: `house` finds a lighthouse.
    Anywhere,
    /// At the start of one, for a short word that may not be finished: `mar`, on the way to Mara.
    Start,
    /// Only as a word of its own, for a short one with others: `the landing` doesn't want every
    /// "their".
    Alone,
}

/// The longest word that isn't looked for inside others.
const SHORT: usize = 3;

impl Term {
    /// Where the term is in `folded` text, in bytes.
    fn places<'a>(&'a self, folded: &'a str) -> impl Iterator<Item = usize> + 'a {
        let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let places = folded.match_indices(self.text.as_str()).map(|(at, _)| at);
        places.filter(move |&at| {
            let starts = || !letter(folded[..at].chars().next_back());
            let ends = || !letter(folded[at + self.text.len()..].chars().next());
            match self.within {
                Within::Anywhere => true,
                Within::Start => starts(),
                Within::Alone => starts() && ends(),
            }
        })
    }

    fn is_in(&self, folded: &str) -> bool {
        self.places(folded).next().is_some()
    }
}

/// The words of a search: each "quoted phrase" as one.
fn terms(query: &str) -> Vec<Term> {
    let mut texts: Vec<String> = Vec::new();
    for (i, part) in fold(query).split('"').enumerate() {
        let quoted = i % 2 == 1;
        let pieces: Vec<&str> = if quoted {
            vec![part.trim()]
        } else {
            part.split_whitespace().collect()
        };
        for piece in pieces {
            if !piece.is_empty() && !texts.iter().any(|text| text == piece) {
                texts.push(piece.to_string());
            }
        }
    }
    let last = texts.len().saturating_sub(1);
    texts
        .into_iter()
        .enumerate()
        .map(|(i, text)| {
            // Not in scripts such as Chinese, where a word can be one character with no spaces.
            let short = text.len() <= SHORT && text.chars().all(|c| c.is_ascii_alphanumeric());
            let within = match short {
                true if i == last => Within::Start,
                true => Within::Alone,
                false => Within::Anywhere,
            };
            Term { text, within }
        })
        .collect()
}

/// Where the terms are in `text`, in characters: in order, those that overlap taken as one.
fn occurrences(text: &str, terms: &[Term]) -> Vec<Range<usize>> {
    let folded = fold(text);
    let mut all: Vec<Range<usize>> = Vec::new();
    for term in terms {
        let length = term.text.chars().count();
        all.extend(term.places(&folded).map(|at| {
            let start = folded[..at].chars().count();
            start..start + length
        }));
    }
    all.sort_by_key(|at| (at.start, at.end));
    let mut joined: Vec<Range<usize>> = Vec::new();
    for at in all {
        match joined.last_mut() {
            Some(last) if at.start < last.end => last.end = last.end.max(at.end),
            _ => joined.push(at),
        }
    }
    joined
}

/// The line of a note's text, numbered from 0, if it has one of the terms.
fn in_line(line: &str, number: usize, terms: &[Term]) -> Option<Excerpt> {
    let found = occurrences(line, terms);
    let first = found.first()?;
    let units = |from: usize, to: usize| -> usize {
        let part = line.chars().skip(from).take(to - from);
        part.map(char::len_utf16).sum()
    };
    let spot = Spot {
        line: number,
        column: units(0, first.start),
        length: units(first.start, first.end),
    };
    Some(shorten(line, &found, Some(spot)))
}

/// A line trimmed, and shortened around the first of the words found in it if it's long.
fn shorten(line: &str, found: &[Range<usize>], spot: Option<Spot>) -> Excerpt {
    let chars: Vec<char> = line.chars().collect();
    let blank = |c: &&char| c.is_whitespace();
    let mut start = chars.iter().take_while(blank).count();
    let mut end = chars.len() - chars[start..].iter().rev().take_while(blank).count();
    let (full_start, full_end) = (start, end);
    if end - start > EXCERPT_WIDTH {
        let at = found.first().map_or(start, |first| first.start);
        start = at.saturating_sub(EXCERPT_LEAD).max(full_start);
        end = (start + EXCERPT_WIDTH).min(full_end);
        start = start.min(end - EXCERPT_WIDTH);
        // From the start of a word, if there's one before the word found.
        if start > full_start && !chars[start - 1].is_whitespace() {
            let next = chars[start..at].iter().position(|c| c.is_whitespace());
            start += next.unwrap_or(0);
        }
        start += chars[start..end].iter().take_while(blank).count();
        end -= chars[start..end].iter().rev().take_while(blank).count();
    }
    let mut text = String::new();
    if start > full_start {
        text.push('…');
    }
    let mut ranges = Vec::new();
    let mut from = start;
    for at in found.iter().filter(|at| at.start < end && at.end > start) {
        let (first, last) = (at.start.max(start), at.end.min(end));
        text.extend(&chars[from..first]);
        let begins = text.len();
        text.extend(&chars[first..last]);
        ranges.push(begins..text.len());
        from = last;
    }
    text.extend(&chars[from..end]);
    if end < full_end {
        text.push('…');
    }
    Excerpt {
        text,
        found: ranges,
        spot,
    }
}

/// The note `query` means: a path to it, from `cwd` or the bookshelf, or the name, another name
/// or the file name of one note. Only notes that [`notes`] lists can be found, so nothing outside
/// the bookshelf, in a hidden folder or among the templates.
pub fn find(vault: &Vault, cwd: &Path, query: &str) -> Result<PathBuf> {
    let listed = notes(vault, None)?;
    for base in [cwd, vault.root.as_path()] {
        let path = base.join(query);
        // A path to a file elsewhere is answered as any other name that isn't a note's, so
        // nothing is said about what lies outside the bookshelf.
        if let Ok(path) = canonical(&path)
            && listed.iter().any(|note| note.path == path)
        {
            return Ok(path);
        }
    }
    let wanted = fold(query.trim().trim_end_matches(".md"));
    let found: Vec<&Listed> = listed
        .iter()
        .filter(|note| {
            let stem = note.path.file_stem().unwrap_or_default().to_string_lossy();
            fold(&stem) == wanted
                || fold(&note.name) == wanted
                || note.aliases.iter().any(|alias| fold(alias) == wanted)
        })
        .collect();
    match found.as_slice() {
        [] => bail!("no note on this bookshelf is called {}", query.trim()),
        [note] => Ok(note.path.clone()),
        _ => {
            let paths: Vec<String> = found.iter().map(|note| vault.display(&note.path)).collect();
            bail!(
                "several notes are called {}; give the path of the one you mean: {}",
                query.trim(),
                paths.join(", ")
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::example;
    use chrono::NaiveDate;
    use tempfile::TempDir;

    fn shelf() -> (TempDir, Vault) {
        let dir = TempDir::new().unwrap();
        crate::scaffold::init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let now = NaiveDate::from_ymd_opt(2026, 11, 16)
            .unwrap()
            .and_hms_opt(9, 0, 0)
            .unwrap();
        example::add_example(&vault, now).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        (dir, vault)
    }

    #[test]
    fn lists_every_note_with_what_it_is() {
        let (_dir, vault) = shelf();
        let now = NaiveDate::from_ymd_opt(2026, 11, 16)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap();
        let scrap =
            crate::scaffold::add_scrap(&vault, None, "A loose thought.", Some("dictation"), now)
                .unwrap();
        let listed = notes(&vault, None).unwrap();
        let loose = listed.iter().find(|note| note.path == scrap.path).unwrap();
        assert_eq!(
            loose.placed,
            Placed {
                kind: "scrap",
                project: None,
                book: None
            }
        );
        assert_eq!(loose.name, "A loose thought.");
        let kind_of = |name: &str| {
            listed
                .iter()
                .find(|note| note.name == name)
                .map(|note| note.placed.kind)
        };
        assert_eq!(kind_of("Scenes and Chapters"), Some("scene"));
        assert_eq!(kind_of("The Writer"), Some("character"));
        assert!(
            listed
                .iter()
                .all(|note| !note.path.starts_with(vault.templates_dir())),
            "templates aren't notes"
        );
        let scene = listed
            .iter()
            .find(|note| note.name == "Scenes and Chapters")
            .unwrap();
        assert!(scene.placed.project.is_some() && scene.placed.book.is_some());
        let project = vault.projects().unwrap().remove(0);
        let theirs = notes(&vault, Some(&project)).unwrap();
        assert!(!theirs.is_empty() && theirs.len() < listed.len());
        assert!(
            theirs
                .iter()
                .all(|note| note.path.starts_with(&project.dir))
        );
    }

    #[test]
    fn finds_notes_with_every_word() {
        let (_dir, vault) = shelf();
        let found = search(&vault, "chapters CONTENTS", None).unwrap();
        assert!(!found.is_empty());
        assert_eq!(
            found[0].note.name, "Scenes and Chapters",
            "a note named by a word comes first"
        );
        for hit in &found {
            let text = fs::read_to_string(&hit.note.path).unwrap().to_lowercase();
            assert!(text.contains("chapters") && text.contains("contents"));
            assert!(!hit.excerpts.is_empty() && hit.excerpts.len() <= EXCERPTS);
        }
        let chapters = &found[0];
        assert!(
            chapters
                .excerpts
                .iter()
                .all(|line| line.text != "# Scenes and Chapters")
                && chapters.excerpts[0].spot.is_some()
                && chapters.excerpts[2].text.starts_with("synopsis: "),
            "the text comes before the properties, and not the name: {:?}",
            chapters.excerpts
        );
        let by_property = search(&vault, "\"Day 1, morning\"", None).unwrap();
        let scene = by_property
            .iter()
            .find(|hit| hit.note.name == "Scenes and Chapters")
            .unwrap();
        assert!(
            scene.excerpts[0].text.starts_with("when: Day 1, morning")
                && scene.excerpts[0].spot.is_none(),
            "a property is shown when only it has the words: {:?}",
            scene.excerpts
        );
        assert!(search(&vault, "zebra contents", None).unwrap().is_empty());
        assert!(search(&vault, "  ", None).is_err());
    }

    #[test]
    fn a_quoted_phrase_is_one_term() {
        let texts = |query| -> Vec<String> { terms(query).into_iter().map(|t| t.text).collect() };
        assert_eq!(texts(r#"Mara "the Landing" mara"#), ["mara", "the landing"]);
        assert_eq!(texts("“the Landing” Mara’s"), ["the landing", "mara's"]);
        let (_dir, vault) = shelf();
        let phrase = search(&vault, "\"no files of their own\"", None).unwrap();
        assert_eq!(phrase.len(), 1);
        assert_eq!(phrase[0].note.name, "Scenes and Chapters");
    }

    /// The words an excerpt marks as found.
    fn marked(excerpt: &Excerpt) -> Vec<&str> {
        let found = excerpt.found.iter();
        found.map(|at| &excerpt.text[at.clone()]).collect()
    }

    #[test]
    fn says_where_in_the_note_the_words_are() {
        let (_dir, vault) = shelf();
        let project = vault.projects().unwrap().remove(0);
        let book = project.books().unwrap().remove(0);
        let path = book.scenes_dir().join("placeholder.md");
        // Characters of one, two and four bytes, and one that takes two UTF-16 units.
        let text = "---\r\ntype: scene\r\naliases: [Placeholder, Stand-in]\r\n---\r\n# Placeholder\r\n\r\n\
                    \u{20}Älv 🌊 ZEBRA’s and zebra.\r\n";
        fs::write(&path, text).unwrap();
        let found = search(&vault, "zebra's zebra", None).unwrap();
        assert_eq!(found.len(), 1);
        let excerpt = &found[0].excerpts[0];
        assert_eq!(excerpt.text, "Älv 🌊 ZEBRA’s and zebra.");
        assert_eq!(marked(excerpt), ["ZEBRA’s", "zebra"]);
        let spot = excerpt.spot.unwrap();
        let body = Note::load(&path).unwrap().body;
        let line: Vec<u16> = body
            .lines()
            .nth(spot.line)
            .unwrap()
            .encode_utf16()
            .collect();
        let word = &line[spot.column..spot.column + spot.length];
        assert_eq!(String::from_utf16(word).unwrap(), "ZEBRA’s");

        let other_name = &search(&vault, "stand-in", None).unwrap()[0];
        assert_eq!(other_name.excerpts[0].text, "aliases: Stand-in");
        let name = &search(&vault, "placeholder", None).unwrap()[0];
        assert!(
            name.note.path == path && name.excerpts.is_empty(),
            "{name:?}"
        );
    }

    #[test]
    fn looks_at_what_properties_say_rather_than_what_they_are_called() {
        let (_dir, vault) = shelf();
        let with = |query: &str| -> Vec<Found> { search(&vault, query, None).unwrap() };
        let scenes = |found: &[Found]| {
            let scenes = found.iter().filter(|hit| hit.note.placed.kind == "scene");
            scenes.count()
        };
        let all = notes(&vault, None).unwrap();
        let all = all
            .iter()
            .filter(|note| note.placed.kind == "scene")
            .count();
        assert_eq!(scenes(&with("\"type: scene\"")), all);
        assert_eq!(scenes(&with("pov")), 0);
        assert_eq!(scenes(&with("synopsis:")), 0);
        assert!((1..all).contains(&scenes(&with("\"status: draft\""))));

        // By the name a link shows, or by its file name.
        let shown = with("\"location: the binder\"");
        assert_eq!(scenes(&shown), all);
        assert_eq!(marked(&shown[0].excerpts[0]), ["location: The Binder"]);
        let linked = with("the-binder|");
        assert!(scenes(&linked) > 0);
    }

    #[test]
    fn a_short_word_is_a_word_and_not_part_of_one() {
        let marks = |query: &str, line: &str| -> Vec<String> {
            let excerpt = in_line(line, 0, &terms(query));
            let excerpt = excerpt.map(|e| marked(&e).into_iter().map(String::from).collect());
            excerpt.unwrap_or_default()
        };
        let line = "Then the others, at a lighthouse, saw the house.";
        assert_eq!(marks("the house", line), ["the", "house", "the", "house"]);
        assert_eq!(marks("a house", line), ["a", "house", "house"]);
        assert_eq!(marks("oth", line), ["oth"], "still being typed");
        assert_eq!(marks("use", line), Vec::<String>::new());
        assert_eq!(marks("灯", "古い灯台"), ["灯"]);
    }

    #[test]
    fn shows_the_lines_with_most_of_the_words() {
        let (_dir, vault) = shelf();
        let project = vault.projects().unwrap().remove(0);
        let scenes = project.books().unwrap().remove(0).scenes_dir();
        let zebras = "A zebra.\n\nA zebra.\n\nA zebra.\n\n";
        fs::write(scenes.join("apart.md"), format!("{zebras}A quagga.\n")).unwrap();
        fs::write(
            scenes.join("zz-together.md"),
            "One zebra.\n\nQuagga, zebra.\n",
        )
        .unwrap();
        let found = search(&vault, "zebra quagga", None).unwrap();
        let names: Vec<&str> = found.iter().map(|hit| hit.note.name.as_str()).collect();
        assert_eq!(names, ["Zz together", "Apart"]);
        assert_eq!(found[0].excerpts[0].text, "Quagga, zebra.");
        assert_eq!(found[0].excerpts[1].text, "One zebra.");
    }

    #[test]
    fn a_note_with_the_whole_name_comes_first() {
        let (_dir, vault) = shelf();
        assert_eq!(
            search(&vault, "the binder", None).unwrap()[0].note.name,
            "The Binder"
        );
        assert_eq!(
            search(&vault, "the writer", None).unwrap()[0].note.name,
            "The Writer"
        );
    }

    #[test]
    fn shortens_long_lines_around_the_word() {
        let excerpt = |line: &str| in_line(line, 0, &terms("needle"));
        let line = format!("{} needle {}", "a".repeat(300), "b".repeat(300));
        let shown = excerpt(&line).unwrap();
        assert!(shown.text.starts_with('…') && shown.text.ends_with('…'));
        assert_eq!(marked(&shown), ["needle"]);
        assert!(shown.text.chars().count() <= EXCERPT_WIDTH + 2);
        let words = format!("{} a needle{}", "word ".repeat(60), " more".repeat(60));
        let shown = excerpt(&words).unwrap();
        assert!(shown.text.starts_with("…word "), "{}", shown.text);
        assert_eq!(marked(&shown), ["needle"]);
        let end = excerpt(&format!("{}needle ", "word ".repeat(60))).unwrap();
        assert!(end.text.ends_with("word needle"), "{}", end.text);
        assert_eq!(excerpt("  A needle. ").unwrap().text, "A needle.");
        assert_eq!(excerpt("Nothing here."), None);
    }

    #[test]
    fn finds_a_note_by_name_or_path_but_only_on_the_bookshelf() {
        let (dir, vault) = shelf();
        let by_name = find(&vault, dir.path(), "scenes and chapters").unwrap();
        assert!(by_name.ends_with("scenes-and-chapters.md"));
        let relative = vault.relative(&by_name).to_path_buf();
        assert_eq!(
            find(&vault, Path::new("/"), &relative.to_string_lossy()).unwrap(),
            by_name
        );
        assert_eq!(
            find(&vault, dir.path(), "scenes-and-chapters").unwrap(),
            by_name
        );
        assert!(find(&vault, dir.path(), "no such note").is_err());
        let outside = TempDir::new().unwrap();
        fs::write(outside.path().join("secret.md"), "# Secret\n").unwrap();
        let escape = format!(
            "../{}/secret.md",
            outside.path().file_name().unwrap().to_string_lossy()
        );
        let refused = find(&vault, dir.path(), &escape).unwrap_err().to_string();
        assert!(
            refused.starts_with("no note on this bookshelf is called"),
            "{refused}"
        );
        assert!(
            find(
                &vault,
                dir.path(),
                &outside.path().join("secret.md").to_string_lossy()
            )
            .is_err()
        );
        assert!(find(&vault, dir.path(), "templates/scene.md").is_err());
    }
}
