//! Reading Word documents: their paragraphs as Markdown, in order, with what each one is. What to
//! make of them is `import.rs`'s to say.
//!
//! The words come across exactly, with bold, italics and strikethrough. Underlining becomes
//! italics, which it stands for in a manuscript. Footnotes and endnotes become Markdown's, and
//! comments become `%% notes to self %%`. Tracked changes are read as if accepted. What a scene
//! has no place for, such as pictures, is counted in [`Left`] so the writer can be told.
//!
//! Text is escaped only where Markdown, or Story Time, would take it for something else, since
//! the writer sees the backslashes.

use std::collections::HashMap;
use std::io::{Cursor, Read};

use anyhow::{Context, Result, bail};
use roxmltree::{Document as Xml, Node};
use zip::ZipArchive;

/// The most of any one part of a document that's read, so a damaged one can't fill the memory.
/// The text of the longest novels is a few megabytes.
const LARGEST: u64 = 200 * 1024 * 1024;
/// How deeply elements are followed into one another.
const DEEPEST: usize = 60;

/// A Word document as read.
#[derive(Debug, Default)]
pub struct Document {
    pub blocks: Vec<Block>,
    /// The title in the document's properties, which may be left over from another document.
    pub title: Option<String>,
    pub left: Left,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Paragraph),
    PageBreak,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Paragraph {
    pub style: Style,
    /// What it says, with no formatting.
    pub text: String,
    /// The same in Markdown, without what marks a heading, quote or list.
    pub markdown: String,
    /// The footnotes marked in it: each one's label, and its text in Markdown.
    pub notes: Vec<(String, String)>,
    pub centred: bool,
    /// Whether Word numbers it, as in a heading that reads "Chapter 1" with no text of its own.
    pub numbered: bool,
    /// A line drawn across the page, with no words. Typing `---` in Word makes one.
    pub ruled: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Style {
    #[default]
    Plain,
    /// Word's Title style.
    Title,
    Subtitle,
    /// A heading, from 1 for the highest.
    Heading(u8),
    Quote,
    /// An item in a list, by how deep it is, with its number unless it's bulleted.
    Item {
        level: usize,
        number: Option<u64>,
    },
}

impl Paragraph {
    pub fn is_blank(&self) -> bool {
        self.markdown.trim().is_empty() && !self.numbered && !self.ruled
    }
}

/// How much of what a scene has no place for there was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Left {
    pub pictures: usize,
    pub tables: usize,
    pub text_boxes: usize,
    pub comments: usize,
    /// Tracked deletions, left out.
    pub deletions: usize,
    /// Stretches of underlining, brought in as italics.
    pub underlined: usize,
    /// Stretches of hidden text, left out.
    pub hidden: usize,
    /// Characters from fonts of symbols, which have no text to stand for them.
    pub symbols: usize,
}

impl Left {
    /// What the writer should know, a sentence for each.
    pub fn notes(&self) -> Vec<String> {
        let some = |n: usize, one: &str, many: &str| match n {
            1 => format!("1 {one}"),
            n => format!("{n} {many}"),
        };
        let mut notes = Vec::new();
        let mut note = |n: usize, text: String| {
            if n > 0 {
                notes.push(text);
            }
        };
        note(
            self.comments,
            format!(
                "{} became notes to yourself, between %% marks. They aren't counted or exported.",
                some(self.comments, "comment", "comments")
            ),
        );
        note(
            self.deletions,
            format!(
                "Tracked changes are read as if you'd accepted them, which leaves out {}.",
                some(self.deletions, "deletion", "deletions")
            ),
        );
        note(
            self.underlined,
            "Underlined words became italics, which underlining stands for in a manuscript."
                .to_string(),
        );
        note(
            self.pictures,
            format!(
                "{} left out: a scene is only words.",
                some(self.pictures, "picture is", "pictures are")
            ),
        );
        note(
            self.tables,
            format!(
                "The words in {} are here, with a paragraph for each cell.",
                some(self.tables, "table", "tables")
            ),
        );
        note(
            self.text_boxes,
            format!(
                "The words in {} follow the paragraph beside them.",
                some(self.text_boxes, "text box", "text boxes")
            ),
        );
        note(
            self.hidden,
            format!(
                "Hidden text is left out, in {}.",
                some(self.hidden, "place", "places")
            ),
        );
        note(
            self.symbols,
            format!(
                "{} from a font such as Wingdings, which has no letter to stand for it, became {SYMBOL}.",
                some(self.symbols, "symbol", "symbols")
            ),
        );
        notes
    }
}

/// Stands for a character from a font of symbols.
const SYMBOL: char = '◊';

/// Reads a Word document's bytes; `name` is what to call it if it can't be.
pub fn parse(bytes: &[u8], name: &str) -> Result<Document> {
    // Word's older format, which is also how it stores a document with a password.
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        bail!(
            "{name} has a password, or is in Word's older format. Open it in Word and save a copy \
             as a Word document (.docx) without a password"
        );
    }
    let not_word = || {
        format!(
            "{name} isn't a Word document (.docx). Most writing programs can save a copy as one"
        )
    };
    let Ok(mut zip) = ZipArchive::new(Cursor::new(bytes)) else {
        bail!(not_word());
    };
    let links = part(&mut zip, "_rels/.rels")?.unwrap_or_default();
    let main = related(&links, "officeDocument", "")?.unwrap_or("word/document.xml".to_string());
    let text = part(&mut zip, &main)?.with_context(not_word)?;
    let (folder, file) = main.rsplit_once('/').unwrap_or(("", &main));
    let links = part(&mut zip, &format!("{folder}/_rels/{file}.rels"))?.unwrap_or_default();
    let mut beside = |kind: &str| -> Result<String> {
        let Some(path) = related(&links, kind, folder)? else {
            return Ok(String::new());
        };
        Ok(part(&mut zip, &path)?.unwrap_or_default())
    };
    let (styles, numbering) = (beside("styles")?, beside("numbering")?);
    let (footnotes, endnotes) = (beside("footnotes")?, beside("endnotes")?);
    let comments = beside("comments")?;
    let properties = part(&mut zip, "docProps/core.xml")?.unwrap_or_default();

    let xml = Xml::parse(&text).with_context(|| format!("{name} is damaged"))?;
    let body = xml.descendants().find(|node| is(node, "body"));
    let body = body.with_context(not_word)?;
    let mut reader = Reader {
        styles: Styles::read(&styles)?,
        lists: Lists::read(&numbering)?,
        ..Reader::default()
    };
    reader.footnotes = reader.notes(&footnotes, "footnote")?;
    reader.endnotes = reader.notes(&endnotes, "endnote")?;
    reader.comments = comments_in(&comments)?;
    // Only what the text itself leaves out is worth telling of.
    reader.left = Left::default();
    reader.blocks(body, 0);
    reader.finish();
    let title = match properties.is_empty() {
        true => None,
        false => Xml::parse(&properties).ok().and_then(|xml| {
            let title = xml.descendants().find(|node| is(node, "title"))?;
            Some(tidy(title.text()?)).filter(|title| !title.is_empty())
        }),
    };
    Ok(Document {
        blocks: reader.out,
        title,
        left: reader.left,
    })
}

