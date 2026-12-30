//! Checks from the timeline: a character in two places at once, and a scene told by a character
//! before their birth or after their death.
//!
//! A scene's point of view says for certain who is there; a name in its prose doesn't, since
//! people think and talk of those who are elsewhere, or dead. And only times that leave no doubt
//! count, as the writer gave them: nothing approximate, no season against another, and two places
//! at once only by the clock, since anyone can walk from one to another in an evening. Better to
//! miss a slip than to nag about a story that's right.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::chart::{turning_points, whose};
use crate::ignored::{Kind, Suggestion};
use crate::links::{LinkIndex, Resolution, links};
use crate::note::Note;
use crate::project::Scene;
use crate::timeline::{Time, Timeline, Unit, What};
use crate::vault::Vault;
use crate::when::{DAY, HOUR, KNOWN_UNITS, MINUTE, SEASON, TIME_OF_DAY};

/// Something about when scenes happen that looks like a slip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    /// [`Kind::TwoPlaces`], [`Kind::BeforeBirth`] or [`Kind::AfterDeath`].
    pub kind: Kind,
    pub character: Who,
    /// The two scenes, in the order they're told, or the one.
    pub scenes: Vec<Told>,
    /// When the character was born or died, as Story Time reads it.
    pub turn: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Who {
    pub path: PathBuf,
    /// The note's file name, and the character's name.
    pub name: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Told {
    pub path: PathBuf,
    pub name: String,
    pub title: String,
    /// When it happens, as Story Time reads it, and where, as written.
    pub at: String,
    pub location: Option<String>,
}

impl Conflict {
    pub fn suggestion(&self, vault: &Vault) -> Suggestion {
        let scenes = self.scenes.iter().map(|scene| scene.path.as_path());
        let notes = std::iter::once(self.character.path.as_path()).chain(scenes);
        Suggestion::notes(vault, self.kind, notes)
    }

    /// The conflict in a sentence.
    pub fn describe(&self) -> String {
        let who = &self.character.title;
        let place = |scene: &Told| match &scene.location {
            Some(location) => format!("{} ({location})", scene.title),
            None => scene.title.clone(),
        };
        let turn = self.turn.as_deref().unwrap_or_default();
        match (&self.scenes[..], self.kind) {
            ([one, two, ..], _) => format!(
                "{who} seems to be in two places at once: {} and {}, both at {}",
                place(one),
                place(two),
                one.at
            ),
            ([scene], Kind::BeforeBirth) => format!(
                "{} ({}) seems to be told by {who} before their birth ({turn})",
                scene.title, scene.at
            ),
            ([scene], _) => format!(
                "{} ({}) seems to be told by {who} after their death ({turn})",
                scene.title, scene.at
            ),
            ([], _) => String::new(),
        }
    }
}

/// The conflicts in a world's `timeline`, in the order the scenes happen. Only scenes in a book's
/// contents count: an unplaced one may be another version of a scene, or not in the story yet.
/// `scenes` are the world's scenes, `characters` and `locations` its notes.
pub fn conflicts(
    timeline: &Timeline,
    scenes: &[Scene],
    characters: &[Note],
    locations: &[Note],
    index: &LinkIndex,
) -> Vec<Conflict> {
    let by_path: HashMap<&Path, &Scene> = scenes
        .iter()
        .map(|scene| (scene.note.path.as_path(), scene))
        .collect();
    let turns = turning_points(timeline, characters);
    // Each character's scenes at a time on the clock, with the place each is in.
    let mut at_once: Vec<(usize, &Time, Place, Told, usize)> = Vec::new();
    let mut found = Vec::new();
    for placed in &timeline.placed {
        let What::Scene(entry) = &placed.entry.what else {
            continue;
        };
        let (Some(told), Some(scene)) = (&entry.told, by_path.get(entry.path.as_path())) else {
            continue;
        };
        let Some(pov) = scene.note.frontmatter.str("pov") else {
            continue;
        };
        let this = Told {
            path: entry.path.clone(),
            name: scene.note.name.clone(),
            title: entry.name.clone(),
            at: placed.at.clone(),
            location: entry.location.clone(),
        };
        let who = |c: usize| Who {
            path: characters[c].path.clone(),
            name: characters[c].name.clone(),
            title: characters[c].title(),
        };
        for c in whose(&pov, characters) {
            let time = &placed.time;
            for (turn, kind) in [
                (turns[c].born, Kind::BeforeBirth),
                (turns[c].died, Kind::AfterDeath),
            ] {
                let Some(turn) = turn.map(|i| &timeline.placed[i]) else {
                    continue;
                };
                let conflict = match kind {
                    Kind::BeforeBirth => clearly_before(&timeline.units, time, &turn.time),
                    _ => clearly_before(&timeline.units, &turn.time, time),
                };
                if conflict {
                    found.push(Conflict {
                        kind,
                        character: who(c),
                        scenes: vec![this.clone()],
                        turn: Some(turn.at.clone()),
                    });
                }
            }
            let Some(place) = place(scene, locations, index) else {
                continue;
            };
            if !by_the_clock(&timeline.units, time) {
                continue;
            }
            for (_, _, _, other, position) in at_once.iter().filter(|(other, at, elsewhere, ..)| {
                *other == c && at.values == time.values && *elsewhere != place
            }) {
                let mut both = vec![other.clone(), this.clone()];
                if *position > told.position {
                    both.reverse();
                }
                found.push(Conflict {
                    kind: Kind::TwoPlaces,
                    character: who(c),
                    scenes: both,
                    turn: None,
                });
            }
            at_once.push((c, time, place, this.clone(), told.position));
        }
    }
    found
}

/// Where a scene happens: a location note, or what's written when it's none of them.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Place {
    Note(PathBuf),
    Written(String),
}

