//! Reading a `when`: when something happens in story time, written however the writer likes.
//!
//! story-time reads numbered units, largest first ("Year 3, day 12"), whatever they're called, so
//! an invented calendar ("Cycle 7, shift 2") needs no setting up; "of" turns the order round ("day
//! 12 of Year 3"). It also reads real dates ("5 March 1888", "1888-03-05"), seasons, months and
//! times of day ("evening", "14:30"), and times counted from something else: "three days after
//! the landing", "a year later", "the morning after [[the-crash|The Crash]]". "about", "around",
//! "c." or "~" marks a time as approximate. Anything else is left as written, for the writer to
//! place: `read` gives `None`.
//!
//! A reading is only what the text says. `timeline.rs` fills in what it leaves out (a `when` of
//! "Day 4" takes its year from the scene before it) and works out relative times.

use crate::words::plain_text;

/// Times of day, in the order they come. Clock times are read as one of these too.
pub const TIME_OF_DAY: &str = "time of day";
pub const SEASON: &str = "season";
pub const MONTH: &str = "month";
pub const YEAR: &str = "year";
pub const WEEK: &str = "week";
pub const DAY: &str = "day";
pub const HOUR: &str = "hour";
pub const MINUTE: &str = "minute";

/// The units story-time knows the size of, largest first. Any other unit takes its place among
/// them from the order the writer puts it in.
pub const KNOWN_UNITS: &[&str] = &[
    "age",
    "era",
    "epoch",
    "century",
    "decade",
    YEAR,
    SEASON,
    MONTH,
    WEEK,
    DAY,
    TIME_OF_DAY,
    HOUR,
    MINUTE,
];

const TIMES_OF_DAY: &[(&str, i64)] = &[
    ("dawn", 1),
    ("daybreak", 1),
    ("sunrise", 1),
    ("morning", 2),
    ("midday", 3),
    ("noon", 3),
    ("afternoon", 4),
    ("dusk", 5),
    ("sunset", 5),
    ("evening", 5),
    ("nightfall", 6),
    ("night", 6),
    ("midnight", 7),
];

/// What each time of day is called when story-time names one. The first is the small hours,
/// which only a clock time gives.
const TIME_OF_DAY_NAMES: &[&str] = &[
    "night",
    "dawn",
    "morning",
    "noon",
    "afternoon",
    "evening",
    "night",
    "midnight",
];

const SEASONS: &[(&str, i64)] = &[
    ("spring", 1),
    ("summer", 2),
    ("autumn", 3),
    ("fall", 3),
    ("winter", 4),
];

const SEASON_NAMES: &[&str] = &["", "spring", "summer", "autumn", "winter"];

