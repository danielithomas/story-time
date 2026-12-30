//! Writing Word documents, with nothing else installed: Markdown to Word's paragraphs, and the
//! package around them. What the document looks like is its caller's to say (`submission.rs`):
//! this names the styles it uses in [`style`], and the caller defines them.
//!
//! It shows a scene as the writer saw it. A line break inside a quote or a list stays a line
//! break, `***` (or `---`, or a lone `#`) is a scene break, and footnotes are Word's own. Straight
//! quotes, `--` and `...` become the characters a typesetter would use. What Word has no use for,
//! such as HTML tags it can't follow, is left out, but never the words inside. (A footnote nothing
//! marks has nowhere to go, and is left out too.)

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

/// The IDs of the styles a document's paragraphs and characters go by.
pub mod style {
    pub const BODY: &str = "BodyText";
    pub const QUOTE: &str = "BlockText";
    pub const LIST: &str = "ListParagraph";
    /// A heading the writer put inside a scene.
    pub const SUBHEADING: &str = "Heading3";
    pub const SCENE_BREAK: &str = "SceneBreak";
    pub const FOOTNOTE: &str = "FootnoteText";
    /// A character style: the raised number.
    pub const FOOTNOTE_MARK: &str = "FootnoteReference";
}

const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PARTS: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";

/// Half an inch in twentieths of a point: how far each level of a list is set in.
const STEP: usize = 720;
/// Word's lists go nine levels deep.
const DEEPEST: usize = 9;
/// Word keeps the first two footnotes for the lines it draws above them.
const FIRST_FOOTNOTE: usize = 2;
/// The bulleted list; numbered ones, which each count for themselves, follow it.
const BULLETS: usize = 1;

/// Text as it can stand in the document's XML. Control characters, which can come in with pasted
/// text, are left out: Word refuses to open a file that has any.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if c.is_control() || matches!(c, '\u{fffe}' | '\u{ffff}') => {}
            c => out.push(c),
        }
    }
    out
}

/// How a stretch of text looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Look {
    bold: bool,
    italic: bool,
    struck: bool,
    underlined: bool,
    raised: bool,
    lowered: bool,
    code: bool,
}