fn place(scene: &Scene, locations: &[Note], index: &LinkIndex) -> Option<Place> {
    let written = scene.note.frontmatter.str("location")?;
    if let Some(link) = links(&written).first()
        && let Resolution::Found(path) = index.resolve(&scene.note.path, &link.target)
    {
        return Some(Place::Note(path));
    }
    let shown = scene.location()?.trim().to_lowercase();
    if shown.is_empty() {
        return None;
    }
    let named = |note: &&Note| {
        let mut names = note.aliases();
        names.push(note.title());
        names.iter().any(|name| name.trim().to_lowercase() == shown)
    };
    Some(match locations.iter().find(named) {
        Some(note) => Place::Note(note.path.clone()),
        None => Place::Written(shown),
    })
}

/// Whether a time is exact to the minute, on a day the writer gave. The world's smallest unit
/// longer than a time of day stands for its days, whatever they're called there: in a world that
/// counts nothing shorter than weeks, two scenes at 9pm in the same week settle nothing.
fn by_the_clock(units: &[Unit], time: &Time) -> bool {
    let given = |rank: usize| time.values[rank].is_some();
    let clock = [HOUR, MINUTE].iter().all(|key| {
        let rank = units.iter().position(|unit| unit.key == *key);
        rank.is_some_and(given)
    });
    let day = units
        .iter()
        .rposition(|unit| ![TIME_OF_DAY, HOUR, MINUTE].contains(&unit.key.as_str()));
    let dated = day.is_some_and(|rank| {
        let key = units[rank].key.as_str();
        given(rank) && (key == DAY || !KNOWN_UNITS.contains(&key))
    });
    !time.approximate && time.nudge == 0 && clock && dated
}