pub const MONTH_NAMES: &[&str] = &[
    "",
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const APPROXIMATE: &[&str] = &[
    "about",
    "around",
    "approximately",
    "approx",
    "roughly",
    "circa",
    "c",
    "ca",
    "sometime",
    "perhaps",
    "maybe",
    "probably",
];

/// Words that never name a unit, even before a number.
const NOT_UNITS: &[&str] = &[
    "the",
    "a",
    "an",
    "of",
    "in",
    "on",
    "at",
    "by",
    "and",
    "or",
    "to",
    "from",
    "until",
    "till",
    "that",
    "this",
    "these",
    "those",
    "same",
    "next",
    "following",
    "very",
    "just",
    "nearly",
    "almost",
    "exactly",
    "then",
    "it",
    "its",
    "is",
    "was",
    "when",
    "while",
    "during",
    "early",
    "late",
    "mid",
    "middle",
    "end",
    "start",
    "beginning",
    "some",
    "few",
    "several",
    "many",
    "couple",
    "after",
    "before",
    "later",
    "earlier",
    "since",
    "ad",
    "ce",
    "bc",
    "bce",
    "am",
    "pm",
    "number",
    "no",
];

const NUMBER_WORDS: &[(&str, i64)] = &[
    ("zero", 0),
    ("one", 1),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("eleven", 11),
    ("twelve", 12),
    ("thirteen", 13),
    ("fourteen", 14),
    ("fifteen", 15),
    ("sixteen", 16),
    ("seventeen", 17),
    ("eighteen", 18),
    ("nineteen", 19),
    ("twenty", 20),
    ("thirty", 30),
    ("forty", 40),
    ("fifty", 50),
    ("sixty", 60),
    ("seventy", 70),
    ("eighty", 80),
    ("ninety", 90),
    ("hundred", 100),
    ("thousand", 1000),
];

const ORDINAL_WORDS: &[(&str, i64)] = &[
    ("first", 1),
    ("second", 2),
    ("third", 3),
    ("fourth", 4),
    ("fifth", 5),
    ("sixth", 6),
    ("seventh", 7),
    ("eighth", 8),
    ("ninth", 9),
    ("tenth", 10),
    ("eleventh", 11),
    ("twelfth", 12),
    ("thirteenth", 13),
    ("fourteenth", 14),
    ("fifteenth", 15),
    ("sixteenth", 16),
    ("seventeenth", 17),
    ("eighteenth", 18),
    ("nineteenth", 19),
    ("twentieth", 20),
    ("thirtieth", 30),
    ("fortieth", 40),
    ("fiftieth", 50),
    ("hundredth", 100),
];

/// One part of a time: a unit and where in it, such as day 12.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The unit, lower case and singular: `year`, `day`, `ship-year`, or `time of day`.
    pub unit: String,
    pub value: i64,
    /// How the writer named the unit, singular ("Day", "Ship-year"), for showing it again.
    pub written: String,
}

impl Part {
    fn new(unit: &str, value: i64, written: &str) -> Part {
        Part {
            unit: unit.to_string(),
            value,
            written: written.to_string(),
        }
    }
}

/// What a `when` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The parts it gives, in the order written once "of" is undone: largest first, as a rule.
    /// For a relative time, the parts it sets after counting ("the morning after": morning).
    pub parts: Vec<Part>,
    pub approximate: bool,
    pub relative: Option<Relative>,
}

/// A time counted from something else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relative {
    /// How far, negative for before or earlier. Empty for just after or just before.
    pub by: Vec<Part>,
    pub after: bool,
    pub from: Anchor,
}

/// What a relative time counts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchor {
    /// "a year later": the scene told before it in its book, or the line above it in the timeline.
    Previous,
    /// Something named as written ("the landing"): an event in the timeline, or a scene.
    Named(String),
    /// A link ("[[the-crash|The Crash]]"): its target, and the anchor as plain text, in case the
    /// link leads to no scene.
    Linked { target: String, text: String },
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    /// A word, as written.
    Word(String),
    Number(i64),
    Ordinal(i64),
    Clock(i64, i64),
    Date(i64, i64, Option<i64>),
    Link(String),
    /// A comma or anything else that separates parts.
    Break,
}

impl Token {
    fn folded(&self) -> Option<String> {
        match self {
            Token::Word(word) => Some(fold(word)),
            _ => None,
        }
    }

    fn is(&self, words: &[&str]) -> bool {
        self.folded()
            .is_some_and(|word| words.contains(&word.as_str()))
    }
}

fn fold(word: &str) -> String {
    word.to_lowercase().replace('’', "'")
}

/// The unit a word names, singular: "Days" gives `day`.
fn singular(word: &str) -> String {
    let word = fold(word);
    if let Some(stem) = word.strip_suffix("ies")
        && stem.len() > 1
    {
        return format!("{stem}y");
    }
    for ending in ["ches", "shes", "xes", "sses"] {
        if word.ends_with(ending) {
            return word[..word.len() - 2].to_string();
        }
    }
    match word.strip_suffix('s') {
        Some(stem) if stem.len() > 2 && !stem.ends_with('s') => stem.to_string(),
        _ => word,
    }
}