/// A part of the package as text, or `None` if it has no such part.
fn part(zip: &mut ZipArchive<Cursor<&[u8]>>, path: &str) -> Result<Option<String>> {
    let Ok(file) = zip.by_name(path) else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.take(LARGEST + 1)
        .read_to_end(&mut bytes)
        .context("the document is damaged")?;
    if bytes.len() as u64 > LARGEST {
        bail!("the document is too large to read");
    }
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = bytes[2..]
            .chunks_exact(2)
            .map(|pair| unit([pair[0], pair[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    Ok(Some(match bytes.as_slice() {
        [0xFF, 0xFE, ..] => utf16(u16::from_le_bytes),
        [0xFE, 0xFF, ..] => utf16(u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, text @ ..] => String::from_utf8_lossy(text).into_owned(),
        text => String::from_utf8_lossy(text).into_owned(),
    }))
}

/// Where the part of this kind is, going by a `.rels` part beside `folder`.
fn related(links: &str, kind: &str, folder: &str) -> Result<Option<String>> {
    if links.is_empty() {
        return Ok(None);
    }
    let xml = Xml::parse(links).context("the document is damaged")?;
    let target = xml.descendants().find_map(|node| {
        let is_kind = node.attribute("Type")?.rsplit('/').next() == Some(kind);
        is_kind.then(|| node.attribute("Target"))?
    });
    Ok(target.map(|target| match target.strip_prefix('/') {
        Some(path) => path.to_string(),
        None if folder.is_empty() => target.to_string(),
        None => format!("{folder}/{target}"),
    }))
}

fn is(node: &Node, name: &str) -> bool {
    node.is_element() && node.tag_name().name() == name
}

fn child<'a, 'x>(node: Node<'a, 'x>, name: &str) -> Option<Node<'a, 'x>> {
    node.children().find(|node| is(node, name))
}

/// An attribute, whatever its namespace: Word has two, for its two kinds of `.docx`.
fn value<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attribute| attribute.name() == name)
        .map(|attribute| attribute.value())
}

/// The `val` of a child element.
fn setting<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    value(child(node, name)?, "val")
}

/// A setting that's on or off: on when it's there and doesn't say otherwise.
fn switch(node: Node, name: &str) -> Option<bool> {
    let node = child(node, name)?;
    Some(!matches!(value(node, "val"), Some("0" | "false" | "off")))
}

fn tidy(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// How a stretch of text looks, as far as Markdown can say.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    bold: bool,
    italic: bool,
    struck: bool,
    raised: bool,
    lowered: bool,
}

/// What a run's or a style's properties say about how text looks, where they say anything.
#[derive(Debug, Clone, Copy, Default)]
struct Dress {
    bold: Option<bool>,
    italic: Option<bool>,
    struck: Option<bool>,
    capitals: Option<bool>,
    hidden: Option<bool>,
    underlined: Option<bool>,
    /// Raised is `Some(1)`, lowered `Some(-1)`.
    height: Option<i8>,
}

impl Dress {
    fn read(properties: Option<Node>) -> Dress {
        let Some(node) = properties else {
            return Dress::default();
        };
        Dress {
            bold: switch(node, "b"),
            italic: switch(node, "i"),
            struck: switch(node, "strike").or(switch(node, "dstrike")),
            capitals: switch(node, "caps"),
            hidden: switch(node, "vanish"),
            underlined: child(node, "u").map(|u| value(u, "val").is_some_and(|val| val != "none")),
            height: setting(node, "vertAlign").map(|at| match at {
                "superscript" => 1,
                "subscript" => -1,
                _ => 0,
            }),
        }
    }

    /// What this says, and where it's silent, what `under` does.
    fn over(self, under: Dress) -> Dress {
        Dress {
            bold: self.bold.or(under.bold),
            italic: self.italic.or(under.italic),
            struck: self.struck.or(under.struck),
            capitals: self.capitals.or(under.capitals),
            hidden: self.hidden.or(under.hidden),
            underlined: self.underlined.or(under.underlined),
            height: self.height.or(under.height),
        }
    }

    /// A character style on a paragraph's: Word has italics in an italic paragraph stand out by
    /// being upright, and bold and the rest likewise.
    fn within(self, paragraph: Dress) -> Dress {
        let toggle = |a: Option<bool>, b: Option<bool>| match (a, b) {
            (Some(a), Some(b)) => Some(a != b),
            (a, b) => a.or(b),
        };
        Dress {
            bold: toggle(self.bold, paragraph.bold),
            italic: toggle(self.italic, paragraph.italic),
            struck: toggle(self.struck, paragraph.struck),
            capitals: toggle(self.capitals, paragraph.capitals),
            hidden: toggle(self.hidden, paragraph.hidden),
            ..self.over(paragraph)
        }
    }
}

/// A style the document defines.
#[derive(Debug, Clone, Default)]
struct Defined {
    name: String,
    based_on: Option<String>,
    outline: Option<u8>,
    list: Option<(String, usize)>,
    centred: Option<bool>,
    new_page: Option<bool>,
    dress: Dress,
}

#[derive(Debug, Default)]
struct Styles {
    by_id: HashMap<String, Defined>,
    /// The style of paragraphs that name none.
    usual: Option<String>,
}

impl Styles {
    fn read(text: &str) -> Result<Styles> {
        let mut styles = Styles::default();
        if text.is_empty() {
            return Ok(styles);
        }
        let xml = Xml::parse(text).context("the document's styles are damaged")?;
        for node in xml.descendants().filter(|node| is(node, "style")) {
            let Some(id) = value(node, "styleId") else {
                continue;
            };
            if value(node, "type") == Some("paragraph")
                && matches!(value(node, "default"), Some("1" | "true" | "on"))
            {
                styles.usual = Some(id.to_string());
            }
            let layout = Layout::read(child(node, "pPr"));
            styles.by_id.insert(
                id.to_string(),
                Defined {
                    name: setting(node, "name").unwrap_or(id).to_lowercase(),
                    based_on: setting(node, "basedOn").map(String::from),
                    outline: layout.outline,
                    list: layout.list,
                    centred: layout.centred,
                    new_page: layout.new_page,
                    dress: Dress::read(child(node, "rPr")),
                },
            );
        }
        Ok(styles)
    }

    /// The style, then each it's based on.
    fn chain(&self, id: Option<&str>) -> impl Iterator<Item = &Defined> {
        let first = id.and_then(|id| self.by_id.get(id));
        let next = |style: &&Defined| self.by_id.get(style.based_on.as_deref()?);
        std::iter::successors(first, next).take(20)
    }

    fn dress(&self, id: Option<&str>) -> Dress {
        self.chain(id)
            .fold(Dress::default(), |dress, style| dress.over(style.dress))
    }
}

/// What a paragraph's or a style's properties say about where it goes.
#[derive(Debug, Default)]
struct Layout {
    outline: Option<u8>,
    list: Option<(String, usize)>,
    centred: Option<bool>,
    new_page: Option<bool>,
}

impl Layout {
    fn read(properties: Option<Node>) -> Layout {
        let Some(node) = properties else {
            return Layout::default();
        };
        Layout {
            outline: setting(node, "outlineLvl").and_then(|level| level.parse().ok()),
            list: child(node, "numPr").map(|list| {
                let level = setting(list, "ilvl").and_then(|level| level.parse().ok());
                let id = setting(list, "numId").unwrap_or_default();
                (id.to_string(), level.unwrap_or(0))
            }),
            centred: setting(node, "jc").map(|side| side == "center"),
            new_page: switch(node, "pageBreakBefore"),
        }
    }
}

/// The document's lists, and how far each has counted.
#[derive(Debug, Default)]
struct Lists {
    /// By list and level: what it counts from, or `None` for bullets.
    levels: HashMap<(String, usize), Option<u64>>,
    /// The items so far in each list, by level.
    counts: HashMap<String, Vec<u64>>,
}

impl Lists {
    fn read(text: &str) -> Result<Lists> {
        let mut lists = Lists::default();
        if text.is_empty() {
            return Ok(lists);
        }
        let xml = Xml::parse(text).context("the document's lists are damaged")?;
        let level = |node: Node| -> Option<(usize, Option<u64>)> {
            let start = setting(node, "start").and_then(|start| start.parse().ok());
            let counts = !matches!(setting(node, "numFmt"), Some("bullet" | "none"));
            let number = counts.then_some(start.unwrap_or(1));
            Some((value(node, "ilvl")?.parse().ok()?, number))
        };
        let mut kinds: HashMap<&str, Vec<(usize, Option<u64>)>> = HashMap::new();
        for node in xml.descendants().filter(|node| is(node, "abstractNum")) {
            let levels = node.children().filter(|node| is(node, "lvl"));
            if let Some(id) = value(node, "abstractNumId") {
                kinds.insert(id, levels.filter_map(level).collect());
            }
        }
        for node in xml.descendants().filter(|node| is(node, "num")) {
            let Some(id) = value(node, "numId") else {
                continue;
            };
            let kind = setting(node, "abstractNumId").and_then(|kind| kinds.get(kind));
            for &(at, number) in kind.into_iter().flatten() {
                lists.levels.insert((id.to_string(), at), number);
            }
            for change in node.children().filter(|node| is(node, "lvlOverride")) {
                let at = value(change, "ilvl").and_then(|at| at.parse().ok());
                let start = setting(change, "startOverride").and_then(|start| start.parse().ok());
                if let (Some(at), Some(start)) = (at, start)
                    && let Some(Some(number)) = lists.levels.get_mut(&(id.to_string(), at))
                {
                    *number = start;
                }
            }
        }
        Ok(lists)
    }

    /// The next item of a list: its number, or `None` for a bullet.
    fn next(&mut self, id: &str, level: usize) -> Option<u64> {
        let level = level.min(8);
        let first = self.levels.get(&(id.to_string(), level)).copied().flatten();
        let counts = self.counts.entry(id.to_string()).or_default();
        counts.resize(level + 1, 0);
        counts[level] += 1;
        first.map(|first| first + counts[level] - 1)
    }
}

/// Part of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Text of one look. A line break in it is `\n`.
    Text(Look, String),
    /// Markdown of its own: a footnote's mark, or a comment.
    Mark(String),
    PageBreak,
}

