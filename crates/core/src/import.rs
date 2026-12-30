//! Bringing in writing from a Word document: a book made from it, split into parts, chapters and
//! scenes where its headings, `***`s, blank lines or page breaks say.
//!
//! [`Plan::of`] works out the split without making anything, so the writer can see it and put it
//! right first. What divides a document is a [`Kind`] of line, such as its Heading 1s, and what a
//! kind does is its [`Role`]. The writer can change the role of a kind, or of one line. Every
//! paragraph ends up in one scene or another, or in a heading; the document is only ever read.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;

use crate::contents;
use crate::links::LinkIndex;
use crate::note::{
    self, PropertyValue, Saved, content_hash, save_section, section, split_frontmatter,
};
use crate::project::{Book, Form, Project};
use crate::scaffold::{self, NewBook, NewProject, WrittenScene};
use crate::structures::Structure;
use crate::text::name_from_file;
use crate::vault::Vault;
use crate::word::{self, Block, Document, Left, Paragraph, Style};
use crate::words::count_words;

/// The most words that can stand before the first chapter and still be a title page.
const TITLE_PAGE: usize = 150;
/// The longest a line can be and still be a chapter's heading, in characters.
const HEADING: usize = 80;
/// The longest name taken from a scene's opening words, in words and characters.
const NAME_WORDS: usize = 6;
const NAME_LENGTH: usize = 48;
/// The longest name a scene is given, since its file is named after it.
const LONGEST_NAME: usize = 100;
/// What the scene of whatever stands before the first chapter is called.
const TITLE_PAGE_NAME: &str = "Title page";
/// What text with no heading of its own before the first chapter is called.
const OPENING_NAME: &str = "Opening";

/// A kind of line that can divide a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A paragraph in Word's Title style.
    Title,
    /// A heading of this level.
    Heading(u8),
    /// A line that reads like a part's heading, such as "Part Two", but isn't in a heading style.
    PartLine,
    /// The same for a chapter's, such as "Chapter One" or "Prologue".
    ChapterLine,
    /// A line of nothing but `***`, `#` or the like.
    Mark,
    /// A gap left between paragraphs where there usually isn't one.
    Gap,
    PageBreak,
}

impl Kind {
    pub fn key(self) -> String {
        match self {
            Kind::Title => "title".to_string(),
            Kind::Heading(level) => format!("heading-{level}"),
            Kind::PartLine => "part-lines".to_string(),
            Kind::ChapterLine => "chapter-lines".to_string(),
            Kind::Mark => "marks".to_string(),
            Kind::Gap => "blank-lines".to_string(),
            Kind::PageBreak => "page-breaks".to_string(),
        }
    }

    pub fn from_key(key: &str) -> Option<Kind> {
        let others = [
            Kind::Title,
            Kind::PartLine,
            Kind::ChapterLine,
            Kind::Mark,
            Kind::Gap,
            Kind::PageBreak,
        ];
        let headings = (1..=9).map(Kind::Heading);
        headings.chain(others).find(|kind| kind.key() == key)
    }

    /// What the writer would call lines of this kind.
    pub fn label(self) -> String {
        match self {
            Kind::Title => "Title style".to_string(),
            Kind::Heading(level) => format!("Heading {level}"),
            Kind::PartLine => "Part lines".to_string(),
            Kind::ChapterLine => "Chapter lines".to_string(),
            Kind::Mark => "Scene breaks".to_string(),
            Kind::Gap => "Blank lines".to_string(),
            Kind::PageBreak => "Page breaks".to_string(),
        }
    }

    /// Whether the line has words, which name what it starts.
    fn has_words(self) -> bool {
        !matches!(self, Kind::Mark | Kind::Gap | Kind::PageBreak)
    }

    /// What a line of this kind can do.
    pub fn roles(self) -> &'static [Role] {
        if self.has_words() {
            &[Role::Part, Role::Chapter, Role::Scene, Role::Text]
        } else {
            &[Role::Chapter, Role::Scene, Role::Text]
        }
    }
}

/// What a dividing line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// Gives the book its title.
    Title,
    Part,
    Chapter,
    Scene,
    /// Nothing: it's part of the scene it's in.
    Text,
}

impl Role {
    const ALL: [Role; 5] = [
        Role::Title,
        Role::Part,
        Role::Chapter,
        Role::Scene,
        Role::Text,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Role::Title => "title",
            Role::Part => "part",
            Role::Chapter => "chapter",
            Role::Scene => "scene",
            Role::Text => "text",
        }
    }

    pub fn from_key(key: &str) -> Option<Role> {
        Role::ALL.into_iter().find(|role| role.key() == key)
    }
}

/// What the writer has changed about the split. Lines and scenes go by their place in the
/// document, so a change to one holds whatever happens to the rest.
#[derive(Debug, Clone, Default)]
pub struct Choices {
    pub kinds: HashMap<Kind, Role>,
    /// The role of the line at this place.
    pub lines: HashMap<usize, Role>,
    /// The title of the part or chapter that starts here. Empty for a chapter with none.
    pub titles: HashMap<usize, String>,
    /// The name of the scene that starts here.
    pub names: HashMap<usize, String>,
    /// Scenes to leave out.
    pub leave: HashSet<usize>,
    /// What stands before the first chapter is the book's, not a title page.
    pub no_title_page: bool,
}

/// How a document would be split.
#[derive(Debug, Clone)]
pub struct Plan {
    pub title: String,
    /// The kinds of line that divide the document, or could.
    pub kinds: Vec<Divider>,
    /// What stands before the first chapter, such as a title and an address. It becomes a scene
    /// outside the contents.
    pub title_page: Option<Scene>,
    pub parts: Vec<Part>,
    pub left: Left,
    /// Words in the scenes to bring in.
    pub words: usize,
    /// The document as it was when read, so the split that's made is the one that was shown.
    pub hash: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Divider {
    pub kind: Kind,
    pub role: Role,
    pub count: usize,
    /// The first few, as written. Empty for lines with no words.
    pub examples: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct Part {
    /// Its heading's line, and its kind. `None` for chapters before the first part.
    pub start: Option<(usize, Kind)>,
    pub title: Option<String>,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug, Clone, Default)]
pub struct Chapter {
    /// The line that starts it, and its kind. `None` for text with no chapter of its own.
    pub start: Option<(usize, Kind)>,
    /// `None` for one that goes by its number.
    pub title: Option<String>,
    /// For one without a title, its number among those, as Story Time will show it.
    pub number: Option<usize>,
    pub scenes: Vec<Scene>,
}

#[derive(Debug, Clone)]
pub struct Scene {
    /// Where its text starts, which is what it goes by.
    pub at: usize,
    /// The line that divides it from the scene before, and its kind.
    pub start: Option<(usize, Kind)>,
    pub name: String,
    /// How it opens.
    pub opening: String,
    /// Its text in Markdown.
    pub text: String,
    pub words: usize,
    /// Whether the writer wants it.
    pub wanted: bool,
}

impl Plan {
    /// Every scene, in order, the title page first.
    pub fn scenes(&self) -> impl Iterator<Item = &Scene> {
        let chapters = self.parts.iter().flat_map(|part| &part.chapters);
        let placed = chapters.flat_map(|chapter| &chapter.scenes);
        self.title_page.iter().chain(placed)
    }

    /// What doesn't come across as it was, a sentence for each.
    pub fn notes(&self) -> Vec<String> {
        let mut notes = self.left.notes();
        let mut chapters = self.parts.iter().flat_map(|part| &part.chapters);
        let is_numbered = |chapter: &Chapter| {
            chapter.number.is_some() && chapter.start.is_some_and(|(_, kind)| kind.has_words())
        };
        if chapters.any(is_numbered) {
            notes.push(
                "Chapters with a number and no title are numbered by Story Time, so the numbers \
                 stay right when you move them."
                    .to_string(),
            );
        }
        notes
    }