impl Look {
    fn properties(self) -> String {
        let mut out = String::new();
        // In the order Word's schema asks for.
        for (on, property) in [
            (
                self.code,
                r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New"/>"#,
            ),
            (self.bold, "<w:b/>"),
            (self.italic, "<w:i/>"),
            (self.struck, "<w:strike/>"),
            (self.underlined, r#"<w:u w:val="single"/>"#),
            (self.raised, r#"<w:vertAlign w:val="superscript"/>"#),
            (
                self.lowered && !self.raised,
                r#"<w:vertAlign w:val="subscript"/>"#,
            ),
        ] {
            if on {
                out.push_str(property);
            }
        }
        if out.is_empty() {
            out
        } else {
            format!("<w:rPr>{out}</w:rPr>")
        }
    }

    /// Follows an HTML tag that changes how text looks; any other is ignored.
    fn follow(&mut self, tag: &str) {
        let on = !tag.starts_with("</");
        let name = tag
            .trim_start_matches(['<', '/'])
            .split(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match name.as_str() {
            "b" | "strong" => self.bold = on,
            "i" | "em" => self.italic = on,
            "s" | "del" | "strike" => self.struck = on,
            "u" | "ins" => self.underlined = on,
            "sup" => self.raised = on,
            "sub" => self.lowered = on,
            _ => {}
        }
    }
}

/// Part of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    /// Text of one look. A line break in it is `\n`.
    Text(Look, String),
    /// A footnote's mark, by its label.
    Mark(String),
}

/// Straight quotes, hyphens and full stops as the characters a typesetter would use, going by
/// what's on either side of them, whatever the look. A quote that's never closed, as when one
/// speech runs over several paragraphs, still opens.
fn typeset(pieces: &mut [Piece]) {
    let text: Vec<char> = pieces
        .iter()
        .flat_map(|piece| {
            match piece {
                Piece::Text(_, text) => text.as_str(),
                Piece::Mark(_) => "",
            }
            .chars()
        })
        .collect();
    let mut at = 0;
    // The last character set, so that a quote inside a quote sees which way the outer one went.
    let mut before: Option<char> = None;
    for piece in pieces {
        let Piece::Text(look, own) = piece else {
            continue;
        };
        let end = at + own.chars().count();
        let mut set = String::with_capacity(own.len());
        while at < end {
            let c = text[at];
            let run = text[at..end].iter().take_while(|&&next| next == c).count();
            let (typeset, length) = match c {
                _ if look.code => (c, 1),
                '"' if opens(before, text.get(at + 1)) => ('“', 1),
                '"' => ('”', 1),
                '\'' if opens(before, text.get(at + 1)) && !is_elision(&text[at + 1..]) => ('‘', 1),
                '\'' => ('’', 1),
                '-' if run == 3 => ('—', 3),
                // As Word has it: joining two words it's a long dash, and between spaces a short one.
                '-' if run == 2 => {
                    let spaced = before.is_none_or(char::is_whitespace)
                        && text.get(at + 2).is_none_or(|next| next.is_whitespace());
                    (if spaced { '–' } else { '—' }, 2)
                }
                '-' if run > 3 => {
                    // A line of them is a line of them.
                    set.extend(std::iter::repeat_n('-', run));
                    before = Some('-');
                    at += run;
                    continue;
                }
                '.' if run >= 3 => ('…', 3),
                _ => (c, 1),
            };
            set.push(typeset);
            before = Some(typeset);
            at += length;
        }
        *own = set;
    }
}

/// Whether a quote between these characters opens rather than closes.
fn opens(before: Option<char>, after: Option<&char>) -> bool {
    let Some(before) = before else { return true };
    let starts = before.is_whitespace() || "([{“‘—–-/".contains(before);
    starts && after.is_some_and(|after| !after.is_whitespace())
}

/// Whether the text after an apostrophe is a word that has lost its beginning ('em, 'tis, '90s),
/// not one being quoted.
fn is_elision(after: &[char]) -> bool {
    let word: String = after.iter().take_while(|c| c.is_alphanumeric()).collect();
    if after.get(word.chars().count()) == Some(&'\'') && word != "n" {
        return false;
    }
    let decade = word.strip_suffix('s').unwrap_or(&word);
    if decade.len() == 2 && decade.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    // With a capital, 'Cause is as likely to be the start of a speech in single quotes.
    matches!(word.as_str(), "cause" | "cos" | "n" | "round")
        || matches!(
            word.to_lowercase().as_str(),
            "em" | "tis" | "twas" | "twere" | "twould" | "til" | "bout" | "neath" | "nother"
        )
}

/// The text a Word document is made of, added to from the top down.
#[derive(Debug, Default)]
pub struct Body {
    xml: String,
    footnotes: Vec<String>,
    /// The number each numbered list starts from.
    lists: Vec<u64>,
}

/// A whole tag. A stray `<`, with a `>` somewhere after it, isn't one.
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^<>]*>").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^<br\s*/?>$").unwrap());

impl Body {
    /// Adds paragraphs that are already Word's.
    pub fn raw(&mut self, xml: &str) {
        self.xml.push_str(xml);
    }

    /// Adds a one-line paragraph of plain text, such as a title.
    pub fn line(&mut self, style: &str, text: &str) {
        let mut pieces = [Piece::Text(Look::default(), text.trim().to_string())];
        typeset(&mut pieces);
        self.raw(&paragraph(style, "", &runs(&pieces)));
    }

    /// Adds a one-line paragraph written in Markdown, such as a chapter's title.
    pub fn heading(&mut self, style: &'static str, text: &str) {
        self.convert(&format!("# {}", text.trim()), style);
    }

    pub fn scene_break(&mut self) {
        self.raw(&scene_break());
    }

    /// Adds a scene's Markdown. Its footnotes are its own: two scenes can each have a `[^1]`.
    pub fn markdown(&mut self, text: &str) {
        self.convert(&name_inline_footnotes(text), style::SUBHEADING);
    }