#[derive(Debug, Default)]
struct Reader {
    styles: Styles,
    lists: Lists,
    /// The text of each footnote, endnote and comment, by its ID.
    footnotes: HashMap<String, String>,
    endnotes: HashMap<String, String>,
    comments: HashMap<String, String>,
    left: Left,
    out: Vec<Block>,
    /// The paragraph being read: its pieces, and the footnotes marked in it.
    pieces: Vec<Piece>,
    notes: Vec<(String, String)>,
    /// How many footnotes there have been.
    noted: usize,
    /// Whether a line is drawn across the page in it.
    ruled: bool,
    /// Paragraphs in text boxes, which follow the paragraph they're anchored in.
    boxed: Vec<Block>,
}

impl Reader {
    /// The text of each note in a part of footnotes or endnotes.
    fn notes(&mut self, text: &str, kind: &str) -> Result<HashMap<String, String>> {
        let mut notes = HashMap::new();
        if text.is_empty() {
            return Ok(notes);
        }
        let xml = Xml::parse(text).context("the document's notes are damaged")?;
        for node in xml.descendants().filter(|node| is(node, kind)) {
            // The lines Word draws above the notes are stored as notes of these types.
            let Some(id) = value(node, "id").filter(|_| value(node, "type").is_none()) else {
                continue;
            };
            let mut lines = Vec::new();
            for paragraph in node.descendants().filter(|node| is(node, "p")) {
                let id = child(paragraph, "pPr").and_then(|node| setting(node, "pStyle"));
                self.inline(paragraph, self.styles.dress(id), 0);
                let pieces = std::mem::take(&mut self.pieces);
                lines.push(markdown(&pieces).replace('\n', " "));
            }
            notes.insert(id.to_string(), lines.join(" ").trim().to_string());
        }
        Ok(notes)
    }