    /// What kind of book it's likely to be: one with chapters is a novel, however much of it is
    /// written so far, and otherwise its length says.
    pub fn form(&self) -> Form {
        let chapters = self.parts.iter().map(|part| part.chapters.len());
        match chapters.sum::<usize>() {
            0 | 1 => Form::for_length(self.words as u64),
            _ => Form::Novel,
        }
    }

    /// Reads the document at `path` and works out how it splits.
    pub fn of(path: &Path, choices: &Choices) -> Result<Plan> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let bytes = fs::read(path).with_context(|| {
            format!("{name} couldn't be read. If it's open in Word, close it and try again")
        })?;
        let document = word::parse(&bytes, &name)?;
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let mut plan = split(&document, &name_from_file(&stem), choices);
        plan.hash = fingerprint(&bytes);
        if plan.scenes().next().is_none() {
            bail!("{name} has no text in it");
        }
        Ok(plan)
    }
}

/// Tells one version of a document from another.
fn fingerprint(bytes: &[u8]) -> String {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Works out how `document` splits. Its title is its own, or else `file_name`.
fn split(document: &Document, file_name: &str, choices: &Choices) -> Plan {
    let mut lines = Lines::find(document, choices);
    let title_page = lines.title_page();
    lines.find_gaps(title_page);
    let mut splitter = Splitter {
        choices,
        lines: &lines,
        parts: vec![Part::default()],
        untitled: 0,
        text: Text::default(),
        start: None,
        heading: None,
        titles: Vec::new(),
    };
    let front = splitter.title_page(title_page);
    let mut at = title_page;
    while at < document.blocks.len() {
        at = splitter.read(at);
    }
    splitter.end_scene();
    let title = document_title(document, &splitter.titles, title_page, file_name);
    let mut parts = splitter.parts;
    parts.retain(|part| part.start.is_some() || !part.chapters.is_empty());
    let mut plan = Plan {
        title,
        kinds: lines.kinds(title_page),
        title_page: front,
        parts,
        left: document.left.clone(),
        words: 0,
        hash: String::new(),
    };
    name_scenes(&mut plan, choices);
    plan.words = plan
        .scenes()
        .filter(|scene| scene.wanted)
        .map(|scene| scene.words)
        .sum();
    plan
}

/// The document's own title: one it's given in the text, or in its properties if the text before
/// the story has it too, since properties are often left over from another document. Failing
/// those, it's likely to be the first line in the middle of the title page.
fn document_title(
    document: &Document,
    found: &[String],
    title_page: usize,
    file_name: &str,
) -> String {
    if let Some(title) = found.first() {
        return title.clone();
    }
    let page = &document.blocks[..title_page];
    let given = document.title.as_ref().filter(|title| {
        page.iter().any(|block| {
            paragraph(block).is_some_and(|p| p.text.to_lowercase() == title.to_lowercase())
        })
    });
    let centred = page.iter().filter_map(paragraph).find(|p| {
        let words = p.text.split_whitespace().count();
        p.centred && (1..=12).contains(&words) && !is_byline(&p.text) && !is_mark(&p.text)
    });
    let title = given.cloned().or(centred.map(|p| one_line(&p.text)));
    title.unwrap_or_else(|| file_name.to_string())
}

fn paragraph(block: &Block) -> Option<&Paragraph> {
    match block {
        Block::Paragraph(paragraph) => Some(paragraph),
        Block::PageBreak => None,
    }
}

/// A document's dividing lines, by their place in it.
struct Lines<'a> {
    blocks: &'a [Block],
    choices: &'a Choices,
    found: BTreeMap<usize, Kind>,
    usual: HashMap<Kind, Role>,
}