    fn convert(&mut self, text: &str, heading: &'static str) {
        let mut writer = Writer {
            heading,
            lists: std::mem::take(&mut self.lists),
            ..Writer::default()
        };
        writer.read(&text.replace(MARK, ""));
        self.lists = writer.lists;
        // Each mark gets a footnote, even when two share a label: Word's belong to one mark.
        let mut xml = writer.xml.as_str();
        while let Some((before, rest)) = xml.split_once(MARK) {
            let (label, after) = rest.split_once(MARK).unwrap_or((rest, ""));
            self.xml.push_str(before);
            if let Some(note) = writer.notes.get(label) {
                let id = FIRST_FOOTNOTE + self.footnotes.len();
                self.footnotes.push(note.clone());
                self.xml.push_str(&format!(
                    r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
                    style::FOOTNOTE_MARK
                ));
            }
            xml = after;
        }
        self.xml.push_str(xml);
    }
}

/// Stands either side of a footnote's label until its number is known. No text has one of its own:
/// [`Body::convert`] takes them out.
const MARK: char = '\u{1}';

fn scene_break() -> String {
    paragraph(style::SCENE_BREAK, "", "<w:r><w:t>#</w:t></w:r>")
}

fn paragraph(style: &str, properties: &str, runs: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{properties}</w:pPr>{runs}</w:p>"#)
}

fn runs(pieces: &[Piece]) -> String {
    let mut out = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(look, text) => {
                out.push_str("<w:r>");
                out.push_str(&look.properties());
                for (i, line) in text.split('\n').enumerate() {
                    if i > 0 {
                        out.push_str("<w:br/>");
                    }
                    for (i, stretch) in line.split('\t').enumerate() {
                        if i > 0 {
                            out.push_str("<w:tab/>");
                        }
                        if !stretch.is_empty() {
                            out.push_str(&format!(
                                r#"<w:t xml:space="preserve">{}</w:t>"#,
                                escape(stretch)
                            ));
                        }
                    }
                }
                out.push_str("</w:r>");
            }
            Piece::Mark(label) => out.push_str(&format!("{MARK}{label}{MARK}")),
        }
    }
    out
}

/// A list the text is in.
struct List {
    number: usize,
    /// Whether its current item still needs its bullet or number.
    fresh: bool,
}

/// Turns one scene's Markdown into paragraphs.
#[derive(Default)]
struct Writer {
    xml: String,
    heading: &'static str,
    look: Look,
    pieces: Vec<Piece>,
    quotes: usize,
    open: Vec<List>,
    lists: Vec<u64>,
    in_heading: bool,
    in_image: usize,
    html: String,
    /// The text around each footnote being read, and the footnote's label.
    outside: Vec<(String, String)>,
    notes: HashMap<String, String>,
}

