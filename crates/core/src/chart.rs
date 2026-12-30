//! A world's whole timeline, ready to draw: columns of time to zoom through, each book's band, and
//! characters' ages.
//!
//! The timeline is in order, not to scale, since an invented calendar needn't say how long a year
//! is. So zooming chooses the unit the columns stand for: by year, everything in Year 3 shares a
//! column; by day, each of its days has its own. A character's age is counted from the line of the
//! timeline note that gives their birth, up to the one that gives their death.

use anyhow::Result;

use crate::note::Note;
use crate::project::{NoteKind, Project};
use crate::timeline::{Placed, Time, Timeline, Unit, What};
use crate::when::{self, DAY, HOUR, MINUTE, MONTH, YEAR};

#[derive(Debug, Clone)]
pub struct Chart {
    /// The zoom levels: the units something on the timeline is given in, largest first.
    pub levels: Vec<Level>,
    /// The books with scenes on the timeline, in the project's order.
    pub bands: Vec<Band>,
    /// The characters whose birth is on the timeline, in the order they're born.
    pub lives: Vec<Life>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Level {
    pub unit: Unit,
    pub columns: Vec<Column>,
    /// The column each entry of `Timeline::placed` falls in.
    pub at: Vec<usize>,
    /// For each of `Chart::lives`, their age in each column they're alive in.
    pub ages: Vec<Vec<Option<Age>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    /// The larger time it's part of, such as "Year 3" for one of its days.
    pub group: Option<String>,
    /// Its own part of the time, such as "Day 12"; `None` for what gives no time this small.
    pub label: Option<String>,
}

/// The stretch of time a book's telling covers, as indexes into `Timeline::placed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Band {
    pub book: String,
    pub title: String,
    pub first: usize,
    pub last: usize,
}

#[derive(Debug, Clone)]
pub struct Life {
    pub character: Note,
    /// The events of their birth and death, as indexes into `Timeline::placed`.
    pub born: usize,
    pub died: Option<usize>,
}

/// An age in whole years.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Age {
    pub years: i64,
    /// Whether they may be a year younger, as the times don't say if their birthday has come.
    pub or_less: bool,
    pub approximate: bool,
}

impl Age {
    /// The age in words: "23", "22 or 23", "about 23", "under 1".
    pub fn describe(self) -> String {
        match self {
            Age { years: 0, .. } => "under 1".to_string(),
            Age {
                years,
                approximate: true,
                ..
            } => format!("about {years}"),
            Age {
                years: 1,
                or_less: true,
                ..
            } => "1 or under".to_string(),
            Age {
                years,
                or_less: true,
                ..
            } => format!("{} or {years}", years - 1),
            Age { years, .. } => years.to_string(),
        }
    }
}

/// Lays out `timeline`, the whole timeline of `project`.
pub fn chart(project: &Project, timeline: &Timeline) -> Result<Chart> {
    let lives = lives(timeline, project.notes(NoteKind::Character)?);
    let levels = (0..timeline.units.len())
        .filter(|&rank| {
            timeline
                .placed
                .iter()
                .any(|p| p.time.values[rank].is_some())
        })
        .map(|rank| level(timeline, &lives, rank))
        .collect();
    Ok(Chart {
        levels,
        bands: bands(project, timeline)?,
        lives,
    })
}

fn level(timeline: &Timeline, lives: &[Life], rank: usize) -> Level {
    // The entries are in order of their values, so those sharing a column are together.
    let mut cuts: Vec<Time> = Vec::new();
    let mut at = Vec::new();
    for placed in &timeline.placed {
        let mut values = placed.time.values.clone();
        values[rank + 1..].fill(None);
        if cuts.last().is_none_or(|last| last.values != values) {
            cuts.push(Time {
                values,
                nudge: 0,
                approximate: false,
            });
        }
        at.push(cuts.len() - 1);
    }
    let ages = lives
        .iter()
        .map(|life| {
            let birth = &timeline.placed[life.born].time;
            let last = life.died.map_or(cuts.len(), |died| at[died] + 1);
            (0..cuts.len())
                .map(|column| {
                    (at[life.born]..last)
                        .contains(&column)
                        .then(|| age(&timeline.units, birth, &cuts[column]))
                        .flatten()
                })
                .collect()
        })
        .collect();
    Level {
        unit: timeline.units[rank].clone(),
        columns: cuts.iter().map(|cut| column(timeline, cut, rank)).collect(),
        at,
        ages,
    }
}