    fn blocks(&mut self, node: Node, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        for node in node.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "p" => self.paragraph(node),
                "tbl" => {
                    self.left.tables += 1;
                    self.blocks(node, depth + 1);
                }
                "sdt" if is_contents(node) => {}
                "del" | "moveFrom" => self.left.deletions += 1,
                "AlternateContent" => {
                    if let Some(node) = node.children().find(Node::is_element) {
                        self.blocks(node, depth + 1);
                    }
                }
                _ => self.blocks(node, depth + 1),
            }
        }
    }

    fn paragraph(&mut self, node: Node) {
        let properties = child(node, "pPr");
        let id = properties.and_then(|node| setting(node, "pStyle"));
        let id = id.map(String::from).or_else(|| self.styles.usual.clone());
        let id = id.as_deref();
        let own = Layout::read(properties);
        let styles: Vec<&Defined> = self.styles.chain(id).collect();
        // Word's own contents list, typed out from the headings.
        if styles
            .iter()
            .any(|style| style.name.starts_with("toc ") || style.name == "table of figures")
        {
            return;
        }
        let list = own
            .list
            .or_else(|| styles.iter().find_map(|style| style.list.clone()));
        // List 0 is how a paragraph says it's in none.
        let list = list.filter(|(id, _)| id != "0" && !id.is_empty());
        let outline = own
            .outline
            .or(styles.iter().find_map(|style| style.outline));
        // A style based on a heading is one too, but one based on the title is more likely the
        // author's name or the date.
        let own_name = styles.first().and_then(|style| named(&style.name));
        let named = own_name.or_else(|| {
            let under = styles.iter().skip(1).find_map(|style| named(&style.name))?;
            Some(match under {
                Style::Title => Style::Subtitle,
                style => style,
            })
        });
        let style = match (named, outline) {
            (Some(style), _) => style,
            (None, Some(level @ 0..9)) => Style::Heading(level + 1),
            _ => Style::Plain,
        };
        let centred = own
            .centred
            .or(styles.iter().find_map(|style| style.centred));
        let new_page = own
            .new_page
            .or(styles.iter().find_map(|style| style.new_page));
        // How a heading or a quote looks says what it is, and Markdown says that its own way.
        let dress = match style {
            Style::Plain => self.styles.dress(id),
            _ => Dress::default(),
        };

        if new_page == Some(true) {
            self.end_page();
        }
        self.inline(node, dress, 0);
        // When the end of the paragraph is a tracked deletion, it goes on into the next.
        let mark = properties.and_then(|node| child(node, "rPr"));
        if mark.is_some_and(|mark| child(mark, "del").is_some()) {
            return;
        }
        let item = list.map(|(id, level)| (level, self.lists.next(&id, level)));
        let style = match (style, item) {
            (Style::Plain, Some((level, number))) => Style::Item { level, number },
            (style, _) => style,
        };
        let is_heading = matches!(style, Style::Heading(_) | Style::Title);
        let numbered = is_heading && item.is_some_and(|(_, number)| number.is_some());
        self.end_paragraph(style, centred == Some(true), numbered);
        let border = properties.and_then(|node| child(node, "pBdr"));
        if border.is_some_and(is_line) {
            self.draw_line();
        }
        let section = properties.and_then(|node| child(node, "sectPr"));
        if section.is_some_and(|section| setting(section, "type") != Some("continuous")) {
            self.end_page();
        }
    }

    /// Adds a line under the paragraph just read. Word draws only one under several with the same
    /// border.
    fn draw_line(&mut self) {
        let line = Paragraph {
            ruled: true,
            ..Paragraph::default()
        };
        if let Some(Block::Paragraph(last)) = self.out.last_mut()
            && last.is_blank()
        {
            *last = line;
            return;
        }
        let above = self.out.len().checked_sub(2);
        if let Some(above) = above
            && matches!(&self.out[above], Block::Paragraph(p) if p.ruled)
        {
            self.out.remove(above);
        }
        self.out.push(Block::Paragraph(line));
    }

    fn end_page(&mut self) {
        if !matches!(self.out.last(), None | Some(Block::PageBreak)) {
            self.out.push(Block::PageBreak);
        }
    }

    /// Makes a paragraph of the pieces read, or more than one if there's a page break among them.
    fn end_paragraph(&mut self, style: Style, centred: bool, numbered: bool) {
        let pieces = std::mem::take(&mut self.pieces);
        let mut notes = std::mem::take(&mut self.notes);
        let ruled = std::mem::take(&mut self.ruled);
        let stretches: Vec<&[Piece]> = pieces.split(|piece| *piece == Piece::PageBreak).collect();
        let last = stretches.len() - 1;
        for (i, stretch) in stretches.into_iter().enumerate() {
            if i > 0 {
                self.end_page();
            }
            let markdown = markdown(stretch);
            // A page break often has a paragraph to itself, which isn't a blank line.
            if last > 0 && markdown.trim().is_empty() {
                continue;
            }
            let (here, later) = std::mem::take(&mut notes)
                .into_iter()
                .partition(|(label, _)| markdown.contains(&format!("[^{label}]")));
            notes = later;
            self.out.push(Block::Paragraph(Paragraph {
                style,
                text: plain(stretch),
                ruled: ruled && markdown.trim().is_empty(),
                markdown,
                notes: here,
                centred,
                numbered,
            }));
        }
        self.out.append(&mut self.boxed);
    }

    /// Ends a paragraph the document stops in the middle of.
    fn finish(&mut self) {
        if !self.pieces.is_empty() {
            self.end_paragraph(Style::Plain, false, false);
        }
        while matches!(self.out.last(), Some(Block::PageBreak)) {
            self.out.pop();
        }
    }

    /// Reads the runs of text in a paragraph, a link or the like.
    fn inline(&mut self, node: Node, dress: Dress, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        for node in node.children().filter(Node::is_element) {
            match node.tag_name().name() {
                "r" => self.run(node, dress, depth + 1),
                "pPr" | "rPr" | "sdtPr" | "sdtEndPr" => {}
                "del" | "moveFrom" => self.left.deletions += 1,
                // The reading above a word in Japanese or Chinese, not the word.
                "rt" => {}
                _ => self.inline(node, dress, depth + 1),
            }
        }
    }

    fn run(&mut self, node: Node, paragraph: Dress, depth: usize) {
        let properties = child(node, "rPr");
        let style = properties.and_then(|node| setting(node, "rStyle"));
        let styled = self.styles.dress(style).within(paragraph);
        let dress = Dress::read(properties).over(styled);
        let has_text = node.children().any(|node| is(&node, "t"));
        if dress.hidden == Some(true) {
            self.left.hidden += usize::from(has_text);
            return;
        }
        let is_link = style.is_some_and(|id| {
            let mut names = self.styles.chain(Some(id)).map(|style| style.name.as_str());
            names.any(|name| name.contains("hyperlink"))
        });
        let underlined = dress.underlined == Some(true) && !is_link;
        self.left.underlined += usize::from(underlined && has_text);
        let look = Look {
            bold: dress.bold == Some(true),
            italic: dress.italic == Some(true) || underlined,
            struck: dress.struck == Some(true),
            raised: dress.height == Some(1),
            lowered: dress.height == Some(-1),
        };
        self.contents(node, look, dress.capitals == Some(true), depth);
    }

    fn contents(&mut self, node: Node, look: Look, capitals: bool, depth: usize) {
        if depth > DEEPEST {
            return;
        }
        for node in node.children().filter(Node::is_element) {
            let id = value(node, "id").unwrap_or_default();
            match node.tag_name().name() {
                "t" => {
                    let text = node.text().unwrap_or_default().replace(['\n', '\r'], " ");
                    self.say(look, if capitals { text.to_uppercase() } else { text });
                }
                "tab" | "ptab" => self.say(look, " ".to_string()),
                "noBreakHyphen" => self.say(look, "-".to_string()),
                "cr" => self.say(look, "\n".to_string()),
                "br" => match value(node, "type") {
                    Some("page") => self.pieces.push(Piece::PageBreak),
                    Some("column") => self.say(look, " ".to_string()),
                    _ => self.say(look, "\n".to_string()),
                },
                "sym" => {
                    self.say(look, SYMBOL.to_string());
                    self.left.symbols += 1;
                }
                "footnoteReference" => self.note(self.footnotes.get(id).cloned()),
                "endnoteReference" => self.note(self.endnotes.get(id).cloned()),
                "commentReference" => {
                    if let Some(comment) = self.comments.get(id) {
                        self.pieces.push(Piece::Mark(format!("%% {comment} %%")));
                        self.left.comments += 1;
                    }
                }
                // Two versions of one thing, the first for newer programs.
                "AlternateContent" => {
                    if let Some(node) = node.children().find(Node::is_element) {
                        self.contents(node, look, capitals, depth + 1);
                    }
                }
                "drawing" | "pict" | "object" => self.drawing(node, depth),
                "ruby" => {
                    if let Some(base) = child(node, "rubyBase") {
                        self.inline(base, Dress::default(), depth + 1);
                    }
                }
                _ => {}
            }
        }
    }

    fn say(&mut self, look: Look, text: String) {
        self.pieces.push(Piece::Text(look, text));
    }

    fn note(&mut self, text: Option<String>) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        self.noted += 1;
        let label = self.noted.to_string();
        self.pieces.push(Piece::Mark(format!("[^{label}]")));
        self.notes.push((label, text));
    }

    /// A picture, or a text box, whose words are kept.
    fn drawing(&mut self, node: Node, depth: usize) {
        if node
            .descendants()
            .any(|node| value(node, "hr") == Some("t"))
        {
            self.ruled = true;
            return;
        }
        let text = node.descendants().find(|node| is(node, "txbxContent"));
        let Some(text) = text else {
            let is_picture = |node: Node| is(&node, "blip") || is(&node, "imagedata");
            self.left.pictures += usize::from(node.descendants().any(is_picture));
            return;
        };
        self.left.text_boxes += 1;
        let pieces = std::mem::take(&mut self.pieces);
        let notes = std::mem::take(&mut self.notes);
        let out = std::mem::take(&mut self.out);
        let boxed = std::mem::take(&mut self.boxed);
        self.blocks(text, depth + 1);
        let inside = std::mem::replace(&mut self.out, out);
        self.boxed = boxed;
        self.boxed.extend(inside);
        self.pieces = pieces;
        self.notes = notes;
    }
}