fn written_singular(word: &str) -> String {
    let unit = singular(word);
    if !word.chars().next().is_some_and(char::is_uppercase) {
        return unit;
    }
    let mut chars = unit.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn lookup(table: &[(&str, i64)], word: &str) -> Option<i64> {
    table
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, value)| *value)
}

fn month(word: &str) -> Option<i64> {
    let word = fold(word);
    MONTH_NAMES.iter().zip(0..).skip(1).find_map(|(name, n)| {
        let name = name.to_lowercase();
        let short = (3..=4).contains(&word.len()) && name.len() > 4 && name.starts_with(&word);
        (word == name || short).then_some(n)
    })
}

fn time_of_day(word: &str) -> Option<i64> {
    lookup(TIMES_OF_DAY, &fold(word))
}

fn season(word: &str) -> Option<i64> {
    lookup(SEASONS, &fold(word))
}

/// The time of day an hour on the clock falls in.
pub fn time_of_day_at(hour: i64) -> i64 {
    match hour {
        5..=6 => 1,
        7..=11 => 2,
        12 => 3,
        13..=16 => 4,
        17..=20 => 5,
        21..=23 => 6,
        _ => 0,
    }
}

pub fn time_of_day_name(value: i64) -> &'static str {
    TIME_OF_DAY_NAMES
        .get(value as usize)
        .copied()
        .unwrap_or("night")
}

pub fn season_name(value: i64) -> &'static str {
    SEASON_NAMES
        .get(value as usize)
        .copied()
        .unwrap_or("winter")
}

pub fn month_name(value: i64) -> &'static str {
    MONTH_NAMES.get(value as usize).copied().unwrap_or("")
}

/// Whether a word can name a unit: letters, with hyphens or apostrophes inside.
fn is_unit_word(word: &str) -> bool {
    let folded = fold(word);
    folded.chars().next().is_some_and(char::is_alphabetic)
        && folded
            .chars()
            .all(|c| c.is_alphabetic() || c == '-' || c == '\'')
        && !NOT_UNITS.contains(&folded.as_str())
        && !APPROXIMATE.contains(&folded.as_str())
        && month(word).is_none()
        && time_of_day(word).is_none()
        && season(word).is_none()
}