impl<'a> Lines<'a> {
    /// The lines that divide `document`, apart from the gaps.
    fn find(document: &'a Document, choices: &'a Choices) -> Lines<'a> {
        let blocks = &document.blocks;
        let numbers = lone_numbers(blocks);
        let mut found = BTreeMap::new();
        for (at, block) in blocks.iter().enumerate() {
            let kind = match block {
                Block::PageBreak => Some(Kind::PageBreak),
                Block::Paragraph(p) if p.is_blank() => None,
                Block::Paragraph(p) => match p.style {
                    _ if p.ruled || is_mark(&p.text) => Some(Kind::Mark),
                    Style::Title => Some(Kind::Title),
                    Style::Heading(level) => Some(Kind::Heading(level)),
                    Style::Plain if numbers.contains(&at) => Some(Kind::ChapterLine),
                    Style::Plain => match Heading::of(&p.text) {
                        Some(Heading { part: true, .. }) => Some(Kind::PartLine),
                        Some(_) => Some(Kind::ChapterLine),
                        None => None,
                    },
                    _ => None,
                },
            };
            if let Some(kind) = kind {
                found.insert(at, kind);
            }
        }
        // A page break before a heading is only how the heading looks.
        let breaks: Vec<usize> = found
            .iter()
            .filter(|&(&at, &kind)| {
                let next = (at + 1..blocks.len()).find(|&i| !is_blank(&blocks[i]));
                kind == Kind::PageBreak
                    && next.is_none_or(|next| found.get(&next).is_some_and(|kind| kind.has_words()))
            })
            .map(|(&at, _)| at)
            .collect();
        for at in breaks {
            found.remove(&at);
        }
        let mut lines = Lines {
            blocks,
            choices,
            found,
            usual: HashMap::new(),
        };
        lines.settle();
        lines
    }

    fn of_kind(&self, kind: Kind) -> impl Iterator<Item = usize> {
        let found = self.found.iter();
        found
            .filter(move |&(_, &other)| other == kind)
            .map(|(&at, _)| at)
    }

    fn text(&self, at: usize) -> &str {
        paragraph(&self.blocks[at]).map_or("", |p| p.text.as_str())
    }

    /// Decides what each kind of line does unless the writer says otherwise.
    fn settle(&mut self) {
        let mut levels: Vec<Kind> = self.found.values().copied().collect();
        levels.retain(|kind| matches!(kind, Kind::Title | Kind::Heading(_)));
        levels.sort();
        levels.dedup();
        // The one title, or the one heading above all the others, is the book's.
        if let Some(&top) = levels.first() {
            let ats: Vec<usize> = self.of_kind(top).collect();
            let first = self.blocks.iter().position(|block| {
                paragraph(block).is_some_and(|p| !p.is_blank() && p.text.split(' ').count() > 25)
            });
            let opens = first.is_none_or(|first| ats[0] < first);
            let is_title = ats.len() == 1
                && opens
                && (top == Kind::Title || levels.len() > 1)
                && Heading::of(self.text(ats[0])).is_none();
            if is_title {
                self.usual.insert(top, Role::Title);
                levels.remove(0);
            }
        }
        let mostly = |kind: Kind, part: bool| {
            let count = self.of_kind(kind).count();
            let like = self.of_kind(kind).filter(|&at| {
                let blank = self.text(at).is_empty();
                Heading::of(self.text(at)).map_or(blank && !part, |heading| heading.part == part)
            });
            like.count() * 2 >= count
        };
        let chapters = levels.iter().position(|&kind| mostly(kind, false));
        let parts = levels.iter().position(|&kind| mostly(kind, true));
        let chapters = match (chapters, parts) {
            (Some(at), _) => at,
            (None, Some(at)) => at + 1,
            // With three levels, the highest is more likely parts.
            (None, None) => usize::from(levels.len() > 2),
        };
        for (i, &kind) in levels.iter().enumerate() {
            let role = match i {
                _ if i + 1 == chapters => Role::Part,
                _ if i < chapters => Role::Text,
                _ if i == chapters => Role::Chapter,
                _ if i == chapters + 1 => Role::Scene,
                _ => Role::Text,
            };
            self.usual.insert(kind, role);
        }
        self.usual.insert(Kind::PartLine, Role::Part);
        self.usual.insert(Kind::ChapterLine, Role::Chapter);
        self.usual.insert(Kind::Mark, Role::Scene);
        let has_chapters = self.found.values().any(|&kind| {
            let role = self.choices.kinds.get(&kind).or(self.usual.get(&kind));
            kind != Kind::PageBreak && role == Some(&Role::Chapter)
        });
        // Without headings, new pages are the best sign of chapters there is.
        let pages = self.of_kind(Kind::PageBreak).count();
        let page = if !has_chapters && pages > 1 {
            Role::Chapter
        } else {
            Role::Text
        };
        self.usual.insert(Kind::PageBreak, page);
        let marks = self.found.values().any(|&kind| kind == Kind::Mark);
        let gap = if marks { Role::Text } else { Role::Scene };
        self.usual.insert(Kind::Gap, gap);
    }

    fn role(&self, at: usize) -> Option<(Kind, Role)> {
        let &kind = self.found.get(&at)?;
        let role = self.choices.lines.get(&at);
        let role = role.or_else(|| self.choices.kinds.get(&kind));
        let role = role.or_else(|| self.usual.get(&kind));
        Some((kind, role.copied().unwrap_or(Role::Text)))
    }

    /// Where the title page ends: what's before the first chapter, or on a page of its own, or up
    /// to the title and byline, as long as there's little of it.
    fn title_page(&self) -> usize {
        if self.choices.no_title_page {
            return 0;
        }
        let chapter = self.found.keys().copied().find(|&at| {
            self.role(at).is_some_and(|(kind, role)| {
                kind.has_words() && matches!(role, Role::Part | Role::Chapter)
            })
        });
        let end = chapter.unwrap_or(self.blocks.len());
        let few = |to: usize| self.count(0..to) <= TITLE_PAGE;
        if let Some(chapter) = chapter
            && few(chapter)
        {
            return chapter;
        }
        let mut ends = 0;
        for (at, block) in self.blocks[..end].iter().enumerate() {
            if !few(at + 1) {
                break;
            }
            let title = paragraph(block).is_some_and(|p| {
                let byline = ends > 0 && is_byline(&p.text);
                matches!(p.style, Style::Title | Style::Subtitle) || byline
            });
            let page =
                self.found.get(&at) == Some(&Kind::PageBreak) && self.count(at..end) > TITLE_PAGE;
            if title || page || (ends == at && is_blank(block)) {
                ends = at + 1;
            }
        }
        ends
    }

    fn count(&self, range: std::ops::Range<usize>) -> usize {
        let paragraphs = self.blocks[range].iter().filter_map(paragraph);
        paragraphs.map(|p| count_words(&p.markdown)).sum()
    }

    /// Finds the gaps after `start` that stand out: blank lines in a document that doesn't leave
    /// one after every paragraph, or wider gaps in one that does.
    fn find_gaps(&mut self, start: usize) {
        let mut gaps: Vec<(usize, usize)> = Vec::new();
        let mut paragraphs = 0;
        let mut at = start;
        while at < self.blocks.len() {
            if !is_blank(&self.blocks[at]) {
                paragraphs += 1;
                at += 1;
                continue;
            }
            let end = (at..self.blocks.len()).find(|&i| !is_blank(&self.blocks[i]));
            let end = end.unwrap_or(self.blocks.len());
            let divided = |at: usize| self.found.contains_key(&at);
            let inside = at > start && end < self.blocks.len();
            if inside && !divided(at - 1) && !divided(end) && self.is_text(at - 1, end) {
                gaps.push((at, end - at));
            }
            at = end;
        }
        for least in [1, 2] {
            let wide: Vec<usize> = gaps
                .iter()
                .filter(|(_, lines)| *lines >= least)
                .map(|&(at, _)| at)
                .collect();
            if wide.len() * 4 <= paragraphs {
                self.found
                    .extend(wide.into_iter().map(|at| (at, Kind::Gap)));
                return;
            }
        }
    }

    /// Whether both of these are paragraphs of text, and neither a page break.
    fn is_text(&self, before: usize, after: usize) -> bool {
        paragraph(&self.blocks[before]).is_some() && paragraph(&self.blocks[after]).is_some()
    }

    /// Each kind of line after the title page, in the order of what they usually divide.
    fn kinds(&self, title_page: usize) -> Vec<Divider> {
        let mut kinds: Vec<Kind> = self
            .found
            .range(title_page..)
            .map(|(_, &kind)| kind)
            .collect();
        kinds.sort();
        kinds.dedup();
        let divider = |kind: Kind| {
            let ats: Vec<usize> = self.of_kind(kind).filter(|&at| at >= title_page).collect();
            let role = self.choices.kinds.get(&kind).or(self.usual.get(&kind));
            let mut examples: Vec<String> = Vec::new();
            for text in ats.iter().map(|&at| one_line(self.text(at))) {
                if !text.is_empty() && !examples.contains(&text) && examples.len() < 3 {
                    examples.push(text);
                }
            }
            Divider {
                kind,
                role: role.copied().unwrap_or(Role::Text),
                count: ats.len(),
                examples,
            }
        };
        let kinds = kinds.into_iter().map(divider);
        kinds
            .filter(|divider| divider.role != Role::Title)
            .collect()
    }
}

fn is_blank(block: &Block) -> bool {
    paragraph(block).is_some_and(Paragraph::is_blank)
}

/// Whether a line is only there to mark a break, such as `***`, `* * *`, `#` or a row of dashes.
fn is_mark(text: &str) -> bool {
    const MARKS: &str = "*#~-–—_=+•·∙◊◆◇❖⁂§✦✧☆★※°.";
    let marks: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let all = !marks.is_empty() && marks.len() <= 40 && marks.iter().all(|&c| MARKS.contains(c));
    // A dash or a few dots can be all that someone says.
    let quiet = marks.iter().all(|c| "-–—.".contains(*c));
    all && (!quiet || (marks.len() > 2 && marks.iter().any(|&c| c != '.')))
}