impl Writer {
    fn read(&mut self, text: &str) {
        let options = Options::ENABLE_TABLES
            | Options::ENABLE_FOOTNOTES
            | Options::ENABLE_STRIKETHROUGH
            | Options::ENABLE_TASKLISTS;
        for event in Parser::new_ext(text, options) {
            match event {
                Event::Start(tag) => self.start(tag),
                Event::End(tag) => self.end(tag),
                Event::Text(text) => self.text(&text),
                Event::Code(text) => {
                    self.look.code = true;
                    self.text(&text);
                    self.look.code = false;
                }
                Event::InlineMath(text) | Event::DisplayMath(text) => self.text(&text),
                Event::Html(html) => self.html.push_str(&html),
                Event::InlineHtml(tag) if BREAK.is_match(&tag) => self.text("\n"),
                Event::InlineHtml(tag) => self.look.follow(&tag),
                Event::SoftBreak | Event::HardBreak => self.text("\n"),
                Event::Rule => {
                    self.flush();
                    self.xml.push_str(&scene_break());
                }
                Event::TaskListMarker(done) => self.text(if done { "☒ " } else { "☐ " }),
                // Word has no footnotes to footnotes.
                Event::FootnoteReference(_) if !self.outside.is_empty() => {}
                Event::FootnoteReference(label) => self.pieces.push(Piece::Mark(label.to_string())),
            }
        }
        self.flush();
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Emphasis => self.look.italic = true,
            Tag::Strong => self.look.bold = true,
            Tag::Strikethrough => self.look.struck = true,
            Tag::Superscript => self.look.raised = true,
            Tag::Subscript => self.look.lowered = true,
            Tag::Image { .. } => self.in_image += 1,
            Tag::Link { .. } => {}
            Tag::Heading { .. } => {
                self.flush();
                self.in_heading = true;
            }
            Tag::BlockQuote(_) => {
                self.flush();
                self.quotes += 1;
            }
            Tag::List(first) => {
                self.flush();
                let number = match first {
                    Some(first) => {
                        self.lists.push(first);
                        BULLETS + self.lists.len()
                    }
                    None => BULLETS,
                };
                self.open.push(List {
                    number,
                    fresh: false,
                });
            }
            Tag::Item => {
                self.flush();
                if let Some(list) = self.open.last_mut() {
                    list.fresh = true;
                }
            }
            Tag::FootnoteDefinition(label) => {
                self.flush();
                let around = std::mem::take(&mut self.xml);
                self.outside.push((around, label.to_string()));
            }
            Tag::Table(columns) => {
                self.flush();
                // Two tables with nothing between them would be one.
                if self.xml.ends_with("</w:tbl>") {
                    self.xml.push_str(&paragraph(style::BODY, "", ""));
                }
                self.xml.push_str(TABLE);
                self.xml.push_str("<w:tblGrid>");
                self.xml.push_str(&"<w:gridCol/>".repeat(columns.len()));
                self.xml.push_str("</w:tblGrid>");
            }
            Tag::TableHead | Tag::TableRow => self.xml.push_str("<w:tr>"),
            _ => self.flush(),
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Emphasis => self.look.italic = false,
            TagEnd::Strong => self.look.bold = false,
            TagEnd::Strikethrough => self.look.struck = false,
            TagEnd::Superscript => self.look.raised = false,
            TagEnd::Subscript => self.look.lowered = false,
            TagEnd::Image => self.in_image -= 1,
            TagEnd::Link => {}
            TagEnd::Heading(_) => {
                // A lone # is how a manuscript marks a scene break.
                if self.pieces.is_empty() {
                    self.xml.push_str(&scene_break());
                }
                self.flush();
                self.in_heading = false;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                self.quotes -= 1;
            }
            TagEnd::List(_) => {
                self.flush();
                self.open.pop();
            }
            TagEnd::FootnoteDefinition => {
                self.flush();
                if let Some((around, label)) = self.outside.pop() {
                    let note = std::mem::replace(&mut self.xml, around);
                    self.notes.entry(label).or_insert(note);
                }
            }
            TagEnd::HtmlBlock => self.html_block(),
            TagEnd::Table => self.xml.push_str("</w:tbl>"),
            TagEnd::TableHead | TagEnd::TableRow => self.xml.push_str("</w:tr>"),
            TagEnd::TableCell => {
                let runs = self.take_runs();
                self.xml.push_str(&format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr>{}</w:tc>"#,
                    paragraph(style::LIST, "", &runs)
                ));
            }
            _ => self.flush(),
        }
    }

    fn text(&mut self, text: &str) {
        if self.in_image > 0 {
            return;
        }
        // Word's own line break, and Unicode's, come in with pasted text.
        let text = text.replace(['\u{b}', '\u{2028}'], "\n");
        match self.pieces.last_mut() {
            Some(Piece::Text(look, last)) if *look == self.look => last.push_str(&text),
            _ => self.pieces.push(Piece::Text(self.look, text)),
        }
    }

    /// The words inside a block of HTML, read as Markdown again without the tags.
    fn html_block(&mut self) {
        let html = std::mem::take(&mut self.html);
        let words = TAG.replace_all(&html, "");
        if words == html {
            self.text(html.trim());
            self.flush();
        } else if !words.trim().is_empty() {
            self.read(&words);
        }
    }

    fn take_runs(&mut self) -> String {
        let mut pieces = std::mem::take(&mut self.pieces);
        // Nothing to see at the end of a paragraph, such as the last line break of a code block.
        if let Some(Piece::Text(_, last)) = pieces.last_mut() {
            last.truncate(last.trim_end_matches([' ', '\t', '\n']).len());
        }
        typeset(&mut pieces);
        // An HTML tag left open changes nothing past its own paragraph.
        self.look = Look::default();
        runs(&pieces)
    }

    /// Ends the paragraph being read, if there is one, and adds it in the style of where it is.
    fn flush(&mut self) {
        if self.pieces.is_empty() {
            return;
        }
        let mut runs = self.take_runs();
        let depth = self.open.len().min(DEEPEST);
        let xml = if !self.outside.is_empty() {
            // The footnote's own number comes first.
            if self.xml.is_empty() {
                runs.insert_str(
                    0,
                    &format!(
                        r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
                        style::FOOTNOTE_MARK
                    ),
                );
            }
            paragraph(style::FOOTNOTE, "", &runs)
        } else if self.in_heading {
            paragraph(self.heading, "", &runs)
        } else if let Some(list) = self.open.last_mut() {
            let properties = if std::mem::take(&mut list.fresh) {
                format!(
                    r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
                    depth - 1,
                    list.number
                )
            } else {
                format!(r#"<w:ind w:left="{}"/>"#, depth * STEP)
            };
            paragraph(style::LIST, &properties, &runs)
        } else if self.quotes > 0 {
            paragraph(style::QUOTE, "", &runs)
        } else {
            paragraph(style::BODY, "", &runs)
        };
        self.xml.push_str(&xml);
    }
}