fn tokenize(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    let digits = |from: usize| {
        let mut end = from;
        while end < chars.len() && chars[end].is_ascii_digit() {
            end += 1;
        }
        end
    };
    let number = |from: usize, to: usize| -> i64 {
        chars[from..to]
            .iter()
            .collect::<String>()
            .parse()
            .unwrap_or(i64::MAX)
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '[' && chars.get(i + 1) == Some(&'[') {
            let rest: String = chars[i..].iter().collect();
            if let Some(end) = rest.find("]]") {
                let link: String = rest[..end + 2].to_string();
                i += link.chars().count();
                tokens.push(Token::Link(link));
                continue;
            }
        }
        let starts_negative = c == '-'
            && chars.get(i + 1).is_some_and(char::is_ascii_digit)
            && (i == 0 || chars[i - 1].is_whitespace());
        if c.is_ascii_digit() || starts_negative {
            let start = if starts_negative { i + 1 } else { i };
            let end = digits(start);
            let mut value = number(start, end);
            if starts_negative {
                value = -value;
            }
            i = end;
            let at = |j: usize| chars.get(j).copied();
            // 1888-03-05 or 1888-03
            if !starts_negative
                && end - start >= 3
                && at(i) == Some('-')
                && at(i + 1).is_some_and(|c| c.is_ascii_digit())
            {
                let month_end = digits(i + 1);
                let month = number(i + 1, month_end);
                if at(month_end) == Some('-')
                    && at(month_end + 1).is_some_and(|c| c.is_ascii_digit())
                {
                    let day_end = digits(month_end + 1);
                    tokens.push(Token::Date(
                        value,
                        month,
                        Some(number(month_end + 1, day_end)),
                    ));
                    i = day_end;
                } else {
                    tokens.push(Token::Date(value, month, None));
                    i = month_end;
                }
                continue;
            }
            // 14:30, 2:15 pm
            if (at(i) == Some(':') || at(i) == Some('.'))
                && at(i + 1).is_some_and(|c| c.is_ascii_digit())
                && at(i + 2).is_some_and(|c| c.is_ascii_digit())
                && !at(i + 3).is_some_and(|c| c.is_ascii_digit())
            {
                let minute = number(i + 1, i + 3);
                i += 3;
                let hour = meridiem(&chars, &mut i, value);
                tokens.push(Token::Clock(hour, minute));
                continue;
            }
            // 12th, 3rd
            let suffix: String = chars[i..chars.len().min(i + 2)]
                .iter()
                .collect::<String>()
                .to_lowercase();
            if ["st", "nd", "rd", "th"].contains(&suffix.as_str())
                && !chars.get(i + 2).is_some_and(|c| c.is_alphabetic())
            {
                i += 2;
                tokens.push(Token::Ordinal(value));
                continue;
            }
            let before = i;
            let hour = meridiem(&chars, &mut i, value);
            if i != before {
                tokens.push(Token::Clock(hour, 0));
                continue;
            }
            tokens.push(Token::Number(value));
            continue;
        }
        if c.is_alphabetic() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphabetic()
                    || ((chars[i] == '-' || chars[i] == '\'' || chars[i] == '’')
                        && chars.get(i + 1).is_some_and(|c| c.is_alphabetic())))
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let folded = fold(&word);
            // "c." and "ca." for circa
            if chars.get(i) == Some(&'.') && ["c", "ca", "approx"].contains(&folded.as_str()) {
                i += 1;
            }
            tokens.push(number_word(&word).unwrap_or(Token::Word(word)));
            continue;
        }
        if c == '~' {
            tokens.push(Token::Word("about".to_string()));
        } else if matches!(c, ',' | ';' | '—' | '–' | '.' | '(' | ')' | '/')
            || (c == '-' && chars.get(i + 1).is_some_and(|c| c.is_whitespace()))
        {
            tokens.push(Token::Break);
        }
        i += 1;
    }
    tokens
}

/// Reads "am" or "pm" after a number on the clock, moving past it, and gives the hour of the day.
fn meridiem(chars: &[char], i: &mut usize, hour: i64) -> i64 {
    let mut j = *i;
    while chars.get(j).is_some_and(|c| *c == ' ') {
        j += 1;
    }
    let rest: String = chars[j..chars.len().min(j + 4)]
        .iter()
        .collect::<String>()
        .to_lowercase();
    for (form, pm) in [("a.m.", false), ("p.m.", true), ("am", false), ("pm", true)] {
        if rest.starts_with(form)
            && !chars.get(j + form.len()).is_some_and(|c| c.is_alphabetic())
            && (1..=12).contains(&hour)
        {
            *i = j + form.len();
            return match (pm, hour) {
                (false, 12) => 0,
                (true, 12) => 12,
                (true, h) => h + 12,
                (false, h) => h,
            };
        }
    }
    let rest: String = chars[j..chars.len().min(j + 7)]
        .iter()
        .collect::<String>()
        .to_lowercase();
    if rest.starts_with("o'clock") || rest.starts_with("o’clock") {
        *i = j + 7;
    }
    hour
}

fn number_word(word: &str) -> Option<Token> {
    let folded = fold(word);
    if let Some(n) = lookup(ORDINAL_WORDS, &folded) {
        return Some(Token::Ordinal(n));
    }
    if let Some(n) = lookup(NUMBER_WORDS, &folded) {
        return Some(Token::Number(n));
    }
    // twenty-three, twenty-third
    let (tens, ones) = folded.split_once('-')?;
    let tens = lookup(NUMBER_WORDS, tens).filter(|n| (20..=90).contains(n))?;
    if let Some(n) = lookup(ORDINAL_WORDS, ones).filter(|n| *n < 10) {
        return Some(Token::Ordinal(tens + n));
    }
    lookup(NUMBER_WORDS, ones)
        .filter(|n| (1..10).contains(n))
        .map(|n| Token::Number(tens + n))
}