fn is_byline(text: &str) -> bool {
    text.to_lowercase().starts_with("by ") && text.split(' ').count() < 8
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a line that reads like a heading says.
#[derive(Debug, PartialEq, Eq)]
struct Heading {
    part: bool,
    number: Option<usize>,
    /// Whether it says anything besides its number.
    titled: bool,
}

impl Heading {
    /// Reads a heading such as "Chapter One", "PART II: The Sea" or "Epilogue". A sentence that
    /// starts with such words isn't one.
    fn of(text: &str) -> Option<Heading> {
        let text = one_line(text);
        if text.chars().count() > HEADING {
            return None;
        }
        let lower = text.to_lowercase();
        let named = lower.trim_end_matches(['.', ':']);
        if matches!(
            named,
            "prologue" | "epilogue" | "interlude" | "prelude" | "foreword" | "afterword" | "coda"
        ) {
            return Some(Heading {
                part: false,
                number: None,
                titled: true,
            });
        }
        let (word, rest) = lower.split_once(' ')?;
        let part = match word {
            "chapter" => false,
            "part" | "book" => true,
            _ => return None,
        };
        let end = rest.find([':', '.', '–', '—', '-', ' ']);
        // Twenty-one has a hyphen of its own.
        let (count, title) = [
            end.and_then(|end| Some(end + 1 + rest[end + 1..].find([':', '.', '–', '—', ' '])?)),
            Some(rest.len()),
            end,
        ]
        .into_iter()
        .flatten()
        .find_map(|end| Some((number(&rest[..end])?, &rest[end..])))?;
        let separated = title.trim_start().starts_with([':', '.', '–', '—', '-']);
        let title = title.trim_matches([':', '.', '–', '—', '-', ' ']);
        // "Part one of the plan was simple." has no mark between the number and the rest.
        if !title.is_empty() && !separated && text.ends_with(['.', '!', '?', ',', '”', '"']) {
            return None;
        }
        Some(Heading {
            part,
            number: Some(count),
            titled: !title.is_empty(),
        })
    }
}

/// A number up to ninety-nine in words, or any in figures or Roman numerals.
fn number(text: &str) -> Option<usize> {
    let text = text.trim().to_lowercase();
    if text.is_empty() || text.len() > 20 {
        return None;
    }
    if text.chars().all(|c| c.is_ascii_digit()) {
        return text.parse().ok().filter(|&n| n < 1000);
    }
    const UNITS: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 8] = [
        "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let unit = |word: &str| UNITS.iter().position(|unit| *unit == word);
    let ten = |word: &str| {
        TENS.iter()
            .position(|ten| *ten == word)
            .map(|i| (i + 2) * 10)
    };
    if let Some(n) = unit(&text).or_else(|| ten(&text)) {
        return Some(n);
    }
    if let Some((tens, units)) = text.split_once(['-', ' ']) {
        let units = unit(units).filter(|n| (1..10).contains(n));
        return Some(ten(tens)? + units?);
    }
    roman(&text)
}

/// A Roman numeral, only as it's properly written, so "mix" and "dill" aren't.
fn roman(text: &str) -> Option<usize> {
    const VALUES: [(usize, &str); 9] = [
        (100, "c"),
        (90, "xc"),
        (50, "l"),
        (40, "xl"),
        (10, "x"),
        (9, "ix"),
        (5, "v"),
        (4, "iv"),
        (1, "i"),
    ];
    let (mut total, mut rest) = (0, text);
    for (value, letters) in VALUES {
        while let Some(after) = rest.strip_prefix(letters) {
            total += value;
            rest = after;
        }
    }
    let written = VALUES.iter().fold(
        (total, String::new()),
        |(mut left, mut out), (value, letters)| {
            while left >= *value {
                left -= value;
                out.push_str(letters);
            }
            (left, out)
        },
    );
    (rest.is_empty() && total > 0 && written.1 == text).then_some(total)
}

/// Paragraphs that are only a number, where they count up from one: a book whose chapters have
/// numbers alone.
fn lone_numbers(blocks: &[Block]) -> HashSet<usize> {
    let mut found = Vec::new();
    for (at, block) in blocks.iter().enumerate() {
        let plain = paragraph(block).filter(|p| p.style == Style::Plain);
        // "One." is more likely something said.
        let number = plain.and_then(|p| match p.text.strip_suffix('.') {
            Some(figures) => figures.parse().ok(),
            None => number(&p.text),
        });
        if number == Some(found.len() + 1) {
            found.push(at);
        }
    }
    if found.len() < 2 {
        found.clear();
    }
    found.into_iter().collect()
}

/// The text of a scene as it's gathered.
#[derive(Default)]
struct Text {
    at: Option<usize>,
    blocks: Vec<(Style, String)>,
    notes: Vec<(String, String)>,
    /// Its first words, without any formatting.
    opening: String,
}

impl Text {
    fn add(&mut self, at: usize, paragraph: &Paragraph) {
        self.block(at, paragraph.style, paragraph.markdown.clone());
        self.notes.extend(paragraph.notes.iter().cloned());
        if self.opening.is_empty() && !matches!(paragraph.style, Style::Heading(_)) {
            self.opening = one_line(&paragraph.text);
        }
    }

    fn block(&mut self, at: usize, style: Style, markdown: String) {
        self.at.get_or_insert(at);
        self.blocks.push((style, markdown));
    }

    fn markdown(&self) -> String {
        let mut out = String::new();
        let mut last = None;
        for (style, text) in &self.blocks {
            let (first, others) = match style {
                Style::Heading(_) | Style::Title => ("## ".to_string(), " ".to_string()),
                Style::Quote => ("> ".to_string(), "\n> ".to_string()),
                Style::Item { level, number } => {
                    let indent = "    ".repeat(*level);
                    let mark = number.map_or("- ".to_string(), |n| format!("{n}. "));
                    (format!("{indent}{mark}"), format!("\n{indent}    "))
                }
                Style::Plain | Style::Subtitle => (String::new(), "\n".to_string()),
            };
            out.push_str(match (last, style) {
                (None, _) => "",
                (Some(Style::Quote), Style::Quote) => "\n>\n",
                (Some(Style::Item { .. }), Style::Item { .. }) => "\n",
                _ => "\n\n",
            });
            out.push_str(&first);
            out.push_str(&text.replace('\n', &others));
            last = Some(*style);
        }
        for (label, note) in &self.notes {
            out.push_str(&format!("\n\n[^{label}]: {note}"));
        }
        out
    }
}

struct Splitter<'a> {
    choices: &'a Choices,
    lines: &'a Lines<'a>,
    parts: Vec<Part>,
    /// Chapters so far with no title of their own.
    untitled: usize,
    text: Text,
    /// The line that started the scene being read, and the name it gave it.
    start: Option<(usize, Kind)>,
    heading: Option<String>,
    /// The book's titles, as found.
    titles: Vec<String>,
}