/// Whether a paragraph's borders are a line under it, and not a box around it.
fn is_line(borders: Node) -> bool {
    let drawn = |side| setting_on(borders, side);
    drawn("bottom") && !drawn("left") && !drawn("right")
}

fn setting_on(borders: Node, side: &str) -> bool {
    setting(borders, side).is_some_and(|line| !matches!(line, "nil" | "none"))
}

/// What a style is, by its name. Word calls its own styles by these whatever language it's in.
fn named(name: &str) -> Option<Style> {
    match name {
        "title" => Some(Style::Title),
        "subtitle" | "author" | "date" => Some(Style::Subtitle),
        "quote" | "intense quote" | "block text" => Some(Style::Quote),
        _ => {
            let level = name.strip_prefix("heading ")?.parse().ok()?;
            (1..=9).contains(&level).then_some(Style::Heading(level))
        }
    }
}

/// Whether a block of the document is the contents list Word makes.
fn is_contents(node: Node) -> bool {
    let properties = child(node, "sdtPr");
    properties.is_some_and(|node| {
        node.descendants()
            .filter(|node| is(node, "docPartGallery"))
            .any(|node| value(node, "val") == Some("Table of Contents"))
    })
}

/// Each comment, with who made it, on one line.
fn comments_in(text: &str) -> Result<HashMap<String, String>> {
    let mut comments = HashMap::new();
    if text.is_empty() {
        return Ok(comments);
    }
    let xml = Xml::parse(text).context("the document's comments are damaged")?;
    for node in xml.descendants().filter(|node| is(node, "comment")) {
        let paragraphs = node.descendants().filter(|node| is(node, "p"));
        let text: Vec<String> = paragraphs
            .map(|node| {
                let text = node.descendants().filter(|node| is(node, "t"));
                text.filter_map(|node| node.text()).collect()
            })
            .collect();
        let text = tidy(&text.join(" ")).replace("%%", "%");
        if let Some(id) = value(node, "id").filter(|_| !text.is_empty()) {
            let author = value(node, "author").map(tidy).unwrap_or_default();
            let author = author.replace("%%", "%");
            let comment = match author.is_empty() {
                true => format!("Comment: {text}"),
                false => format!("{author}: {text}"),
            };
            comments.insert(id.to_string(), comment);
        }
    }
    Ok(comments)
}

/// What the pieces say, without the notes.
fn plain(pieces: &[Piece]) -> String {
    let text: String = pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(_, text) => text.as_str(),
            _ => "",
        })
        .collect();
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    lines.join("\n").trim().to_string()
}

/// The pieces in Markdown, a line for each line. Spaces at either end of a line, such as an indent
/// made with tabs, are left out.
fn markdown(pieces: &[Piece]) -> String {
    let mut lines: Vec<Vec<Piece>> = vec![Vec::new()];
    for piece in pieces {
        match piece {
            Piece::Text(look, text) => {
                for (i, text) in text.split('\n').enumerate() {
                    if i > 0 {
                        lines.push(Vec::new());
                    }
                    if !text.is_empty() {
                        lines
                            .last_mut()
                            .expect("there's always a line")
                            .push(Piece::Text(*look, text.to_string()));
                    }
                }
            }
            mark => lines
                .last_mut()
                .expect("there's always a line")
                .push(mark.clone()),
        }
    }
    let lines: Vec<String> = lines
        .into_iter()
        .map(line)
        .filter(|line| !line.is_empty())
        .collect();
    lines.join("\n")
}

/// Pieces of one line in Markdown.
fn line(pieces: Vec<Piece>) -> String {
    let pieces = joined(pieces);
    // Every character of the line, with a mark as one that isn't text.
    let mut chars: Vec<char> = Vec::new();
    for piece in &pieces {
        match piece {
            Piece::Text(_, text) => chars.extend(text.chars()),
            _ => chars.push('\u{fffc}'),
        }
    }
    let first = chars
        .iter()
        .position(|c| !c.is_whitespace())
        .unwrap_or(chars.len());
    let struck = pieces
        .iter()
        .any(|piece| matches!(piece, Piece::Text(look, _) if look.struck));
    let mut out = String::new();
    let mut at = 0;
    // Whether what's just been written ended with a `*` or the like.
    let mut closed = false;
    for piece in &pieces {
        let (look, length) = match piece {
            Piece::Text(look, text) => (*look, text.chars().count()),
            Piece::Mark(mark) => {
                out.push_str(mark);
                closed = false;
                at += 1;
                continue;
            }
            Piece::PageBreak => {
                at += 1;
                continue;
            }
        };
        let (mut from, mut to) = (at, at + length);
        at = to;
        let written = |from: usize, to: usize| -> String {
            (from..to).fold(String::new(), |mut text, i| {
                let among_marks =
                    (struck && chars[i] == '~') || (look != Look::default() && chars[i] == '*');
                if among_marks || must_escape(&chars[first..], i.wrapping_sub(first)) {
                    text.push('\\');
                }
                text.push(chars[i]);
                text
            })
        };
        if look == Look::default() {
            out.push_str(&written(from, to));
            closed = false;
            continue;
        }
        // Emphasis has to touch the words, not the spaces around them.
        while from < to && chars[from].is_whitespace() {
            out.push(chars[from]);
            closed = false;
            from += 1;
        }
        let end = to;
        while from < to && chars[to - 1].is_whitespace() {
            to -= 1;
        }
        if from < to {
            let before = from.checked_sub(1).map(|i| chars[i]);
            let after = chars.get(to).copied();
            let touches = closed
                || (to == end && after.is_some_and(|c| !c.is_whitespace()) && {
                    // The next piece has a look of its own, so its marks would run into these.
                    next_look(&pieces, to) != Look::default()
                });
            // One kind of mark inside another has the other beside it, not a letter.
            let nested = look.struck && (look.bold || look.italic);
            let fits = |inside: char, outside: Option<char>| {
                (inside.is_alphanumeric() && !nested)
                    || outside.is_none_or(|c| !c.is_alphanumeric())
            };
            let fits = !touches && fits(chars[from], before) && fits(chars[to - 1], after);
            let (open, close) = around(look, fits);
            out.push_str(&open);
            out.push_str(&written(from, to));
            out.push_str(&close);
            closed = fits;
        }
        out.extend(&chars[to..end]);
        if to < end {
            closed = false;
        }
    }
    out.trim().to_string()
}