/// Reads a `when`, or gives `None` if story-time can't place it.
pub fn read(text: &str) -> Option<Reading> {
    let mut tokens = tokenize(text);
    let approximate = tokens.iter().any(|token| token.is(APPROXIMATE));
    tokens.retain(|token| !token.is(APPROXIMATE));

    let turn = tokens.iter().position(|token| {
        token.is(&[
            "after",
            "before",
            "later",
            "earlier",
            "afterwards",
            "afterward",
        ])
    });
    if let Some(turn) = turn {
        let word = tokens[turn].folded().unwrap_or_default();
        let after = word != "before" && word != "earlier";
        let (mut by, mut parts) = amount(&tokens[..turn]);
        // "Day 3, after dinner" is Day 3, whatever dinner is.
        let before = parts_of(&tokens[..turn]);
        if by.is_empty() && !before.is_empty() {
            return Some(Reading {
                parts: before,
                approximate,
                relative: None,
            });
        }
        let rest = &tokens[turn + 1..];
        let from = if word == "after" || word == "before" {
            let end = rest
                .iter()
                .position(|token| *token == Token::Break)
                .unwrap_or(rest.len());
            parts.extend(parts_of(&rest[(end + 1).min(rest.len())..]));
            anchor(text)
        } else {
            parts.extend(parts_of(rest));
            Anchor::Previous
        };
        if !after {
            for part in &mut by {
                part.value = -part.value;
            }
        }
        return Some(Reading {
            parts,
            approximate,
            relative: Some(Relative { by, after, from }),
        });
    }

    // "the next day", "the following morning"
    if let Some(next) = tokens
        .iter()
        .position(|token| token.is(&["next", "following"]))
        && let Some(Token::Word(word)) = tokens.get(next + 1)
    {
        let (by, mut parts) = amount(&[Token::Word("the".into()), Token::Word(word.clone())]);
        if !by.is_empty() {
            parts.extend(parts_of(&tokens[next + 2..]));
            return Some(Reading {
                parts,
                approximate,
                relative: Some(Relative {
                    by,
                    after: true,
                    from: Anchor::Previous,
                }),
            });
        }
    }

    let parts = parts_of(&tokens);
    if parts.is_empty() {
        // "the same day", "later that day"
        if tokens.iter().any(|token| token.is(&["same"])) {
            return Some(Reading {
                parts,
                approximate,
                relative: Some(Relative {
                    by: Vec::new(),
                    after: true,
                    from: Anchor::Previous,
                }),
            });
        }
        return None;
    }
    Some(Reading {
        parts,
        approximate,
        relative: None,
    })
}

/// How far a relative time counts ("three days", "a year and a day"), and any parts it sets
/// ("the morning after" counts a day and sets the morning).
fn amount(tokens: &[Token]) -> (Vec<Part>, Vec<Part>) {
    let mut by = Vec::new();
    let mut parts = Vec::new();
    let mut count: Option<i64> = None;
    let mut definite = false;
    for token in tokens {
        match token {
            Token::Number(n) => count = Some(*n),
            Token::Word(word) => {
                let folded = fold(word);
                match folded.as_str() {
                    "a" | "an" => count = Some(1),
                    "couple" => count = Some(2),
                    "few" | "several" => count = Some(3),
                    "the" => definite = true,
                    _ => {
                        if let Some(value) = time_of_day(word) {
                            if definite || count.is_some() {
                                by.push(Part::new(DAY, count.take().unwrap_or(1), "day"));
                            }
                            parts.push(Part::new(TIME_OF_DAY, value, &folded));
                        } else if is_unit_word(word) {
                            let unit = singular(word);
                            if let Some(n) = count.take().or(definite.then_some(1)) {
                                by.push(Part::new(&unit, n, &written_singular(word)));
                            }
                        }
                        definite = false;
                    }
                }
            }
            _ => {}
        }
    }
    (by, parts)
}