impl Splitter<'_> {
    /// Everything before `end`, less the title itself, as a scene.
    fn title_page(&mut self, end: usize) -> Option<Scene> {
        for at in 0..end {
            let Some(paragraph) = paragraph(&self.lines.blocks[at]).filter(|p| !p.is_blank())
            else {
                continue;
            };
            if self.is_title(at) {
                self.titles.push(one_line(&paragraph.text));
                self.carry(at, paragraph);
            } else {
                self.text.add(at, paragraph);
            }
        }
        self.take_scene()
    }

    fn is_title(&self, at: usize) -> bool {
        self.lines
            .role(at)
            .is_some_and(|(_, role)| role == Role::Title)
    }

    /// Keeps the notes in a heading, which has no place for them, with the text after it.
    fn carry(&mut self, at: usize, heading: &Paragraph) {
        let marks = heading.markdown.split("%%").skip(1).step_by(2);
        let mut marks: Vec<String> = marks.map(|mark| format!("%%{mark}%%")).collect();
        marks.extend(heading.notes.iter().map(|(label, _)| format!("[^{label}]")));
        if !marks.is_empty() {
            self.text.block(at, Style::Plain, marks.join(" "));
            self.text.notes.extend(heading.notes.iter().cloned());
        }
    }

    /// Reads the block at `at`, and returns where to go on from.
    fn read(&mut self, at: usize) -> usize {
        let block = &self.lines.blocks[at];
        let Some((kind, role)) = self.lines.role(at) else {
            if let Some(paragraph) = paragraph(block).filter(|p| !p.is_blank()) {
                self.text.add(at, paragraph);
            }
            return at + 1;
        };
        let mut next = at + 1;
        match role {
            Role::Text => {
                match (kind, paragraph(block)) {
                    (Kind::Mark, _) => self.text.block(at, Style::Plain, "***".to_string()),
                    (Kind::Gap | Kind::PageBreak, _) | (_, None) => {}
                    (_, Some(paragraph)) => self.text.add(at, paragraph),
                }
                return next;
            }
            Role::Title => self.titles.push(one_line(self.lines.text(at))),
            Role::Part => {
                self.end_scene();
                let (title, end) = self.title_at(at, role);
                next = end;
                self.parts.push(Part {
                    start: Some((at, kind)),
                    title: self.chosen(at, title.or(Some("Part".to_string()))),
                    chapters: Vec::new(),
                });
            }
            Role::Chapter => {
                self.end_scene();
                let (title, end) = if kind.has_words() {
                    self.title_at(at, role)
                } else {
                    (None, next)
                };
                next = end;
                let title = self.chosen(at, title);
                self.untitled += usize::from(title.is_none());
                let number = title.is_none().then_some(self.untitled);
                self.chapters().push(Chapter {
                    start: Some((at, kind)),
                    title,
                    number,
                    scenes: Vec::new(),
                });
            }
            Role::Scene => {
                self.end_scene();
                self.start = Some((at, kind));
                let name = one_line(self.lines.text(at));
                self.heading = Some(name).filter(|name| kind.has_words() && !name.is_empty());
            }
        }
        if kind.has_words()
            && let Some(paragraph) = paragraph(block)
        {
            self.carry(at, paragraph);
        }
        next
    }

    fn chapters(&mut self) -> &mut Vec<Chapter> {
        &mut self
            .parts
            .last_mut()
            .expect("there's always a part")
            .chapters
    }

    fn chosen(&self, at: usize, title: Option<String>) -> Option<String> {
        match self.choices.titles.get(&at) {
            Some(title) => Some(one_line(title)).filter(|title| !title.is_empty()),
            None => title,
        }
    }

    /// The title of the part or chapter whose heading is at `at`, and where its text starts. A
    /// chapter that's only numbered has none, if Story Time will give it the same number. The
    /// title itself may be on the line after the number.
    fn title_at(&self, at: usize, role: Role) -> (Option<String>, usize) {
        let text = self.lines.text(at);
        let heading = Heading::of(text);
        let number = match &heading {
            Some(heading) if !heading.titled => heading.number,
            Some(_) => None,
            None => number(text.trim_end_matches('.')),
        };
        let title = one_line(text);
        if number.is_none() {
            return (Some(title).filter(|title| !title.is_empty()), at + 1);
        }
        if let Some((next, line)) = self.title_after(at) {
            return (Some(format!("{title}: {line}")), next + 1);
        }
        let shown = role == Role::Chapter && number == Some(self.untitled + 1);
        (Some(title).filter(|_| !shown), at + 1)
    }

    /// A line after a chapter's number that's its title: another heading of the same level, or a
    /// short line in the middle of the page.
    fn title_after(&self, at: usize) -> Option<(usize, String)> {
        let blocks = self.lines.blocks;
        let next = (at + 1..blocks.len()).find(|&i| !is_blank(&blocks[i]))?;
        let line = paragraph(&blocks[next])?;
        let text = one_line(&line.text);
        let short = text.chars().count() <= HEADING && Heading::of(&text).is_none();
        let kind = self.lines.found.get(&at)?;
        let centred = line.style == Style::Plain
            && line.centred
            && !self.lines.found.contains_key(&next)
            && !text.ends_with(['.', ',', '”', '"'])
            && blocks.get(next + 1).is_some();
        let same = *kind != Kind::ChapterLine
            && self.lines.found.get(&next) == Some(kind)
            && !self.choices.lines.contains_key(&next);
        (short && !text.is_empty() && (centred || same)).then_some((next, text))
    }

    fn take_scene(&mut self) -> Option<Scene> {
        let start = self.start.take();
        let heading = self.heading.take();
        let text = std::mem::take(&mut self.text);
        // A scene with a heading but nothing in it yet is still one the writer has in mind.
        let at = text
            .at
            .or(start.filter(|_| heading.is_some()).map(|(at, _)| at))?;
        let markdown = text.markdown();
        Some(Scene {
            at,
            start,
            name: heading.unwrap_or_default(),
            opening: shortened(&text.opening, 160),
            words: count_words(&markdown),
            text: markdown,
            wanted: !self.choices.leave.contains(&at),
        })
    }

    fn end_scene(&mut self) {
        let Some(scene) = self.take_scene() else {
            return;
        };
        if self.chapters().is_empty() {
            self.chapters().push(Chapter::default());
        }
        let chapters = self.chapters();
        let last = chapters.last_mut().expect("there's one now");
        last.scenes.push(scene);
    }
}

/// Gives every scene a name of its own: the writer's, its heading's, its chapter's if it's the
/// only one there, or else its opening words. Text that belongs to no chapter gets one.
fn name_scenes(plan: &mut Plan, choices: &Choices) {
    let mut taken: HashSet<String> = HashSet::new();
    let mut unique = |name: &str| -> String {
        let name = shortened(name, LONGEST_NAME);
        let names = (1..).map(|n| match n {
            1 => name.clone(),
            n => format!("{name} {n}"),
        });
        let mut free = names.filter(|name| taken.insert(name.to_lowercase()));
        free.next().expect("an unbounded range always has one free")
    };
    let chosen = |scene: &Scene| -> Option<String> {
        let name = plain_name(choices.names.get(&scene.at)?);
        Some(name).filter(|name| !name.is_empty())
    };
    if let Some(scene) = &mut plan.title_page {
        scene.name = unique(&chosen(scene).unwrap_or(TITLE_PAGE_NAME.to_string()));
    }
    let chapters = plan.parts.iter().flat_map(|part| &part.chapters);
    let has_chapters = chapters.filter(|chapter| chapter.start.is_some()).count() > 0;
    let mut first = true;
    let mut untitled = 0;
    for chapter in plan.parts.iter_mut().flat_map(|part| &mut part.chapters) {
        let alone = chapter.scenes.len() == 1;
        for scene in &mut chapter.scenes {
            let name = chosen(scene).unwrap_or_else(|| {
                let heading = plain_name(&scene.name);
                match &chapter.title {
                    _ if !heading.is_empty() => heading,
                    Some(title) if alone => plain_name(title),
                    None if alone && first && has_chapters && chapter.start.is_none() => {
                        OPENING_NAME.to_string()
                    }
                    _ => opening_name(&scene.opening),
                }
            });
            scene.name = unique(&name);
        }
        first = false;
        // Numbering it would put every chapter after it out by one.
        if chapter.start.is_none() && has_chapters {
            chapter.title = chapter.scenes.first().map(|scene| scene.name.clone());
        }
        if chapter.title.is_none() {
            untitled += 1;
            chapter.number = Some(untitled);
        }
    }
}

/// A name that can stand in a link, which brackets and the like would end.
fn plain_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| match c {
            '[' => '(',
            ']' => ')',
            '|' | '#' | '^' => ' ',
            c => c,
        })
        .collect();
    one_line(&name.replace("%%", " "))
}

/// A name from how a scene opens: its first few words, or its first sentence if that's shorter.
fn opening_name(opening: &str) -> String {
    let opening = plain_name(opening);
    let unquoted = opening.replace(['“', '”', '"', '„', '«', '»'], "");
    let mut name = String::new();
    for (i, word) in unquoted.split(' ').enumerate() {
        if i == NAME_WORDS || name.chars().count() + word.chars().count() > NAME_LENGTH {
            break;
        }
        if i > 0 {
            name.push(' ');
        }
        name.push_str(word);
        if i > 0 && word.ends_with(['.', '!', '?', '…']) {
            break;
        }
    }
    let name = name.trim_matches(|c: char| {
        !c.is_alphanumeric() && c != '’' && c != '\'' && c != ')' && c != '('
    });
    match name.chars().any(char::is_alphanumeric) {
        true => name.to_string(),
        false => "Scene".to_string(),
    }
}

/// Text cut at a word, with an ellipsis if there was more.
fn shortened(text: &str, longest: usize) -> String {
    if text.chars().count() <= longest {
        return text.to_string();
    }
    let cut: String = text.chars().take(longest).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(cut, _)| cut);
    format!("{}…", cut.trim_end())
}

/// The book to make from a document.
#[derive(Clone, Copy)]
pub struct NewImport<'a> {
    pub title: &'a str,
    /// The world the book is set in: an existing one, or `None` for a new one.
    pub project: Option<&'a Project>,
    /// A new world's name. Defaults to the book's title.
    pub world: Option<&'a str>,
    pub form: Form,
    /// Defaults to a typical length for the form, or for a longer book, the next ten thousand
    /// words.
    pub target: Option<u64>,
    pub structure: &'static Structure,
}