/// The headings of the column for the time `cut`, which stops at the unit ranked `rank`.
fn column(timeline: &Timeline, cut: &Time, rank: usize) -> Column {
    let only = |keep: std::ops::Range<usize>| {
        let mut values = vec![None; cut.values.len()];
        values[keep.clone()].copy_from_slice(&cut.values[keep]);
        let text = timeline.describe(&Time {
            values,
            nudge: 0,
            approximate: false,
        });
        (!text.is_empty()).then_some(text)
    };
    let ranked = |key: &str| timeline.units.iter().position(|unit| unit.key == key);
    let value = |key: &str| cut.values[ranked(key)?];
    // Minutes read as a clock time, so they take the hour with them.
    let start = match timeline.units[rank].key.as_str() {
        MINUTE if value(HOUR).is_some() => ranked(HOUR).unwrap_or(rank).min(rank),
        _ => rank,
    };
    let label = cut.values[rank].and_then(|v| {
        match (timeline.units[rank].key.as_str(), value(YEAR), value(MONTH)) {
            // A day of a real date.
            (DAY, Some(year), Some(month)) if year.abs() >= 100 && (1..=12).contains(&month) => {
                Some(format!("{v} {}", when::month_name(month)))
            }
            _ => only(start..rank + 1),
        }
    });
    Column {
        group: only(0..start),
        label,
    }
}

fn bands(project: &Project, timeline: &Timeline) -> Result<Vec<Band>> {
    let mut bands = Vec::new();
    for book in project.books()? {
        let told = |placed: &Placed| match &placed.entry.what {
            What::Scene(scene) => scene.book == book.slug && scene.told.is_some(),
            What::Event { .. } => false,
        };
        let first = timeline.placed.iter().position(told);
        let last = timeline.placed.iter().rposition(told);
        if let (Some(first), Some(last)) = (first, last) {
            bands.push(Band {
                title: book.title(),
                book: book.slug,
                first,
                last,
            });
        }
    }
    Ok(bands)
}