/// What a relative time counts from: the text after its first "after" or "before" outside a
/// link, up to a comma, as written.
fn anchor(text: &str) -> Anchor {
    let mut depth = 0;
    let mut start = None;
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let lower = text.to_lowercase();
    for (k, &(at, c)) in chars.iter().enumerate() {
        match c {
            '[' if text[at..].starts_with("[[") => depth += 1,
            ']' if text[at..].starts_with("]]") && depth > 0 => depth -= 1,
            _ => {}
        }
        let boundary = k == 0 || !chars[k - 1].1.is_alphanumeric();
        if depth == 0 && boundary && lower.is_char_boundary(at) {
            for word in ["after", "before"] {
                let end = at + word.len();
                if lower[at..].starts_with(word)
                    && !text[end..]
                        .chars()
                        .next()
                        .is_some_and(char::is_alphanumeric)
                {
                    start = Some(end);
                    break;
                }
            }
        }
        if start.is_some() {
            break;
        }
    }
    let rest = start.map_or("", |start| &text[start..]);
    let mut depth = 0;
    let mut end = rest.len();
    for (at, c) in rest.char_indices() {
        match c {
            '[' if rest[at..].starts_with("[[") => depth += 1,
            ']' if rest[at..].starts_with("]]") && depth > 0 => depth -= 1,
            ',' | ';' | '—' | '–' | '(' if depth == 0 => {
                end = at;
                break;
            }
            _ => {}
        }
    }
    let written = rest[..end].trim().trim_end_matches('.').trim();
    let plain = plain_text(written).trim().to_string();
    if plain.is_empty() {
        return Anchor::Previous;
    }
    match crate::links::links(written).into_iter().next() {
        Some(link) => Anchor::Linked {
            target: link.target,
            text: plain,
        },
        None => Anchor::Named(plain),
    }
}