/// What an import made.
pub struct Imported {
    pub project: Project,
    pub book: Book,
    /// The first scene in the contents.
    pub scene: PathBuf,
    pub scenes: usize,
    pub words: usize,
}

/// Makes a book from the document at `path`, split as [`Plan::of`] says it would be. `hash` is the
/// plan's, so a document that has changed since isn't split some other way. The words are the
/// book's starting point: they don't count as written today.
pub fn import(
    vault: &Vault,
    path: &Path,
    hash: &str,
    choices: &Choices,
    new: &NewImport,
    now: NaiveDateTime,
) -> Result<Imported> {
    let plan = Plan::of(path, choices)?;
    if plan.hash != hash {
        bail!("the document has changed since it was read. Look at the split again first");
    }
    if !plan.scenes().any(|scene| scene.wanted) {
        bail!("there are no scenes to bring in");
    }
    let words = plan.words as u64;
    let usual = new.form.default_target();
    let target = new.target.unwrap_or(match words > usual {
        true => words.next_multiple_of(10_000),
        false => usual,
    });
    let book = NewBook {
        title: new.title,
        form: new.form,
        target: Some(target),
        structure: new.structure,
        premise: None,
    };
    let (project, book) = match new.project {
        Some(project) => {
            let book = scaffold::add_book(vault, project, &book, now.date())?;
            (
                Project::load(&project.dir)?.context("the project is gone")?,
                book,
            )
        }
        None => {
            let world = new.world;
            scaffold::create_project(vault, &NewProject { world, book }, now.date())?
        }
    };
    let made = fill(vault, &project, &book, &plan, now).with_context(|| {
        format!(
            "{} was only partly brought in. The document is unchanged, so delete the book and \
             try again",
            new.title
        )
    })?;
    vault.snapshot(now)?;
    Ok(Imported {
        scene: made.first().context("no scene was made")?.clone(),
        scenes: made.len(),
        words: plan.words,
        book: Book::load(&book.dir, &project.slug)?.context("the book is gone")?,
        project,
    })
}

/// Writes the plan's scenes into a new book, and lists them in its contents. Returns their paths,
/// those in the contents first.
fn fill(
    vault: &Vault,
    project: &Project,
    book: &Book,
    plan: &Plan,
    now: NaiveDateTime,
) -> Result<Vec<PathBuf>> {
    let chapters = plan.parts.iter().flat_map(|part| &part.chapters);
    let placed = chapters.flat_map(|chapter| &chapter.scenes);
    let wanted: Vec<&Scene> = placed
        .chain(&plan.title_page)
        .filter(|scene| scene.wanted)
        .collect();
    let scenes: Vec<WrittenScene> = wanted
        .iter()
        .map(|scene| WrittenScene {
            name: &scene.name,
            text: &scene.text,
        })
        .collect();
    let paths = scaffold::add_written_scenes(vault, project, book, &scenes, now.date())?;

    let index = LinkIndex::build(vault)?;
    let links: HashMap<usize, String> = wanted
        .iter()
        .zip(&paths)
        .map(|(scene, path)| (scene.at, index.link(&book.note.path, path, &scene.name)))
        .collect();
    let content = fs::read_to_string(&book.note.path)
        .with_context(|| format!("reading {}", book.note.path.display()))?;
    let lines = section(split_frontmatter(&content).1, contents::HEADING).unwrap_or_default();
    let mut listed: Vec<String> = lines.into_iter().map(String::from).collect();
    listed.push(String::new());
    listed.extend(contents_of(plan, &links));
    let saved = save_section(
        &book.note.path,
        contents::HEADING,
        &listed,
        &content_hash(&content),
    )?;
    if let Saved::Conflict { .. } = saved {
        bail!("the book note changed on disk before its contents could be listed");
    }
    let drafting = [("status", PropertyValue::Text("drafting".to_string()))];
    note::save(&book.note.path, None, &drafting, "", true)?;
    Ok(paths)
}