/// How the text from the character numbered `at` looks.
fn next_look(pieces: &[Piece], at: usize) -> Look {
    let mut start = 0;
    for piece in pieces {
        let (look, length) = match piece {
            Piece::Text(look, text) => (*look, text.chars().count()),
            _ => (Look::default(), 1),
        };
        if at < start + length {
            return look;
        }
        start += length;
    }
    Look::default()
}

/// What goes before and after text to make it look so. Where Markdown's own marks wouldn't be
/// read, as in the middle of a word, HTML's are.
fn around(look: Look, fits: bool) -> (String, String) {
    let mut open = String::new();
    let mut close = String::new();
    for (on, mark, tag) in [
        (look.struck, "~~", "s"),
        (look.bold, "**", "b"),
        (look.italic, "*", "i"),
        (look.raised, "", "sup"),
        (look.lowered && !look.raised, "", "sub"),
    ] {
        if !on {
            continue;
        }
        if fits && !mark.is_empty() {
            open.push_str(mark);
            close.insert_str(0, mark);
        } else {
            open.push_str(&format!("<{tag}>"));
            close.insert_str(0, &format!("</{tag}>"));
        }
    }
    (open, close)
}

/// Joins pieces that look the same. Spaces look like what's on both sides of them, and the
/// ending of a number, which Word raises for itself, like the number: 1st, not 1^st^.
fn joined(pieces: Vec<Piece>) -> Vec<Piece> {
    let mut out: Vec<Piece> = Vec::new();
    for mut piece in pieces {
        if let Piece::Text(look, text) = &mut piece {
            let after_number = matches!(out.last(), Some(Piece::Text(_, before))
                if before.ends_with(|c: char| c.is_ascii_digit()));
            if look.raised && after_number && matches!(text.as_str(), "st" | "nd" | "rd" | "th") {
                look.raised = false;
            }
        }
        match (out.last_mut(), &piece) {
            (Some(Piece::Text(before, text)), Piece::Text(look, more)) if before == look => {
                text.push_str(more);
            }
            _ => out.push(piece),
        }
        // `*one*` and `*two*` with a plain space between them are `*one two*`.
        if let [
            ..,
            Piece::Text(first, _),
            Piece::Text(_, space),
            Piece::Text(last, _),
        ] = out.as_slice()
            && first == last
            && space.chars().all(char::is_whitespace)
        {
            let Some(Piece::Text(_, last)) = out.pop() else {
                unreachable!()
            };
            let Some(Piece::Text(_, space)) = out.pop() else {
                unreachable!()
            };
            if let Some(Piece::Text(_, text)) = out.last_mut() {
                text.push_str(&space);
                text.push_str(&last);
            }
        }
    }
    out
}