/// The parts a run of tokens gives, in the order they're written once "of" is undone.
fn parts_of(tokens: &[Token]) -> Vec<Part> {
    let groups: Vec<&[Token]> = tokens.split(|token| token.is(&["of"])).collect();
    let mut parts = Vec::new();
    for group in groups.into_iter().rev() {
        let mut i = 0;
        let mut loose: Option<(usize, i64)> = None;
        while i < group.len() {
            match &group[i] {
                Token::Date(year, month, day) => {
                    parts.push(Part::new(YEAR, *year, "year"));
                    parts.push(Part::new(MONTH, *month, month_name(*month)));
                    if let Some(day) = day {
                        parts.push(Part::new(DAY, *day, "day"));
                    }
                }
                Token::Clock(hour, minute) => {
                    parts.push(Part::new(TIME_OF_DAY, time_of_day_at(*hour), "time of day"));
                    parts.push(Part::new(HOUR, *hour, "hour"));
                    parts.push(Part::new(MINUTE, *minute, "minute"));
                }
                Token::Word(word) if month(word).is_some() => {
                    let value = month(word).unwrap_or(1);
                    parts.push(Part::new(MONTH, value, month_name(value)));
                    if let Some((at, day)) = loose.take()
                        && at + 1 == i
                        && (1..=31).contains(&day)
                    {
                        parts.push(Part::new(DAY, day, "day"));
                    } else if let Some(Token::Number(day) | Token::Ordinal(day)) = group.get(i + 1)
                        && (1..=31).contains(day)
                        && !matches!(group.get(i + 2), Some(Token::Word(w)) if is_unit_word(w))
                    {
                        parts.push(Part::new(DAY, *day, "day"));
                        i += 1;
                    }
                    let mut j = i + 1;
                    if group.get(j) == Some(&Token::Break) {
                        j += 1;
                    }
                    if let Some(Token::Number(year)) = group.get(j)
                        && year.abs() >= 32
                    {
                        parts.push(Part::new(YEAR, *year, "year"));
                        i = j;
                    }
                }
                Token::Word(word) if season(word).is_some() => {
                    let value = season(word).unwrap_or(1);
                    parts.push(Part::new(SEASON, value, season_name(value)));
                }
                Token::Word(word) if time_of_day(word).is_some() => {
                    let value = time_of_day(word).unwrap_or(1);
                    parts.push(Part::new(TIME_OF_DAY, value, &fold(word)));
                }
                Token::Word(word)
                    if word.eq_ignore_ascii_case("ad") || word.eq_ignore_ascii_case("ce") =>
                {
                    if let Some(Token::Number(year)) = group.get(i + 1) {
                        parts.push(Part::new(YEAR, *year, "year"));
                        i += 1;
                    }
                }
                Token::Word(word) if is_unit_word(word) => {
                    if let Some(Token::Number(n) | Token::Ordinal(n)) = group.get(i + 1) {
                        parts.push(Part::new(&singular(word), *n, &written_singular(word)));
                        i += 1;
                    }
                }
                Token::Ordinal(n) => {
                    if let Some(Token::Word(word)) = group.get(i + 1)
                        && is_unit_word(word)
                    {
                        parts.push(Part::new(&singular(word), *n, &written_singular(word)));
                        i += 1;
                    }
                }
                Token::Number(n) => {
                    let era = group.get(i + 1).and_then(Token::folded);
                    match era.as_deref() {
                        Some("bc" | "bce") => {
                            parts.push(Part::new(YEAR, -n, "year"));
                            i += 1;
                        }
                        Some("ad" | "ce") => {
                            parts.push(Part::new(YEAR, *n, "year"));
                            i += 1;
                        }
                        _ if n.abs() >= 100 && n.abs() < 100_000 => {
                            parts.push(Part::new(YEAR, *n, "year"))
                        }
                        _ => loose = Some((i, *n)),
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(text: &str) -> Vec<(String, i64)> {
        read(text)
            .unwrap_or_else(|| panic!("{text} should be read"))
            .parts
            .into_iter()
            .map(|part| (part.unit, part.value))
            .collect()
    }

    fn p(pairs: &[(&str, i64)]) -> Vec<(String, i64)> {
        pairs.iter().map(|(u, v)| (u.to_string(), *v)).collect()
    }

    #[test]
    fn reads_numbered_units_of_any_name() {
        assert_eq!(parts("Year 3, day 12"), p(&[("year", 3), ("day", 12)]));
        assert_eq!(
            parts("Day 1, morning"),
            p(&[("day", 1), ("time of day", 2)])
        );
        assert_eq!(parts("Cycle 7, shift 2"), p(&[("cycle", 7), ("shift", 2)]));
        assert_eq!(parts("Ship-year 40"), p(&[("ship-year", 40)]));
        assert_eq!(parts("Year -20"), p(&[("year", -20)]));
        assert_eq!(parts("Day one"), p(&[("day", 1)]));
        assert_eq!(parts("the third day"), p(&[("day", 3)]));
        assert_eq!(parts("the 12th day"), p(&[("day", 12)]));
        let reading = read("Ship-year 40").unwrap();
        assert_eq!(reading.parts[0].written, "Ship-year");
    }

    #[test]
    fn of_turns_the_order_round() {
        assert_eq!(parts("day 12 of Year 3"), p(&[("year", 3), ("day", 12)]));
        assert_eq!(
            parts("the morning of the 4th day"),
            p(&[("day", 4), ("time of day", 2)])
        );
        assert_eq!(parts("Year 12 of the Exodus"), p(&[("year", 12)]));
    }

    #[test]
    fn reads_real_dates_and_clock_times() {
        let date = p(&[("year", 1888), ("month", 3), ("day", 5)]);
        assert_eq!(parts("1888-03-05"), date);
        let mut written = parts("5 March 1888");
        written.sort();
        let mut expected = date.clone();
        expected.sort();
        assert_eq!(written, expected);
        let mut american = parts("March 5, 1888");
        american.sort();
        assert_eq!(american, expected);
        assert_eq!(parts("March 1888"), p(&[("month", 3), ("year", 1888)]));
        assert_eq!(parts("1888"), p(&[("year", 1888)]));
        assert_eq!(parts("300 BC"), p(&[("year", -300)]));
        assert_eq!(
            parts("14:30"),
            p(&[("time of day", 4), ("hour", 14), ("minute", 30)])
        );
        assert_eq!(
            parts("Day 2, 9pm"),
            p(&[("day", 2), ("time of day", 6), ("hour", 21), ("minute", 0)])
        );
        assert_eq!(parts("winter"), p(&[("season", 4)]));
        assert_eq!(parts("Day 3, 02:00")[1], ("time of day".to_string(), 0));
        assert_eq!(parts("Day 3, after dinner"), p(&[("day", 3)]));
    }

    #[test]
    fn marks_approximate_times() {
        assert!(read("about Year 40").unwrap().approximate);
        assert!(read("c. 1888").unwrap().approximate);
        assert!(read("~Day 3").unwrap().approximate);
        assert!(read("sometime that spring").unwrap().approximate);
        assert!(!read("Day 3").unwrap().approximate);
        assert_eq!(parts("c. 1888"), p(&[("year", 1888)]));
    }

    #[test]
    fn reads_times_counted_from_something_else() {
        let reading = read("three days after the landing").unwrap();
        assert_eq!(
            reading.relative,
            Some(Relative {
                by: vec![Part::new("day", 3, "day")],
                after: true,
                from: Anchor::Named("the landing".into()),
            })
        );

        let reading = read("a year and a day before [[the-crash|The Crash]]").unwrap();
        let relative = reading.relative.unwrap();
        assert!(!relative.after);
        assert_eq!(
            relative
                .by
                .iter()
                .map(|p| (p.unit.as_str(), p.value))
                .collect::<Vec<_>>(),
            [("year", -1), ("day", -1)]
        );
        assert_eq!(
            relative.from,
            Anchor::Linked {
                target: "the-crash".into(),
                text: "The Crash".into()
            }
        );

        let reading = read("about 40 years earlier").unwrap();
        assert!(reading.approximate);
        let relative = reading.relative.unwrap();
        assert_eq!(relative.from, Anchor::Previous);
        assert_eq!(relative.by[0].value, -40);

        let reading = read("the morning after the landing").unwrap();
        assert_eq!(reading.parts, vec![Part::new("time of day", 2, "morning")]);
        assert_eq!(
            reading.relative.unwrap().by,
            vec![Part::new("day", 1, "day")]
        );

        let reading = read("The next day").unwrap();
        let relative = reading.relative.unwrap();
        assert_eq!(relative.from, Anchor::Previous);
        assert_eq!(relative.by, vec![Part::new("day", 1, "day")]);

        let reading = read("after the landing, at dusk").unwrap();
        assert_eq!(reading.parts, vec![Part::new("time of day", 5, "dusk")]);
        let relative = reading.relative.unwrap();
        assert!(relative.by.is_empty());
        assert_eq!(relative.from, Anchor::Named("the landing".into()));

        let reading = read("later that day").unwrap();
        assert_eq!(reading.relative.unwrap().from, Anchor::Previous);
        let reading = read("the same day").unwrap();
        assert!(reading.relative.unwrap().by.is_empty());
    }

    #[test]
    fn leaves_what_it_cannot_read() {
        assert_eq!(read(""), None);
        assert_eq!(read("long ago"), None);
        assert_eq!(read("once upon a time"), None);
        assert_eq!(read("12"), None);
    }
}