const TABLE: &str = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders><w:tblCellMar><w:left w:w="115" w:type="dxa"/><w:right w:w="115" w:type="dxa"/></w:tblCellMar></w:tblPr>"#;

/// Obsidian's footnotes written where they're marked, `^[like this]`, as footnotes with a label.
fn name_inline_footnotes(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut notes = String::new();
    let mut count = 0;
    let mut rest = text;
    while let Some(start) = rest.find("^[") {
        let inside = &rest[start + 2..];
        let mut depth = 1;
        let end = inside
            .char_indices()
            .take_while(|&(_, c)| c != '\n')
            .find(|&(_, c)| {
                match c {
                    '[' => depth += 1,
                    ']' => depth -= 1,
                    _ => {}
                }
                depth == 0
            })
            .map(|(i, _)| i);
        match end {
            Some(end) if !inside[..end].trim().is_empty() && !rest[..start].ends_with('\\') => {
                count += 1;
                out.push_str(&rest[..start]);
                out.push_str(&format!("[^inline {count}]").replace(' ', "-"));
                notes.push_str(&format!("\n\n[^inline-{count}]: {}", inside[..end].trim()));
                rest = &inside[end + 1..];
            }
            _ => {
                out.push_str(&rest[..start + 2]);
                rest = inside;
            }
        }
    }
    out.push_str(rest);
    out.push_str(&notes);
    out
}

/// What a document has besides its text.
pub struct Package<'a> {
    pub title: &'a str,
    pub author: Option<&'a str>,
    /// Word's `<w:style>`s and `<w:docDefaults>`, for each style the text goes by.
    pub styles: &'a str,
    /// The paragraphs of the header on every page but the first.
    pub header: &'a str,
    /// The paper's width and height, and the margin all round, in twentieths of a point.
    pub paper: (u32, u32),
    pub margin: u32,
    pub made: DateTime<Utc>,
}