/// How old someone born at `birth` is at `at`, or `None` before their birth, or when the times
/// don't share a year to count in.
fn age(units: &[Unit], birth: &Time, at: &Time) -> Option<Age> {
    let year = (0..units.len()).find(|&r| {
        let key = units[r].key.as_str();
        // An invented year counts too: "ship-year".
        key.rsplit(['-', ' ']).next() == Some(YEAR)
            && birth.values[r].is_some()
            && at.values[r].is_some()
    })?;
    if birth.values[..year] != at.values[..year] {
        return None;
    }
    let years = at.values[year]? - birth.values[year]?;
    // Whether their birthday has come, or `None` if the times don't say.
    let mut birthday = None;
    for (r, unit) in units.iter().enumerate().skip(year + 1) {
        match (birth.values[r], at.values[r]) {
            (None, None) => {}
            (Some(born), Some(now)) => {
                birthday = Some(now >= born);
                if now != born || unit.key == DAY {
                    break;
                }
            }
            _ => {
                birthday = None;
                break;
            }
        }
    }
    let years = if birthday == Some(false) {
        years - 1
    } else {
        years
    };
    (years >= 0).then_some(Age {
        years,
        or_less: birthday.is_none() && years > 0,
        approximate: birth.approximate,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Turn {
    Birth,
    Death,
}

/// When a character's life starts and ends, as indexes into `Timeline::placed`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Turns {
    pub born: Option<usize>,
    pub died: Option<usize>,
}

/// Each character's birth and death, from the first of the timeline note's events to give them. A
/// death placed before the birth is left out.
pub(crate) fn turning_points(timeline: &Timeline, characters: &[Note]) -> Vec<Turns> {
    let mut turns = vec![Turns::default(); characters.len()];
    for (i, placed) in timeline.placed.iter().enumerate() {
        let What::Event { text } = &placed.entry.what else {
            continue;
        };
        if let Some((who, turn)) = turning_point(text, characters) {
            for character in who {
                match turn {
                    Turn::Birth => turns[character].born.get_or_insert(i),
                    Turn::Death => turns[character].died.get_or_insert(i),
                };
            }
        }
    }
    for turns in &mut turns {
        turns.died = turns
            .died
            .filter(|&died| turns.born.is_none_or(|born| died >= born));
    }
    turns
}

/// The characters born on the timeline.
fn lives(timeline: &Timeline, characters: Vec<Note>) -> Vec<Life> {
    let turns = turning_points(timeline, &characters);
    let mut lives: Vec<Life> = characters
        .into_iter()
        .zip(turns)
        .filter_map(|(character, turns)| {
            let born = turns.born?;
            Some(Life {
                character,
                born,
                died: turns.died,
            })
        })
        .collect();
    lives.sort_by_key(|life| life.born);
    lives
}

/// The characters whose point of view a scene's `pov` names, by a link or a name: "[[mara|Mara]]",
/// "Mara and Theo", "Mara, as a child". "Mara's sister" is someone else.
pub(crate) fn whose(pov: &str, characters: &[Note]) -> Vec<usize> {
    match people(pov.trim(), characters) {
        Some((who, rest)) if !rest.starts_with(['\'', '’', '-']) => who,
        _ => Vec::new(),
    }
}

/// Whose birth or death an event is, if it opens by saying so: "Mara is born", "Mara and Theo
/// die in the fire", "the birth of Mara", "Mara's death". Only the opening counts, so "Theo
/// learns where Mara was born" is neither.
fn turning_point(text: &str, characters: &[Note]) -> Option<(Vec<usize>, Turn)> {
    let text = text.trim();
    let opening = strip_word(text, "the").unwrap_or(text);
    for (word, turn) in [
        ("birth", Turn::Birth),
        ("death", Turn::Death),
        ("murder", Turn::Death),
        ("execution", Turn::Death),
    ] {
        if let Some(rest) = strip_word(opening, word).and_then(|rest| strip_word(rest, "of")) {
            let (who, _) = people(rest, characters)?;
            return Some((who, turn));
        }
    }
    let (who, rest) = people(text, characters)?;
    if let Some(rest) = rest
        .strip_prefix("'s ")
        .or_else(|| rest.strip_prefix("’s "))
    {
        return match first_word(rest).as_str() {
            "birth" => Some((who, Turn::Birth)),
            "death" | "murder" | "execution" => Some((who, Turn::Death)),
            _ => None,
        };
    }
    let rest = rest.trim_start();
    let passive = ["is", "are", "was", "were"]
        .iter()
        .find_map(|word| strip_word(rest, word));
    let turn = match first_word(passive.unwrap_or(rest)).as_str() {
        "born" => Turn::Birth,
        "dies" | "die" | "died" => Turn::Death,
        // "Mara killed the king" isn't Mara's death.
        "killed" | "murdered" | "executed" | "slain" if passive.is_some() => Turn::Death,
        _ => return None,
    };
    Some((who, turn))
}

/// The characters `text` opens with, joined by commas or "and", and the rest of it.
fn people<'a>(text: &'a str, characters: &[Note]) -> Option<(Vec<usize>, &'a str)> {
    let (first, mut rest) = person(text, characters)?;
    let mut who = vec![first];
    loop {
        let listed = rest.strip_prefix(',').map(str::trim_start);
        let next = listed.unwrap_or(rest.trim_start());
        let next = strip_word(next, "and")
            .or_else(|| strip_word(next, "&"))
            .or(listed);
        match next.and_then(|next| person(next, characters)) {
            Some((another, after)) => {
                who.push(another);
                rest = after;
            }
            None => return Some((who, rest)),
        }
    }
}

/// The character `text` opens with, by a link or any of their names, and the rest of it.
fn person<'a>(text: &'a str, characters: &[Note]) -> Option<(usize, &'a str)> {
    if let Some((link, rest)) = text.strip_prefix("[[").and_then(|t| t.split_once("]]")) {
        let target = link.split(['|', '#', '^']).next().unwrap_or_default();
        let target = target.rsplit('/').next().unwrap_or_default().trim();
        let target = target.strip_suffix(".md").unwrap_or(target);
        let named = |name: &str| strip_name(target, name) == Some("");
        let found = characters.iter().position(|c| named(&c.name)).or_else(|| {
            characters
                .iter()
                .position(|c| c.aliases().iter().any(|a| named(a)))
        })?;
        return Some((found, rest));
    }
    characters
        .iter()
        .enumerate()
        .flat_map(|(c, character)| {
            let mut names = character.aliases();
            names.push(character.title());
            names
                .into_iter()
                .filter_map(move |name| Some((c, strip_name(text, &name)?)))
        })
        // The longest name: "Mara Okafor", not the Mara of another note.
        .min_by_key(|(_, rest)| rest.len())
}

/// `text` without `name` at its start, whatever its capitals, if the name ends there.
fn strip_name<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let mut rest = text.chars();
    let name = name.trim();
    if name.is_empty() {
        return None;
    }
    for expected in name.chars() {
        let found = rest.next()?;
        if found != expected && !found.to_lowercase().eq(expected.to_lowercase()) {
            return None;
        }
    }
    let rest = rest.as_str();
    let ends = rest.chars().next().is_none_or(|c| !c.is_alphanumeric());
    ends.then_some(rest)
}