/// Whether the character numbered `i` in a line needs a backslash, or Markdown or Story Time
/// would take it for more than itself.
fn must_escape(line: &[char], i: usize) -> bool {
    let Some(&c) = line.get(i) else {
        return false;
    };
    let before = i.checked_sub(1).map(|i| line[i]);
    let after = line.get(i + 1).copied();
    let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
    let letter = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
    let same = |c: char| line.iter().filter(|&&other| other == c).count();
    match c {
        '\\' | '`' => true,
        '*' => i == 0 || !(space(before) && space(after)),
        '_' => i == 0 || !((letter(before) && letter(after)) || (space(before) && space(after))),
        '~' => same('~') > 1,
        '%' => before == Some('%'),
        // [[a link]], [^a footnote] and [!a callout], or a line that defines a link.
        '[' => {
            before == Some('[')
                || matches!(after, Some('^' | '!'))
                || (i == 0 && line.windows(2).any(|pair| pair == [']', ':']))
        }
        '(' => matches!(before, Some(']' | '\u{fffc}')),
        '^' => after == Some('['),
        '<' => after.is_some_and(|c| c.is_alphabetic() || matches!(c, '/' | '?')),
        '!' => before == Some('<'),
        '&' => {
            let name = line[i + 1..]
                .iter()
                .take_while(|c| c.is_alphanumeric() || **c == '#');
            let length = name.count();
            length > 0 && line.get(i + 1 + length) == Some(&';')
        }
        '>' => i == 0,
        '|' => i == 0,
        '#' => {
            let rest = line.iter().position(|&c| c != '#');
            i == 0 && space(rest.map(|at| line[at]))
        }
        '-' | '+' | '=' => i == 0 && (space(after) || line.iter().all(|&other| other == c)),
        '.' | ')' => {
            (1..10).contains(&i) && space(after) && line[..i].iter().all(char::is_ascii_digit)
        }
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::text::xml_escape as escape;
    use crate::words;
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
    use std::io::Write;
    use zip::ZipWriter;
    use zip::write::SimpleFileOptions;

    const NAMESPACE: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

    /// A paragraph of plain text.
    pub(crate) fn para(text: &str) -> String {
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
            escape(text)
        )
    }

    /// A paragraph in one of the styles [`docx`] defines.
    pub(crate) fn heading(style: &str, text: &str) -> String {
        para(text).replace(
            "<w:p>",
            &format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/></w:pPr>"#),
        )
    }

    pub(crate) fn centred(text: &str) -> String {
        para(text).replace("<w:p>", r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr>"#)
    }

    /// A Word document with these paragraphs.
    pub(crate) fn docx(body: &str) -> Vec<u8> {
        docx_with(body, &[])
    }

    fn docx_with(body: &str, parts: &[(&str, String)]) -> Vec<u8> {
        let mut styles = String::from(
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="Title"><w:name w:val="Title"/></w:style><w:style w:type="paragraph" w:styleId="Subtitle"><w:name w:val="Subtitle"/></w:style><w:style w:type="paragraph" w:styleId="Quote"><w:name w:val="Quote"/><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Thought"><w:name w:val="Thought"/><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="TOC1"><w:name w:val="toc 1"/></w:style><w:style w:type="character" w:styleId="Emphasis"><w:name w:val="Emphasis"/><w:rPr><w:i/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="Kapitel"><w:name w:val="My chapters"/><w:basedOn w:val="Heading1"/></w:style>"#,
        );
        for level in 1..=3 {
            styles.push_str(&format!(r#"<w:style w:type="paragraph" w:styleId="Heading{level}"><w:name w:val="heading {level}"/><w:rPr><w:b/></w:rPr></w:style>"#));
        }
        let mut links =
            String::from(r#"<Relationship Id="s" Type="x/styles" Target="styles.xml"/>"#);
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, text: &str| {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        };
        for (kind, xml) in parts {
            links.push_str(&format!(
                r#"<Relationship Id="{kind}" Type="x/{kind}" Target="/word/{kind}.xml"/>"#
            ));
            add(
                &format!("word/{kind}.xml"),
                &format!("<w:{kind} {NAMESPACE}>{xml}</w:{kind}>"),
            );
        }
        add(
            "_rels/.rels",
            r#"<Relationships><Relationship Id="d" Type="x/officeDocument" Target="word/document.xml"/></Relationships>"#,
        );
        add(
            "word/_rels/document.xml.rels",
            &format!("<Relationships>{links}</Relationships>"),
        );
        add(
            "word/styles.xml",
            &format!("<w:styles {NAMESPACE}>{styles}</w:styles>"),
        );
        add(
            "word/document.xml",
            &format!("<w:document {NAMESPACE}><w:body>{body}</w:body></w:document>"),
        );
        zip.finish().unwrap().into_inner()
    }

    fn paragraphs(document: &Document) -> Vec<&Paragraph> {
        let blocks = document.blocks.iter();
        blocks
            .filter_map(|block| match block {
                Block::Paragraph(paragraph) => Some(paragraph),
                Block::PageBreak => None,
            })
            .collect()
    }

    fn read(body: &str) -> Document {
        parse(&docx(body), "test.docx").unwrap()
    }

    /// The Markdown of a paragraph of runs, each with its properties.
    fn runs(runs: &[(&str, &str)]) -> String {
        let runs: String = runs
            .iter()
            .map(|(properties, text)| {
                format!(
                    r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{}</w:t></w:r>"#,
                    escape(text)
                )
            })
            .collect();
        let document = read(&format!("<w:p>{runs}</w:p>"));
        paragraphs(&document)[0].markdown.clone()
    }

    #[test]
    fn keeps_bold_and_italics_where_they_are() {
        let i = "<w:i/>";
        assert_eq!(
            runs(&[("", "It was "), (i, "very"), ("", " cold.")]),
            "It was *very* cold."
        );
        assert_eq!(
            runs(&[("", "It was"), (i, " very "), ("", "cold.")]),
            "It was *very* cold."
        );
        assert_eq!(runs(&[(i, "one"), ("", " "), (i, "two")]), "*one two*");
        assert_eq!(
            runs(&[("<w:b/>", "Bold"), ("", ", "), ("<w:b/><w:i/>", "both")]),
            "**Bold**, ***both***"
        );
        assert_eq!(runs(&[(r#"<w:i w:val="0"/>"#, "upright")]), "upright");
        assert_eq!(
            runs(&[(r#"<w:rStyle w:val="Emphasis"/>"#, "styled")]),
            "*styled*"
        );
        assert_eq!(runs(&[(r#"<w:u w:val="single"/>"#, "ruled")]), "*ruled*");
        assert_eq!(runs(&[("<w:caps/>", "loud")]), "LOUD");
        assert_eq!(runs(&[("<w:strike/>", "gone")]), "~~gone~~");
        assert_eq!(
            runs(&[
                ("", "the 1"),
                (r#"<w:vertAlign w:val="superscript"/>"#, "st")
            ]),
            "the 1st"
        );
        // Marks that Markdown wouldn't read here.
        assert_eq!(
            runs(&[(i, "“Stop!”"), ("", "he said")]),
            "<i>“Stop!”</i>he said"
        );
        assert_eq!(
            runs(&[("<w:b/>", "bold"), (i, "italic")]),
            "<b>bold</b>*italic*"
        );
        // Italics in a paragraph that's in italics stand upright.
        let thought = r#"<w:p><w:pPr><w:pStyle w:val="Thought"/></w:pPr><w:r><w:t xml:space="preserve">I </w:t></w:r><w:r><w:rPr><w:rStyle w:val="Emphasis"/></w:rPr><w:t>am</w:t></w:r></w:p>"#;
        assert_eq!(paragraphs(&read(thought))[0].markdown, "*I* am");
    }

    #[test]
    fn escapes_only_what_would_be_read_as_something_else() {
        for plain in [
            "\u{201c}Don\u{2019}t,\u{201d} she said - and that was that.",
            "5 * 3 [check this] snake_case #hashtag 50% <3 AT&T ~5 km (really)",
            "-5 degrees. 1990 was long ago.",
            "[TK]",
        ] {
            assert_eq!(runs(&[("", plain)]), plain);
        }
        for (text, markdown) in [
            ("1990. That was the year.", r"1990\. That was the year."),
            ("- Hello, he said.", r"\- Hello, he said."),
            ("# 7 on the list", r"\# 7 on the list"),
            ("%%not a note%%", r"%\%not a note%\%"),
            (
                "a [[link]] and [this](that)",
                r"a [\[link]] and [this]\(that)",
            ),
            ("<b> & &amp;", r"\<b> & \&amp;"),
            ("<!-- seen -->", r"<\!-- seen -->"),
            ("*sigh*", r"\*sigh\*"),
            ("[TK]: later", r"\[TK]: later"),
        ] {
            assert_eq!(runs(&[("", text)]), markdown);
        }
    }

    /// What Markdown reads as, a character at a time: whether it's bold, italic and struck.
    fn seen(markdown: &str) -> Vec<(char, [bool; 3])> {
        let mut look = [false; 3];
        let mut out = Vec::new();
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS;
        for event in Parser::new_ext(markdown, options) {
            match event {
                Event::Start(Tag::Strong) => look[0] = true,
                Event::End(TagEnd::Strong) => look[0] = false,
                Event::Start(Tag::Emphasis) => look[1] = true,
                Event::End(TagEnd::Emphasis) => look[1] = false,
                Event::Start(Tag::Strikethrough) => look[2] = true,
                Event::End(TagEnd::Strikethrough) => look[2] = false,
                Event::InlineHtml(tag) => {
                    let on = !tag.starts_with("</");
                    match tag.trim_matches(['<', '/', '>']) {
                        "b" => look[0] = on,
                        "i" => look[1] = on,
                        "s" => look[2] = on,
                        other => panic!("{other} in {markdown}"),
                    }
                }
                Event::Start(Tag::Paragraph) | Event::End(TagEnd::Paragraph) => {}
                Event::Text(text) => {
                    out.extend(
                        text.chars()
                            .filter(|c| !c.is_whitespace())
                            .map(|c| (c, look)),
                    );
                }
                Event::SoftBreak | Event::HardBreak => {}
                other => panic!("{other:?} in {markdown}"),
            }
        }
        out
    }

    #[test]
    fn whatever_is_written_reads_back_as_it_was() {
        const BITS: [&str; 42] = [
            "a",
            "b",
            "word",
            "Two words",
            " ",
            " ",
            " ",
            " ",
            ".",
            ",",
            "!",
            "?",
            "*",
            "**",
            "_",
            "__",
            "~",
            "~~",
            "`",
            "[",
            "]",
            "(",
            ")",
            "[[",
            "]]",
            "<",
            ">",
            "<b>",
            "&amp;",
            "&",
            "#",
            "-",
            "+",
            "1.",
            "12)",
            "%%",
            "\\",
            "“",
            "”",
            "—",
            "|",
            "^",
        ];
        let mut seed: u64 = 7;
        let mut random = |below: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % below as u64) as usize
        };
        for _ in 0..30_000 {
            let mut pieces = Vec::new();
            let mut wanted = Vec::new();
            for _ in 0..1 + random(5) {
                let look = match random(6) {
                    0 | 1 => Look {
                        italic: true,
                        ..Look::default()
                    },
                    2 => Look {
                        bold: true,
                        ..Look::default()
                    },
                    3 => Look {
                        bold: true,
                        italic: true,
                        struck: random(3) == 0,
                        ..Look::default()
                    },
                    _ => Look::default(),
                };
                let text: String = (0..1 + random(4))
                    .map(|_| BITS[random(BITS.len())])
                    .collect();
                let marks = [look.bold, look.italic, look.struck];
                wanted.extend(
                    text.chars()
                        .filter(|c| !c.is_whitespace())
                        .map(|c| (c, marks)),
                );
                pieces.push(Piece::Text(look, text));
            }
            let markdown = markdown(&pieces);
            assert_eq!(seen(&markdown), wanted, "{pieces:?} became {markdown}");
            // Nor does Story Time take any of it for a note to self or a link.
            let kept = words::prose(&markdown);
            assert_eq!(kept.trim(), markdown.trim(), "from {pieces:?}");
        }
    }

    #[test]
    fn brings_notes_and_comments_with_the_words_they_belong_to() {
        let body = r#"<w:p><w:r><w:t>One</w:t></w:r><w:r><w:footnoteReference w:id="2"/></w:r><w:r><w:t>, two</w:t></w:r><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t>.</w:t></w:r></w:p>"#;
        let parts = [
            ("footnotes", r#"<w:footnote w:type="separator" w:id="0"><w:p/></w:footnote><w:footnote w:id="2"><w:p><w:r><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> A note.</w:t></w:r></w:p></w:footnote>"#.to_string()),
            ("comments", r#"<w:comment w:id="0" w:author="A. Reader"><w:p><w:r><w:t>Which</w:t></w:r></w:p><w:p><w:r><w:t>two?</w:t></w:r></w:p></w:comment>"#.to_string()),
        ];
        let document = parse(&docx_with(body, &parts), "test.docx").unwrap();
        let paragraph = paragraphs(&document)[0];
        assert_eq!(
            paragraph.markdown,
            "One[^1], two%% A. Reader: Which two? %%."
        );
        assert_eq!(paragraph.text, "One, two.");
        assert_eq!(paragraph.notes, [("1".to_string(), "A note.".to_string())]);
        assert_eq!(document.left.comments, 1);
        assert_eq!(words::prose(&paragraph.markdown).trim(), "One[^1], two.");
    }

    #[test]
    fn reads_tracked_changes_as_accepted() {
        let body = r#"<w:p><w:pPr><w:rPr><w:del w:id="3"/></w:rPr></w:pPr><w:r><w:t xml:space="preserve">Kept </w:t></w:r><w:del w:id="1"><w:r><w:delText>cut </w:delText></w:r></w:del><w:ins w:id="2"><w:r><w:t xml:space="preserve">added </w:t></w:r></w:ins></w:p><w:p><w:r><w:t>and joined.</w:t></w:r></w:p>"#;
        let document = read(body);
        assert_eq!(paragraphs(&document).len(), 1);
        assert_eq!(paragraphs(&document)[0].markdown, "Kept added and joined.");
        assert_eq!(document.left.deletions, 1);
    }

    #[test]
    fn knows_what_each_paragraph_is() {
        let item = |list: &str, text: &str| {
            para(text).replace("<w:p>", &format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="{list}"/></w:numPr></w:pPr>"#))
        };
        let body = [
            heading("Kapitel", "Alpha"),
            heading("TOC1", "Alpha 3"),
            heading("Quote", "Quoted."),
            item("1", "First"),
            item("1", "Second"),
            item("2", "Bullet"),
            item("0", "In no list"),
            r#"<w:p><w:r><w:t>Before</w:t><w:br w:type="page"/><w:t>After</w:t></w:r></w:p>"#.to_string(),
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#.to_string(),
            r#"<w:p><w:r><mc:AlternateContent><mc:Choice><w:drawing><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></w:drawing></mc:Choice><mc:Fallback><w:pict><w:txbxContent><w:p><w:r><w:t>Boxed</w:t></w:r></w:p></w:txbxContent></w:pict></mc:Fallback></mc:AlternateContent></w:r><w:r><w:drawing><a:blip/></w:drawing></w:r><w:r><w:t>Anchor</w:t></w:r></w:p>"#.to_string(),
        ].concat();
        let numbering = r#"<w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>"#;
        let document = parse(
            &docx_with(&body, &[("numbering", numbering.to_string())]),
            "test.docx",
        )
        .unwrap();
        let read: Vec<(Style, &str)> = paragraphs(&document)
            .iter()
            .map(|p| (p.style, p.markdown.as_str()))
            .collect();
        let item = |number| Style::Item { level: 0, number };
        assert_eq!(
            read,
            [
                (Style::Heading(1), "Alpha"),
                (Style::Quote, "Quoted."),
                (item(Some(1)), "First"),
                (item(Some(2)), "Second"),
                (item(None), "Bullet"),
                (Style::Plain, "In no list"),
                (Style::Plain, "Before"),
                (Style::Plain, "After"),
                (Style::Plain, "Cell"),
                (Style::Plain, "Anchor"),
                (Style::Plain, "Boxed"),
            ]
        );
        assert_eq!(
            document
                .blocks
                .iter()
                .filter(|block| **block == Block::PageBreak)
                .count(),
            1
        );
        let left = Left {
            pictures: 1,
            tables: 1,
            text_boxes: 1,
            ..Left::default()
        };
        assert_eq!(document.left, left);
    }

    #[test]
    fn a_line_drawn_across_the_page_is_kept() {
        let bordered = |sides: &str, text: &str| {
            let borders = sides
                .split(' ')
                .map(|side| format!(r#"<w:{side} w:val="single"/>"#));
            let borders: String = borders.collect();
            para(text).replace(
                "<w:p>",
                &format!("<w:p><w:pPr><w:pBdr>{borders}</w:pBdr></w:pPr>"),
            )
        };
        let body = [
            para("One."),
            bordered("bottom", ""),
            para("Plain."),
            // Word draws one line under these two.
            bordered("bottom", "Two."),
            bordered("bottom", "Three."),
            bordered("top left bottom right", "Boxed."),
            r#"<w:p><w:r><w:pict><w:rect w:hr="t"/></w:pict></w:r></w:p>"#.to_string(),
        ];
        let document = read(&body.concat());
        let read = paragraphs(&document).into_iter();
        let read: Vec<&str> = read
            .map(|p| if p.ruled { "---" } else { &p.markdown })
            .collect();
        assert_eq!(
            read,
            [
                "One.", "---", "Plain.", "Two.", "Three.", "---", "Boxed.", "---"
            ]
        );
    }

    #[test]
    fn says_what_is_wrong_with_a_file_it_cannot_read() {
        let error = |bytes: &[u8]| parse(bytes, "sample.doc").unwrap_err().to_string();
        assert!(
            error(b"\xD0\xCF\x11\xE0 and so on")
                .contains("has a password, or is in Word's older format")
        );
        assert!(error(b"Just text.").starts_with("sample.doc isn't a Word document (.docx)"));
        let mut other = ZipWriter::new(Cursor::new(Vec::new()));
        other
            .start_file("mimetype", SimpleFileOptions::default())
            .unwrap();
        assert!(error(&other.finish().unwrap().into_inner()).contains("isn't a Word document"));
    }
}