impl Package<'_> {
    /// The document, as the bytes of a `.docx` file.
    pub fn write(&self, body: &Body) -> Result<Vec<u8>> {
        let has_notes = !body.footnotes.is_empty();
        let mut parts = vec![
            (
                "word/document.xml",
                "document.main",
                self.document(&body.xml),
            ),
            (
                "word/styles.xml",
                "styles",
                format!(
                    "{DECLARATION}<w:styles {NAMESPACES}>{}</w:styles>",
                    self.styles
                ),
            ),
            ("word/settings.xml", "settings", settings(has_notes)),
            (
                "word/header1.xml",
                "header",
                format!("{DECLARATION}<w:hdr {NAMESPACES}>{}</w:hdr>", self.header),
            ),
            ("word/numbering.xml", "numbering", numbering(&body.lists)),
        ];
        if has_notes {
            parts.push((
                "word/footnotes.xml",
                "footnotes",
                footnotes(&body.footnotes),
            ));
        }

        let mut types = format!(
            r#"{DECLARATION}<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/docProps/core.xml" ContentType="application/vnd.openxmlformats-package.core-properties+xml"/>"#
        );
        let mut links = format!(
            r#"{DECLARATION}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#
        );
        for (name, kind, _) in &parts {
            types.push_str(&format!(
                r#"<Override PartName="/{name}" ContentType="{PARTS}.{kind}+xml"/>"#
            ));
            if *kind != "document.main" {
                let file = name.trim_start_matches("word/");
                links.push_str(&format!(
                    r#"<Relationship Id="{kind}" Type="{RELATIONSHIPS}/{kind}" Target="{file}"/>"#
                ));
            }
        }
        types.push_str("</Types>");
        links.push_str("</Relationships>");
        let root = format!(
            r#"{DECLARATION}<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="document" Type="{RELATIONSHIPS}/officeDocument" Target="word/document.xml"/><Relationship Id="properties" Type="http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties" Target="docProps/core.xml"/></Relationships>"#
        );

        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut add = |name: &str, text: &str| -> Result<()> {
            zip.start_file(name, SimpleFileOptions::default())?;
            Ok(zip.write_all(text.as_bytes())?)
        };
        add("[Content_Types].xml", &types)?;
        add("_rels/.rels", &root)?;
        add("docProps/core.xml", &self.properties())?;
        add("word/_rels/document.xml.rels", &links)?;
        for (name, _, text) in &parts {
            add(name, text)?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn document(&self, text: &str) -> String {
        let (width, height) = self.paper;
        let margin = self.margin;
        // A document can't end with a table.
        let end = if text.ends_with("</w:tbl>") {
            "<w:p/>"
        } else {
            ""
        };
        format!(
            r#"{DECLARATION}<w:document {NAMESPACES}><w:body>{text}{end}<w:sectPr><w:headerReference w:type="default" r:id="header"/><w:pgSz w:w="{width}" w:h="{height}"/><w:pgMar w:top="{margin}" w:right="{margin}" w:bottom="{margin}" w:left="{margin}" w:header="720" w:footer="720" w:gutter="0"/><w:titlePg/></w:sectPr></w:body></w:document>"#
        )
    }

    fn properties(&self) -> String {
        let made = self.made.to_rfc3339_opts(SecondsFormat::Secs, true);
        let author = self.author.map_or(String::new(), |author| {
            format!("<dc:creator>{}</dc:creator>", escape(author))
        });
        format!(
            r#"{DECLARATION}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title>{author}<dcterms:created xsi:type="dcterms:W3CDTF">{made}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{made}</dcterms:modified></cp:coreProperties>"#,
            escape(self.title)
        )
    }
}

/// Settings: Word's current layout rules, without which it opens the file in "compatibility mode".
fn settings(has_notes: bool) -> String {
    let notes = if has_notes {
        r#"<w:footnotePr><w:footnote w:id="0"/><w:footnote w:id="1"/></w:footnotePr>"#
    } else {
        ""
    };
    format!(
        r#"{DECLARATION}<w:settings {NAMESPACES}><w:defaultTabStop w:val="{STEP}"/>{notes}<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="15"/></w:compat></w:settings>"#
    )
}

fn footnotes(notes: &[String]) -> String {
    let mut out = format!(
        r#"{DECLARATION}<w:footnotes {NAMESPACES}><w:footnote w:type="separator" w:id="0"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="1"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote>"#
    );
    for (i, note) in notes.iter().enumerate() {
        let id = FIRST_FOOTNOTE + i;
        out.push_str(&format!(r#"<w:footnote w:id="{id}">{note}</w:footnote>"#));
    }
    out.push_str("</w:footnotes>");
    out
}

/// The document's lists: one of bullets, and a numbered one for each in the text, starting from
/// the number it was given.
fn numbering(lists: &[u64]) -> String {
    let levels = |format: &str, text: fn(usize) -> String| -> String {
        (0..DEEPEST)
            .map(|level| {
                format!(
                    r#"<w:lvl w:ilvl="{level}"><w:start w:val="1"/><w:numFmt w:val="{format}"/><w:lvlText w:val="{}"/><w:lvlJc w:val="left"/><w:pPr><w:ind w:left="{}" w:hanging="360"/></w:pPr></w:lvl>"#,
                    text(level),
                    (level + 1) * STEP
                )
            })
            .collect()
    };
    let mut out = format!(
        r#"{DECLARATION}<w:numbering {NAMESPACES}><w:abstractNum w:abstractNumId="0"><w:multiLevelType w:val="hybridMultilevel"/>{}</w:abstractNum><w:abstractNum w:abstractNumId="1"><w:multiLevelType w:val="hybridMultilevel"/>{}</w:abstractNum><w:num w:numId="{BULLETS}"><w:abstractNumId w:val="0"/></w:num>"#,
        levels("bullet", |_| "•".into()),
        levels("decimal", |level| format!("%{}.", level + 1)),
    );
    for (i, first) in lists.iter().enumerate() {
        let starts: String = (0..DEEPEST)
            .map(|level| {
                format!(
                    r#"<w:lvlOverride w:ilvl="{level}"><w:startOverride w:val="{first}"/></w:lvlOverride>"#
                )
            })
            .collect();
        out.push_str(&format!(
            r#"<w:num w:numId="{}"><w:abstractNumId w:val="1"/>{starts}</w:num>"#,
            BULLETS + 1 + i
        ));
    }
    out.push_str("</w:numbering>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paragraphs of a scene's Markdown, as `Style: text`, with what isn't text in brackets.
    fn read(text: &str) -> Vec<String> {
        let mut body = Body::default();
        body.markdown(text);
        paragraphs(&body.xml)
    }

    fn paragraphs(xml: &str) -> Vec<String> {
        let tag = Regex::new(r"<[^>]*>").unwrap();
        xml.split("<w:p>")
            .skip(1)
            .map(|p| {
                let style = p
                    .split_once("<w:pStyle w:val=\"")
                    .and_then(|(_, rest)| rest.split_once('"'))
                    .map_or("", |(style, _)| style);
                let p = p
                    .replace("<w:br/>", "[br]")
                    .replace("<w:tab/>", "[tab]")
                    .replace("<w:b/>", "[b]")
                    .replace("<w:i/>", "[i]")
                    .replace("<w:strike/>", "[s]")
                    .replace("<w:u w:val=\"single\"/>", "[u]")
                    .replace("<w:footnoteReference ", "[note]<");
                let text = tag.replace_all(&p, "").replace("&quot;", "\"");
                format!("{style}: {text}")
            })
            .collect()
    }

    fn set(text: &str) -> String {
        let mut pieces = [Piece::Text(Look::default(), text.into())];
        typeset(&mut pieces);
        match pieces {
            [Piece::Text(_, text)] => text,
            _ => unreachable!(),
        }
    }

    #[test]
    fn reads_prose_as_its_writer_saw_it() {
        assert_eq!(
            read("She *ran*, **hard**, ~~away~~.\n\nThen <u>stopped</u>.<br>Here."),
            [
                "BodyText: She [i]ran, [b]hard, [s]away.",
                "BodyText: Then [u]stopped.[br]Here."
            ]
        );
        assert_eq!(
            read("> Roses are red,\n> violets are blue.\n\nShe folded it."),
            [
                "BlockText: Roses are red,[br]violets are blue.",
                "BodyText: She folded it."
            ]
        );
        assert_eq!(read("5 < 6 & <3"), ["BodyText: 5 &lt; 6 &amp; &lt;3"]);
        assert_eq!(
            read("It cost $5, then $6."),
            ["BodyText: It cost $5, then $6."]
        );
    }

    #[test]
    fn marks_scene_breaks_as_a_manuscript_does() {
        for mark in ["***", "* * *", "---", "#"] {
            assert_eq!(
                read(&format!("Before.\n\n{mark}\n\nAfter.")),
                ["BodyText: Before.", "SceneBreak: #", "BodyText: After."],
                "{mark}"
            );
        }
        assert_eq!(read("## The *Argo*"), ["Heading3: The [i]Argo"]);
    }

    #[test]
    fn sets_quotes_and_dashes() {
        for (typed, wanted) in [
            (
                r#""I can't," she said. "Not 'now.'""#,
                "“I can’t,” she said. “Not ‘now.’”",
            ),
            (
                r#""I thought--" He stopped. "--well.""#,
                "“I thought—” He stopped. “—well.”",
            ),
            (
                r#""Unclosed, as the speech goes on."#,
                "“Unclosed, as the speech goes on.",
            ),
            (
                "'Unclosed too, in single quotes.",
                "‘Unclosed too, in single quotes.",
            ),
            (
                "'No,' he said, 'the dogs' bowls.'",
                "‘No,’ he said, ‘the dogs’ bowls.’",
            ),
            (
                "Get 'em, 'tis the '90s: rock 'n' roll.",
                "Get ’em, ’tis the ’90s: rock ’n’ roll.",
            ),
            (
                "'Cause I said so,' but just 'cause.",
                "‘Cause I said so,’ but just ’cause.",
            ),
            (
                "1990 -- 1995, a well-known time---gone...",
                "1990 – 1995, a well-known time—gone…",
            ),
            ("(\"Quite.\")", "(“Quite.”)"),
        ] {
            assert_eq!(set(typed), wanted, "{typed}");
        }
        // Whichever side of the italics they fall.
        assert_eq!(
            read("\"*Run!*\" he said. *\"Now!\"* `\"x\"--`"),
            ["BodyText: “[i]Run!” he said. [i]“Now!” \"x\"--"]
        );
    }

    #[test]
    fn numbers_lists_from_where_they_start() {
        let mut body = Body::default();
        body.markdown("- Salt\n  - Coarse\n- Rope\n\n  More of it.\n\nThen:\n\n3. Go\n4. Stay");
        body.markdown("1. Again");
        assert_eq!(
            paragraphs(&body.xml),
            [
                "ListParagraph: Salt",
                "ListParagraph: Coarse",
                "ListParagraph: Rope",
                "ListParagraph: More of it.",
                "BodyText: Then:",
                "ListParagraph: Go",
                "ListParagraph: Stay",
                "ListParagraph: Again"
            ]
        );
        let numbered = |level: usize, list: usize| {
            body.xml
                .matches(&format!(
                    "<w:numPr><w:ilvl w:val=\"{level}\"/><w:numId w:val=\"{list}\"/></w:numPr>"
                ))
                .count()
        };
        assert_eq!(
            [
                numbered(0, 1),
                numbered(1, 1),
                numbered(0, 2),
                numbered(0, 3)
            ],
            [2, 1, 2, 1],
            "{}",
            body.xml
        );
        assert_eq!(body.lists, [3, 1]);
        assert!(numbering(&body.lists).contains("<w:startOverride w:val=\"3\"/>"));
    }

    #[test]
    fn keeps_each_scenes_footnotes_apart() {
        let mut body = Body::default();
        body.markdown("One.[^1] Two.^[Written *here*.]\n\n[^1]: The first.\n\nThree.");
        body.markdown("Four.[^1] Five.[^none]\n\n[^1]: Another scene's.\n\n[^2]: Never marked.");
        assert_eq!(
            paragraphs(&body.xml),
            [
                "BodyText: One.[note] Two.[note]",
                "BodyText: Three.",
                "BodyText: Four.[note] Five.[^none]"
            ]
        );
        let notes: Vec<_> = body.footnotes.iter().flat_map(|n| paragraphs(n)).collect();
        assert_eq!(
            notes,
            [
                "FootnoteText:  The first.",
                "FootnoteText:  Written [i]here.",
                "FootnoteText:  Another scene’s."
            ]
        );
        for id in 2..5 {
            assert!(
                body.xml
                    .contains(&format!("<w:footnoteReference w:id=\"{id}\"/>"))
            );
        }
        assert!(!body.xml.contains(MARK));
    }

    #[test]
    fn keeps_the_words_of_what_word_cant_show() {
        assert_eq!(
            read("<div align=\"center\">\n\nTHE END\n\n</div>\n\n<center>*Fin*</center>"),
            ["BodyText: THE END", "BodyText: [i]Fin"]
        );
        assert_eq!(
            read("| Name | HP |\n| --- | --- |\n| Mara | 12 |"),
            [
                "ListParagraph: Name",
                "ListParagraph: HP",
                "ListParagraph: Mara",
                "ListParagraph: 12"
            ]
        );
        assert_eq!(
            read("- [x] Pack\n- [ ] Leave"),
            ["ListParagraph: ☒ Pack", "ListParagraph: ☐ Leave"]
        );
        assert_eq!(
            read("<? Kept, and so is > this."),
            ["BodyText: &lt;? Kept, and so is &gt; this."]
        );
        // Control characters would stop Word opening the file at all.
        assert_eq!(read("A\u{7}b\u{b}c\u{1}d"), ["BodyText: Ab[br]cd"]);
    }
}