/// Whether `a` comes before `b`, whatever the writer left out: they agree on every larger unit,
/// then differ in one they both give. A season against another settles nothing, as a year can
/// open and close with winter.
fn clearly_before(units: &[Unit], a: &Time, b: &Time) -> bool {
    // "Before the landing" is earlier than the landing's time, and "after" it later.
    if a.approximate || b.approximate || a.nudge > 0 || b.nudge < 0 {
        return false;
    }
    for (rank, unit) in units.iter().enumerate() {
        match (a.values[rank], b.values[rank]) {
            (a, b) if a == b => {}
            (Some(a), Some(b)) => return a < b && unit.key != SEASON,
            _ => return false,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::{Report, check};
    use crate::contents::Place as Spot;
    use crate::ignored::ignore;
    use crate::note::{PropertyValue, set_properties};
    use crate::project::{Book, Form, NoteKind, Project};
    use crate::rename::rename;
    use crate::scaffold::{NewBook, NewProject, add_note, add_scene, create_project, init_vault};
    use crate::structures::FREEFORM;
    use chrono::NaiveDate;
    use std::fs;
    use tempfile::TempDir;

    struct World {
        _dir: TempDir,
        vault: Vault,
        project: Project,
        book: Book,
    }

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 30).unwrap()
    }

    /// A world with characters Mara and Theo, places The Dock and The Tower, these timeline-note
    /// lines, and scenes told in this order: name, `when`, `pov`, `location`.
    fn world(lines: &str, scenes: &[(&str, &str, &str, &str)]) -> World {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let book = NewBook {
            title: "The Long Voyage",
            form: Form::Novel,
            target: None,
            structure: &FREEFORM,
            premise: None,
        };
        let spec = NewProject { world: None, book };
        let (project, book) = create_project(&vault, &spec, today()).unwrap();
        for (kind, name) in [
            (NoteKind::Character, "Mara"),
            (NoteKind::Character, "Theo"),
            (NoteKind::Location, "The Dock"),
            (NoteKind::Location, "The Tower"),
        ] {
            add_note(&vault, &project, kind, name, today()).unwrap();
        }
        let path = project.timeline_path();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}\n{lines}\n")).unwrap();
        let world = World {
            _dir: dir,
            vault,
            project,
            book,
        };
        for scene in scenes {
            world.scene(scene, Spot::End);
        }
        world
    }

    impl World {
        fn scene(&self, scene: &(&str, &str, &str, &str), spot: Spot) -> PathBuf {
            let &(name, when, pov, location) = scene;
            let book = Book::load(&self.book.dir, &self.project.slug);
            let book = book.unwrap().unwrap();
            let added = add_scene(&self.vault, &self.project, &book, name, spot, today());
            let path = added.unwrap().path;
            let text = fs::read_to_string(&path).unwrap();
            let value = |text: &str| PropertyValue::Text(text.to_string());
            let text = set_properties(
                &text,
                &[
                    ("when", value(when)),
                    ("pov", value(pov)),
                    ("location", value(location)),
                ],
            );
            fs::write(&path, text).unwrap();
            path
        }

        fn check(&self) -> Report {
            check(&self.vault, &self.project).unwrap()
        }

        fn said(&self) -> Vec<String> {
            let conflicts = self.check().conflicts;
            conflicts.iter().map(Conflict::describe).collect()
        }
    }

    const MARA: &str = "[[mara|Mara]]";
    const DOCK: &str = "[[the-dock|The Dock]]";
    const TOWER: &str = "[[the-tower|The Tower]]";

    #[test]
    fn finds_someone_in_two_places_at_once() {
        let world = world(
            "",
            &[
                ("Arrival", "Year 3, day 12, 21:00", MARA, DOCK),
                ("The Signal", "Year 3, day 12, 9pm", "Mara", "The Tower"),
                // Someone else, the same place by its name, and a minute's difference.
                ("Theo Waits", "Year 3, day 12, 21:00", "Theo", TOWER),
                ("Still There", "Year 3, day 12, 21:00", MARA, "the dock"),
                ("Later", "Year 3, day 12, 21:01", MARA, TOWER),
            ],
        );
        assert_eq!(
            world.said(),
            [
                "Mara seems to be in two places at once: Arrival (The Dock) and The Signal (The Tower), \
                 both at Year 3, day 12, 21:00",
                "Mara seems to be in two places at once: The Signal (The Tower) and Still There (the dock), \
                 both at Year 3, day 12, 21:00",
            ]
        );
    }

    #[test]
    fn finds_scenes_outside_a_life() {
        let world = world(
            "- Year 1, day 4: Mara is born\n- Year 30, day 2: Mara's death",
            &[
                ("Too Soon", "Year 1, day 3", MARA, DOCK),
                ("Childhood", "Year 8", MARA, DOCK),
                ("Too Late", "Year 31", "Mara and Theo", DOCK),
            ],
        );
        assert_eq!(
            world.said(),
            [
                "Too Soon (Year 1, day 3) seems to be told by Mara before their birth \
                 (Year 1, day 4)",
                "Too Late (Year 31) seems to be told by Mara after their death (Year 30, day 2)",
            ]
        );
    }

    #[test]
    fn says_nothing_unless_the_times_leave_no_doubt() {
        let world = world(
            "- Year 1, day 4: Mara is born\n- About year 40: Theo dies\n\
             - Year 50, winter: Mara dies",
            &[
                // The same evening, and the same year by the clock, but not the same minute.
                ("Supper", "Year 3, day 12, evening", MARA, DOCK),
                ("Stars", "Year 3, day 12, evening", MARA, TOWER),
                ("Some Night", "Year 5, 21:00", MARA, DOCK),
                ("Another Night", "Year 5, 21:00", MARA, TOWER),
                ("Roughly", "About year 6, day 1, 21:00", MARA, DOCK),
                ("Nearly", "Year 6, day 1, 21:00", MARA, TOWER),
                // The year of the birth, a year after an uncertain death, and a year's seasons.
                ("Birth Year", "Year 1", MARA, DOCK),
                ("After Theo", "Year 41", "[[theo|Theo]]", DOCK),
                ("Last Spring", "Year 50, spring", MARA, DOCK),
                // Someone else, and nobody.
                ("Her Sister", "Year 60", "Mara's sister", DOCK),
                ("Nobody", "Year 60", "", DOCK),
                ("Undated", "", MARA, TOWER),
            ],
        );
        world.scene(&("Aside", "Year 90", MARA, DOCK), Spot::Unplaced);
        assert_eq!(world.said(), Vec::<String>::new());
    }

    #[test]
    fn an_ignored_conflict_stays_ignored() {
        let world = world(
            "- Year 30: [[mara|Mara]] dies",
            &[
                ("Arrival", "Year 3, day 12, 21:00", MARA, DOCK),
                ("The Signal", "Year 3, day 12, 21:00", MARA, TOWER),
                ("Her Ghost", "Year 31", MARA, DOCK),
            ],
        );
        let found = world.check().conflicts;
        assert_eq!(found.len(), 2);
        let both: Vec<_> = found.iter().map(|c| c.suggestion(&world.vault)).collect();
        ignore(&world.vault, &world.project.slug, &both, true).unwrap();
        let report = world.check();
        assert!(report.conflicts.is_empty());
        let ignored: Vec<_> = report
            .ignored
            .iter()
            .map(|i| i.suggestion.clone())
            .collect();
        assert_eq!(ignored, both);
        assert_eq!(report.ignored[0].what, found[0].describe());

        // Through a new time, and new names for the character, a scene and the book.
        let ghost = &found[1].scenes[0].path;
        let text = fs::read_to_string(ghost).unwrap();
        fs::write(ghost, text.replace("Year 31", "Year 35")).unwrap();
        rename(&world.vault, &found[0].character.path, Some("Maria")).unwrap();
        rename(&world.vault, &found[0].scenes[0].path, Some("Zero Hour")).unwrap();
        rename(
            &world.vault,
            &world.book.note.path,
            Some("The Short Voyage"),
        )
        .unwrap();
        let report = world.check();
        assert!(report.conflicts.is_empty(), "{:?}", report.conflicts);
        assert_eq!(report.ignored.len(), 2);

        // A different conflict is still worth a mention.
        let book = world.project.books().unwrap().remove(0);
        let path = book.scenes_dir().join("zero-hour.md");
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("Year 3,", "Year 33,")).unwrap();
        let report = world.check();
        assert_eq!(report.conflicts.len(), 1);
        assert_eq!(report.conflicts[0].kind, Kind::AfterDeath);

        let now: Vec<_> = report.ignored.into_iter().map(|i| i.suggestion).collect();
        ignore(&world.vault, &world.project.slug, &now, false).unwrap();
        assert_eq!(world.check().conflicts.len(), 2);
    }
}