/// The lines of the contents, with each scene's link by where it starts.
fn contents_of(plan: &Plan, links: &HashMap<usize, String>) -> Vec<String> {
    let mut out = Vec::new();
    for part in &plan.parts {
        if let Some(title) = &part.title {
            if !out.is_empty() {
                out.push(String::new());
            }
            out.push(format!("### {}", plain_name(title)));
            out.push(String::new());
        }
        for chapter in &part.chapters {
            let all = chapter.scenes.iter();
            let scenes: Vec<(&Scene, &String)> = all
                .filter_map(|scene| Some((scene, links.get(&scene.at)?)))
                .collect();
            // Every scene in it was left out, so it was too.
            if scenes.is_empty() && !chapter.scenes.is_empty() {
                continue;
            }
            // One untitled chapter of one scene is that scene, listed by itself.
            if let ([(_, link)], None) = (scenes.as_slice(), &chapter.title) {
                out.push(format!("- {link}"));
                continue;
            }
            let title = chapter.title.as_deref().map(plain_name);
            out.push(format!(
                "- {}",
                title.as_deref().unwrap_or(contents::UNTITLED)
            ));
            out.extend(scenes.iter().map(|(_, link)| format!("  - {link}")));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::project::NoteKind;
    use crate::scaffold::create_bookshelf;
    use crate::structures::THREE_ACT;
    use crate::submission;
    use crate::word::tests::{centred, docx, heading, para};
    use chrono::NaiveDate;
    use tempfile::TempDir;

    fn now() -> NaiveDateTime {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        day.and_hms_opt(9, 0, 0).unwrap()
    }

    fn plan(body: &str) -> Plan {
        plan_with(body, &Choices::default())
    }

    fn plan_with(body: &str, choices: &Choices) -> Plan {
        let document = word::parse(&docx(body), "test.docx").unwrap();
        split(&document, "From the file", choices)
    }

    /// The plan as text: `=` a part, `-` a chapter, and its scenes beneath.
    fn outline(plan: &Plan) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        out.extend(
            plan.title_page
                .iter()
                .map(|scene| format!("({})", scene.name)),
        );
        for part in &plan.parts {
            out.extend(part.title.iter().map(|title| format!("= {title}")));
            for chapter in &part.chapters {
                let number = chapter.number.map(|n| format!("#{n}"));
                out.push(format!("- {}", chapter.title.clone().or(number).unwrap()));
                out.extend(chapter.scenes.iter().map(|scene| scene.name.clone()));
            }
        }
        out
    }

    fn role(plan: &Plan, kind: Kind) -> Option<Role> {
        let mut kinds = plan.kinds.iter();
        kinds
            .find(|divider| divider.kind == kind)
            .map(|divider| divider.role)
    }

    #[test]
    fn splits_by_headings_and_scene_breaks() {
        let plan = plan(
            &[
                heading("Title", "Sample Book"),
                heading("Heading1", "Chapter One"),
                para("Alpha words open it. More."),
                para("***"),
                para("Beta words follow on from there, at length."),
                heading("Heading1", "Chapter 2: The Middle"),
                para("Gamma."),
                heading("Heading1", "Chapter Three"),
                para("Delta."),
            ]
            .concat(),
        );
        assert_eq!(plan.title, "Sample Book");
        assert_eq!(
            outline(&plan),
            [
                "- #1",
                "Alpha words open it",
                "Beta words follow on from there",
                "- Chapter 2: The Middle",
                "Chapter 2 The Middle".replace("2 ", "2: ").as_str(),
                // Story Time would call it Chapter 2.
                "- Chapter Three",
                "Chapter Three",
            ]
        );
        assert_eq!(role(&plan, Kind::Heading(1)), Some(Role::Chapter));
        assert_eq!(role(&plan, Kind::Mark), Some(Role::Scene));
        assert_eq!(plan.form(), Form::Novel);
    }

    #[test]
    fn works_out_what_each_level_of_heading_is() {
        let levels = |levels: &[(&str, &str)]| {
            let lines = levels
                .iter()
                .map(|(style, text)| heading(style, text) + &para("Text."));
            let plan = plan(&lines.collect::<String>());
            let kinds = plan.kinds.iter();
            kinds.map(|divider| divider.role).collect::<Vec<_>>()
        };
        use Role::*;
        let (h1, h2, h3) = ("Heading1", "Heading2", "Heading3");
        assert_eq!(levels(&[(h1, "Alpha"), (h1, "Beta")]), [Chapter]);
        assert_eq!(
            levels(&[(h1, "Alpha"), (h2, "One a"), (h1, "Beta"), (h2, "Two b")]),
            [Chapter, Scene]
        );
        assert_eq!(
            levels(&[
                (h1, "Part One"),
                (h2, "Alpha"),
                (h1, "Part Two"),
                (h2, "Beta")
            ]),
            [Part, Chapter]
        );
        assert_eq!(
            levels(&[
                (h1, "Alpha"),
                (h2, "Chapter 1"),
                (h1, "Beta"),
                (h2, "Chapter 2")
            ]),
            [Part, Chapter]
        );
        assert_eq!(
            levels(&[
                (h1, "Alpha"),
                (h2, "Aa"),
                (h3, "Aaa"),
                (h1, "Beta"),
                (h2, "Bb")
            ]),
            [Part, Chapter, Scene]
        );
        // One heading above the rest is the book's title.
        assert_eq!(
            levels(&[(h1, "Sample"), (h2, "Alpha"), (h2, "Beta")]),
            [Chapter]
        );
    }

    #[test]
    fn finds_chapters_that_have_no_heading_style() {
        let typed = plan(
            &[
                centred("Sample Book"),
                para("by A. Writer"),
                para("PART ONE"),
                para("CHAPTER ONE"),
                para("Alpha text."),
                para("Part one of the job was simple."),
                para("Chapter Two"),
                centred("The Middle"),
                para("Beta text."),
                para("Epilogue"),
                para("Gamma text."),
            ]
            .concat(),
        );
        assert_eq!(
            outline(&typed),
            [
                "(Title page)",
                "= PART ONE",
                "- #1",
                "Alpha text",
                "- Chapter Two: The Middle",
                "Chapter Two: The Middle",
                "- Epilogue",
                "Epilogue",
            ]
        );
        assert_eq!(
            typed.title_page.as_ref().unwrap().text,
            "Sample Book\n\nby A. Writer"
        );
        assert_eq!(typed.title, "Sample Book");

        let numbers = plan(
            &["1", "Alpha text.", "2", "Beta text.", "7", "3.", "Gamma."]
                .map(para)
                .concat(),
        );
        assert_eq!(
            outline(&numbers),
            ["- #1", "Alpha text", "- #2", "Beta text", "- #3", "Gamma"]
        );
        // Half a book, from its fifth chapter.
        let half = plan(
            &["Chapter Five", "Alpha.", "Chapter Six", "Beta."]
                .map(para)
                .concat(),
        );
        assert_eq!(
            outline(&half),
            [
                "- Chapter Five",
                "Chapter Five",
                "- Chapter Six",
                "Chapter Six"
            ]
        );
    }

    #[test]
    fn reads_chapter_and_part_lines() {
        let of = |text| Heading::of(text).map(|h| (h.part, h.number, h.titled));
        assert_eq!(of("Chapter One"), Some((false, Some(1), false)));
        assert_eq!(of("CHAPTER XIV."), Some((false, Some(14), false)));
        assert_eq!(of("Chapter Twenty-One"), Some((false, Some(21), false)));
        assert_eq!(
            of("Chapter twenty two: Alpha"),
            Some((false, Some(22), true))
        );
        assert_eq!(of("Chapter 3 – Alpha Beta"), Some((false, Some(3), true)));
        assert_eq!(of("Chapter 4 Alpha"), Some((false, Some(4), true)));
        assert_eq!(of("Book Two"), Some((true, Some(2), false)));
        assert_eq!(of("Prologue"), Some((false, None, true)));
        for text in [
            "Chapter and verse",
            "Part of it",
            "Part one of the plan was simple.",
            "Book it",
            "Chapter",
        ] {
            assert_eq!(of(text), None, "{text}");
        }
        assert_eq!(
            ["iv", "xc", "iiii", "mix", "vx"].map(number),
            [Some(4), Some(90), None, None, None]
        );
    }

    #[test]
    fn a_gap_divides_scenes_where_gaps_are_rare() {
        let text = |n: usize| para(&format!("Alpha paragraph {n}."));
        let blank = || para("");
        let close: String = (1..=9)
            .map(|n| {
                if n % 3 == 1 && n > 1 {
                    blank() + &text(n)
                } else {
                    text(n)
                }
            })
            .collect();
        let close = plan(&close);
        assert_eq!(role(&close, Kind::Gap), Some(Role::Scene));
        assert_eq!(close.scenes().count(), 3);

        // A blank line after every paragraph, and more of them between scenes.
        let spaced: String = (1..=12)
            .map(|n| text(n) + &blank().repeat(if n % 4 == 0 { 3 } else { 1 }))
            .collect();
        assert_eq!(plan(&spaced).scenes().count(), 3);
        let even: String = (1..=9).map(|n| text(n) + &blank()).collect();
        let even = plan(&even);
        assert_eq!((even.scenes().count(), role(&even, Kind::Gap)), (1, None));

        // With marks to go by, a gap is more likely a letter or a pause.
        let both = (1..=9).map(text).collect::<String>()
            + &blank()
            + &text(10)
            + &para("* * *")
            + &text(11);
        let both = plan(&both);
        assert_eq!(role(&both, Kind::Gap), Some(Role::Text));
        assert_eq!(both.scenes().count(), 2);
    }

    #[test]
    fn page_breaks_divide_a_book_with_no_headings() {
        let page = r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#;
        let long = |word: &str| para(&format!("{word} ").repeat(200));
        let body = [long("Alpha"), long("Beta"), long("Gamma")].join(page);
        let pages = plan(&body);
        assert_eq!(role(&pages, Kind::PageBreak), Some(Role::Chapter));
        assert_eq!(outline(&pages).len(), 6);

        // Before a heading, one is only how the heading looks.
        let body = [
            heading("Heading1", "Alpha"),
            para("Text."),
            page.to_string(),
            heading("Heading1", "Beta"),
            para("Text."),
        ];
        assert_eq!(role(&plan(&body.concat()), Kind::PageBreak), None);
    }

    #[test]
    fn the_writer_can_change_the_split() {
        let body = [
            heading("Heading1", "Alpha"),
            para("Red."),
            para("***"),
            para("Green."),
            heading("Heading1", "Beta"),
            para("Blue."),
        ]
        .concat();
        let mut choices = Choices::default();
        assert_eq!(
            outline(&plan_with(&body, &choices)),
            ["- Alpha", "Red", "Green", "- Beta", "Beta"]
        );

        // Joined to the scene before, a break stays a break within it.
        choices.lines.insert(2, Role::Text);
        let joined = plan_with(&body, &choices);
        assert_eq!(outline(&joined), ["- Alpha", "Alpha", "- Beta", "Beta"]);
        assert_eq!(
            joined.scenes().next().unwrap().text,
            "Red.\n\n***\n\nGreen."
        );

        choices.lines.insert(4, Role::Text);
        let one = plan_with(&body, &choices);
        assert_eq!(
            one.scenes().next().unwrap().text,
            "Red.\n\n***\n\nGreen.\n\n## Beta\n\nBlue."
        );

        let mut choices = Choices::default();
        choices.kinds.insert(Kind::Heading(1), Role::Part);
        choices.kinds.insert(Kind::Mark, Role::Chapter);
        choices.titles.insert(0, "First Part".to_string());
        choices.titles.insert(2, "Middle".to_string());
        choices.names.insert(1, "A [new] name".to_string());
        choices.leave.insert(5);
        let changed = plan_with(&body, &choices);
        assert_eq!(
            outline(&changed),
            [
                "= First Part",
                "- A (new) name",
                "A (new) name",
                "- Middle",
                "Middle",
                "= Beta",
                "- Blue",
                "Blue"
            ]
        );
        assert_eq!(changed.words, 2);
    }

    #[test]
    fn every_word_lands_somewhere_once() {
        let body = [
            para("Aa address"),
            heading("Title", "Sample"),
            heading("Subtitle", "Bb subtitle"),
            heading("Heading1", "Cc"),
            para("Dd dd."),
            para("#"),
            heading("Heading2", "Ee"),
            heading("Heading2", "Ff"),
            para("Gg gg."),
            heading("Heading3", "Hh"),
            para("Ii ii."),
            heading("Heading1", "Jj"),
            heading("Heading1", "Kk"),
            para("Ll."),
        ]
        .concat();
        let plan = plan(&body);
        let mut all = outline(&plan).join(" ");
        for scene in plan.scenes() {
            all.push_str(&format!(" {}", scene.text));
        }
        for word in "Aa address Bb subtitle Cc Dd Ee Ff Gg Hh Ii Jj Kk Ll".split(' ') {
            assert!(all.contains(word), "{word} is missing from {all}");
        }
        assert_eq!(plan.title, "Sample");
        assert_eq!(
            plan.title_page.as_ref().unwrap().text,
            "Aa address\n\nBb subtitle"
        );
        // With three levels, the first is parts. Chapters with nothing in them yet are kept.
        assert_eq!(
            outline(&plan)[1..],
            [
                "= Cc",
                "- Opening",
                "Opening",
                "- Ee",
                "- Ff",
                "Gg gg",
                "Hh",
                "= Jj",
                "= Kk",
                "- Ll",
                "Ll"
            ]
        );
    }

    #[test]
    fn names_are_unique_and_never_break_a_link() {
        let body = [
            heading("Heading1", "Interlude"),
            para("Alpha."),
            heading("Heading1", "Interlude"),
            para("Beta."),
        ];
        let plan = plan(&body.concat());
        assert_eq!(
            outline(&plan),
            ["- Interlude", "Interlude", "- Interlude", "Interlude 2"]
        );
        assert_eq!(
            opening_name("“Well,” she said, “what now?”"),
            "Well, she said, what now"
        );
        assert_eq!(opening_name("No. That was that."), "No. That was that");
        assert_eq!(opening_name("…"), "Scene");
        assert_eq!(
            opening_name("[[Alpha|Beta]] #gamma"),
            "Alpha Beta)) gamma".replace("Alpha", "((Alpha").as_str()
        );
    }

    fn shelf() -> (TempDir, Vault) {
        let dir = TempDir::new().unwrap();
        let root = create_bookshelf(dir.path(), "Stories").unwrap();
        (dir, Vault::open(&root).unwrap())
    }

    fn new(title: &str) -> NewImport<'_> {
        NewImport {
            title,
            project: None,
            world: None,
            form: Form::Novel,
            target: None,
            structure: &THREE_ACT,
        }
    }

    #[test]
    fn makes_a_book_whose_words_are_a_starting_point() {
        let (dir, vault) = shelf();
        let path = dir.path().join("sample.docx");
        let body = [
            para("A. Writer"),
            heading("Heading1", "Part One"),
            heading("Heading2", "Chapter 1"),
            para("Alpha text here."),
            para("***"),
            para("Beta text here."),
            heading("Heading2", "Sample Book"),
            para("Gamma text here."),
        ]
        .concat();
        fs::write(&path, docx(&body)).unwrap();
        let before = fs::read(&path).unwrap();
        let choices = Choices::default();
        let plan = Plan::of(&path, &choices).unwrap();
        let made = import(
            &vault,
            &path,
            &plan.hash,
            &choices,
            &new("Sample Book"),
            now(),
        )
        .unwrap();

        assert_eq!((made.scenes, made.words), (4, 11));
        assert_eq!(fs::read(&path).unwrap(), before);
        let note = fs::read_to_string(&made.book.note.path).unwrap();
        // A scene can't share the book note's file name.
        let listed = "### Part One\n\n- Chapter\n  - [[alpha-text-here|Alpha text here]]\n  - [[beta-text-here|Beta text here]]\n- Sample Book\n  - [[sample-book-2|Sample Book]]\n";
        assert!(note.contains(listed), "{note}");
        assert!(note.contains("status: drafting"), "{note}");
        let contents = made.book.contents().unwrap();
        assert_eq!(contents.placed().count(), 3);
        assert_eq!(contents.unplaced[0].note.title(), "Title page");
        assert!(contents.missing.is_empty());
        let scene = fs::read_to_string(&made.scene).unwrap();
        assert!(
            scene.ends_with("---\n# Alpha text here\n\nAlpha text here.\n"),
            "{scene}"
        );
        assert!(scene.contains("status: draft\n"), "{scene}");

        let (_, history) = vault.snapshot(now()).unwrap();
        assert_eq!(history.written_on(now().date(), None), 0);

        // Into the same world, and not once the document has changed.
        let second = NewImport {
            project: Some(&made.project),
            ..new("Another")
        };
        fs::write(&path, docx(&para("Changed."))).unwrap();
        let error = import(&vault, &path, &plan.hash, &choices, &second, now())
            .err()
            .unwrap();
        assert!(error.to_string().contains("has changed"), "{error}");
        let plan = Plan::of(&path, &choices).unwrap();
        let made = import(&vault, &path, &plan.hash, &choices, &second, now()).unwrap();
        assert_eq!(made.project.books().unwrap().len(), 2);
    }

    #[test]
    fn a_book_exported_and_brought_back_is_the_same() {
        let (dir, vault) = shelf();
        let body = [
            heading("Heading1", "Part One"),
            heading("Heading2", "Chapter 1"),
            r#"<w:p><w:r><w:t xml:space="preserve">It was </w:t></w:r><w:r><w:rPr><w:i/></w:rPr><w:t>very</w:t></w:r><w:r><w:t xml:space="preserve"> 5*3, [[odd]].</w:t></w:r></w:p>"#.to_string(),
            heading("Quote", "A quote."),
            para("***"),
            para("Second scene."),
            heading("Heading2", "The End of It"),
            para("Third scene."),
        ].concat();
        let path = dir.path().join("first.docx");
        fs::write(&path, docx(&body)).unwrap();
        let choices = Choices::default();
        let first = Plan::of(&path, &choices).unwrap();
        let made = import(
            &vault,
            &path,
            &first.hash,
            &choices,
            &new("Sample Book"),
            now(),
        )
        .unwrap();

        let out = dir.path().join("second.docx");
        let config = Config {
            author: Some("A. Writer".to_string()),
            ..Config::default()
        };
        let manuscript = crate::compile::Manuscript::of(&made.book).unwrap();
        let details = submission::Details::of(&config);
        fs::write(
            &out,
            submission::document(&made.book, &manuscript, &details).unwrap(),
        )
        .unwrap();
        let second = Plan::of(&out, &choices).unwrap();

        assert_eq!(second.title, "Sample Book");
        assert_eq!(outline(&second)[1..], outline(&first));
        let texts = |plan: &Plan| -> Vec<String> {
            let scenes = plan
                .parts
                .iter()
                .flat_map(|part| &part.chapters)
                .flat_map(|c| &c.scenes);
            scenes.map(|scene| scene.text.clone()).collect()
        };
        assert_eq!(texts(&second), texts(&first));
        assert_eq!(
            texts(&first)[0],
            "It was *very* 5\\*3, [\\[odd]].\n\n> A quote."
        );
        assert_eq!(made.project.notes(NoteKind::Character).unwrap().len(), 0);
    }
}