/// `text` without `word` and the space after it.
fn strip_word<'a>(text: &'a str, word: &str) -> Option<&'a str> {
    let rest = strip_name(text, word)?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim_start())
}

fn first_word(text: &str) -> String {
    text.chars()
        .take_while(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contents::Place;
    use crate::note::{PropertyValue, set_properties};
    use crate::project::{Book, Form};
    use crate::scaffold::{NewBook, NewProject, add_scene, create_project, init_vault};
    use crate::structures::FREEFORM;
    use crate::timeline;
    use crate::vault::Vault;
    use chrono::NaiveDate;
    use std::fs;
    use std::path::Path;
    use tempfile::TempDir;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 30).unwrap()
    }

    /// A world with one book, these timeline-note lines, characters and scenes (name, `when`).
    fn world(
        lines: &str,
        characters: &[(&str, &[&str])],
        scenes: &[(&str, &str, Place)],
    ) -> (TempDir, Project) {
        let dir = TempDir::new().unwrap();
        init_vault(dir.path(), false).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let spec = NewProject {
            world: None,
            book: NewBook {
                title: "The Long Voyage",
                form: Form::Novel,
                target: None,
                structure: &FREEFORM,
                premise: None,
            },
        };
        let (project, book) = create_project(&vault, &spec, today()).unwrap();
        for (name, when, place) in scenes {
            let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
            let path = add_scene(&vault, &project, &book, name, *place, today())
                .unwrap()
                .path;
            let text = fs::read_to_string(&path).unwrap();
            let when = PropertyValue::Text(when.to_string());
            fs::write(&path, set_properties(&text, &[("when", when)])).unwrap();
        }
        let folder = project.folder(NoteKind::Character);
        fs::create_dir_all(&folder).unwrap();
        for (file, aliases) in characters {
            let aliases = aliases.join("\", \"");
            let text = format!("---\ntype: character\naliases: [\"{aliases}\"]\n---\n");
            fs::write(folder.join(format!("{file}.md")), text).unwrap();
        }
        let path = project.timeline_path();
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, format!("{text}\n{lines}\n")).unwrap();
        (dir, project)
    }

    fn draw(project: &Project) -> (Timeline, Chart) {
        let timeline = timeline::timeline(project).unwrap();
        let chart = chart(project, &timeline).unwrap();
        (timeline, chart)
    }

    fn columns(level: &Level) -> Vec<(&str, &str)> {
        level
            .columns
            .iter()
            .map(|column| {
                (
                    column.group.as_deref().unwrap_or("-"),
                    column.label.as_deref().unwrap_or("-"),
                )
            })
            .collect()
    }

    fn ages(chart: &Chart, level: usize, life: usize) -> Vec<String> {
        chart.levels[level].ages[life]
            .iter()
            .map(|age| age.map(Age::describe).unwrap_or("-".to_string()))
            .collect()
    }

    #[test]
    fn zooms_from_years_to_times_of_day() {
        let (_dir, project) = world(
            "- Year 1: the launch\n- Year 3, day 12: the landing",
            &[],
            &[
                ("Arrival", "Year 3, day 12, evening", Place::End),
                ("Before", "Year 2, day 1", Place::End),
                ("Harvest", "Year 3, day 40", Place::End),
                ("Aside", "Year 9", Place::Unplaced),
            ],
        );
        let (_, chart) = draw(&project);
        let units: Vec<&str> = chart.levels.iter().map(|l| l.unit.key.as_str()).collect();
        assert_eq!(units, ["year", "day", "time of day"]);

        assert_eq!(
            columns(&chart.levels[0]),
            [
                ("-", "Year 1"),
                ("-", "Year 2"),
                ("-", "Year 3"),
                ("-", "Year 9")
            ]
        );
        assert_eq!(chart.levels[0].at, [0, 1, 2, 2, 2, 3]);
        assert_eq!(
            columns(&chart.levels[1]),
            [
                ("Year 1", "-"),
                ("Year 2", "Day 1"),
                ("Year 3", "Day 12"),
                ("Year 3", "Day 40"),
                ("Year 9", "-"),
            ]
        );
        assert_eq!(chart.levels[1].at, [0, 1, 2, 2, 3, 4]);
        assert_eq!(columns(&chart.levels[2])[3], ("Year 3, day 12", "Evening"));

        // The band runs from the earliest scene to the latest, leaving out the one set aside.
        assert_eq!(chart.bands.len(), 1);
        assert_eq!((chart.bands[0].first, chart.bands[0].last), (1, 4));
        assert_eq!(chart.bands[0].title, "The Long Voyage");
    }

    #[test]
    fn heads_columns_with_real_dates_and_clock_times() {
        let (_dir, project) = world(
            "- 5 March 1888, 14:30: the wedding\n- 1888-03-06: the storm",
            &[],
            &[],
        );
        let (_, chart) = draw(&project);
        let level = |key: &str| chart.levels.iter().find(|l| l.unit.key == key).unwrap();
        assert_eq!(columns(level("month")), [("Year 1888", "March")]);
        assert_eq!(
            columns(level("day")),
            [("March 1888", "5 March"), ("March 1888", "6 March")]
        );
        let minutes = columns(level("minute"));
        assert_eq!(minutes[0].1, "14:30");
        assert!(minutes[0].0.starts_with("5 March 1888"), "{minutes:?}");
    }

    #[test]
    fn counts_ages_from_birth_to_death() {
        let (_dir, project) = world(
            "- Year -20: [[mara-okafor|Mara Okafor]] is born\n\
             - Year 1, day 100: Theo and Ines are born\n\
             - Year 3, day 12: the landing\n\
             - Year 5, day 100: the crash\n\
             - Year 6, day 2: Theo dies in the fire\n\
             - Year 8: the end",
            &[
                ("mara-okafor", &["Mara Okafor", "Mara"]),
                ("theo", &["Theo"]),
                ("ines", &["Ines"]),
                ("nobody", &["Nobody"]),
            ],
            &[],
        );
        let (_, chart) = draw(&project);
        let names: Vec<String> = chart.lives.iter().map(|l| l.character.title()).collect();
        assert_eq!(names, ["Mara Okafor", "Ines", "Theo"]);
        assert_eq!(chart.lives[2].died, Some(4));

        // By day: Mara's birthday isn't given, so each age may be a year less.
        assert_eq!(
            ages(&chart, 1, 0),
            [
                "under 1", "20 or 21", "22 or 23", "24 or 25", "25 or 26", "27 or 28"
            ]
        );
        // Theo's is: 1 on day 12 of Year 3, before his birthday, and 4 on it in Year 5.
        assert_eq!(ages(&chart, 1, 2), ["-", "under 1", "1", "4", "4", "-"]);
        assert_eq!(ages(&chart, 1, 1)[5], "6 or 7");
    }

    #[test]
    fn counts_ages_only_in_a_shared_year() {
        let (_dir, project) = world(
            "- about Ship-year 10: Mara is born\n- Ship-year 40: the landing\n- Cycle 3: the war",
            &[("mara", &["Mara"])],
            &[],
        );
        let (timeline, chart) = draw(&project);
        let level = &chart.levels[0];
        assert_eq!(level.unit.key, "ship-year");
        let landing = timeline.placed.iter().position(|p| p.at == "Ship-year 40");
        assert_eq!(ages(&chart, 0, 0)[level.at[landing.unwrap()]], "about 30");
    }

    #[test]
    fn reads_births_and_deaths_only_from_an_opening_that_says_so() {
        let note = |file: &str, names: &str| {
            let text = format!("---\ntype: character\naliases: [{names}]\n---\n");
            Note::parse(Path::new(&format!("{file}.md")), &text)
        };
        let characters = [
            note("mara-okafor", "Mara Okafor, Mara"),
            note("theo", "Theo"),
            note("eloise", "Éloïse"),
        ];
        let read = |text: &str| turning_point(text, &characters);
        let born = |who: &[usize]| Some((who.to_vec(), Turn::Birth));
        let died = |who: &[usize]| Some((who.to_vec(), Turn::Death));

        assert_eq!(read("Mara is born"), born(&[0]));
        assert_eq!(read("MARA OKAFOR born at sea"), born(&[0]));
        assert_eq!(read("[[mara-okafor|the captain]] was born"), born(&[0]));
        assert_eq!(read("[[../characters/theo]]'s birth"), born(&[1]));
        assert_eq!(read("The birth of Mara, Theo and éloïse"), born(&[0, 1, 2]));
        assert_eq!(read("Mara & Theo die in the fire"), died(&[0, 1]));
        assert_eq!(read("Theo was killed by Mara"), died(&[1]));
        assert_eq!(read("the death of [[theo|Theo]]"), died(&[1]));
        assert_eq!(read("Mara’s death"), died(&[0]));

        for neither in [
            "Theo learns where Mara was born",
            "Mara killed the king",
            "Mara nearly dies",
            "Marathon runners die",
            "a stranger is born",
            "Mara's birthday",
            "Mara Theo dies",
            "the birth of a star",
            "Mara",
            "",
        ] {
            assert_eq!(read(neither), None, "{neither}");
        }
    }
}
