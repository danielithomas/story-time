//! Reading Markdown as a printed page shows it, for the documents story-time makes itself: Word's
//! (`docx.rs`) and e-books (`epub.rs`). Both are made from what's read here, so they say the same.
//!
//! It reads a scene as the writer saw it. A line break inside a quote or a list stays a line
//! break, `***` (or `---`, or a lone `#`) is a scene break, and straight quotes, `--` and `...`
//! become the characters a typesetter would use. What a page has no use for, such as HTML tags it
//! can't follow, is left out, but never the words inside. (A footnote nothing marks has nowhere to
//! go, and is left out too.)

use std::collections::HashMap;
use std::sync::LazyLock;

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;

/// A stretch of Markdown, read.
#[derive(Debug, Default)]
pub struct Text {
    pub blocks: Vec<Block>,
    /// Its footnotes, by label.
    pub notes: HashMap<String, Vec<Block>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Piece>),
    /// A heading the writer put inside a scene.
    Heading(Vec<Piece>),
    SceneBreak,
    Quote(Vec<Block>),
    /// A list, and the number it starts from if it's numbered. An item can be empty.
    List(Option<u64>, Vec<Vec<Block>>),
    /// A table's rows of cells, headings first, and how many columns it has.
    Table(usize, Vec<Vec<Vec<Piece>>>),
}

/// Part of a paragraph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// Text of one look. A line break in it is `\n`.
    Text(Look, String),
    /// A footnote's mark, by its label. The label may have no footnote.
    Mark(String),
}

/// How a stretch of text looks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub bold: bool,
    pub italic: bool,
    pub struck: bool,
    pub underlined: bool,
    pub raised: bool,
    pub lowered: bool,
    pub code: bool,
}

impl Look {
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

/// Reads a scene. Its footnotes are its own: two scenes can each have a `[^1]`.
pub fn scene(text: &str) -> Text {
    let mut reader = Reader::default();
    reader.read(&name_inline_footnotes(text));
    reader.finish()
}

/// Reads one line of Markdown, such as a chapter's title.
pub fn heading(text: &str) -> Vec<Piece> {
    let mut reader = Reader::default();
    reader.read(&format!("# {}", text.trim()));
    let read = reader.finish().blocks.into_iter();
    read.filter_map(|block| match block {
        Block::Heading(pieces) => Some(pieces),
        _ => None,
    })
    .next()
    .unwrap_or_default()
}

/// Sets one line of plain text, such as a book's title.
pub fn line(text: &str) -> Vec<Piece> {
    let mut pieces = vec![Piece::Text(Look::default(), text.trim().to_string())];
    typeset(&mut pieces);
    pieces
}

/// The words alone.
pub fn plain(pieces: &[Piece]) -> String {
    pieces
        .iter()
        .map(|piece| match piece {
            Piece::Text(_, text) => text.replace('\n', " "),
            Piece::Mark(_) => String::new(),
        })
        .collect()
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

/// A whole tag. A stray `<`, with a `>` somewhere after it, isn't one.
static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"</?[A-Za-z][^<>]*>").unwrap());
static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^<br\s*/?>$").unwrap());

/// Turns Markdown into blocks.
struct Reader {
    /// The blocks read so far in everything that's open, such as a quote, outermost first.
    open: Vec<Vec<Block>>,
    /// The lists that are open: where each starts, and its items so far.
    lists: Vec<(Option<u64>, Vec<Vec<Block>>)>,
    /// The table that's open: how many columns it has, and its rows so far.
    table: (usize, Vec<Vec<Vec<Piece>>>),
    /// The labels of the footnotes that are open.
    labels: Vec<String>,
    notes: HashMap<String, Vec<Block>>,
    look: Look,
    pieces: Vec<Piece>,
    in_heading: bool,
    in_image: usize,
    html: String,
}

impl Default for Reader {
    fn default() -> Reader {
        Reader {
            open: vec![Vec::new()],
            lists: Vec::new(),
            table: Default::default(),
            labels: Vec::new(),
            notes: HashMap::new(),
            look: Look::default(),
            pieces: Vec::new(),
            in_heading: false,
            in_image: 0,
            html: String::new(),
        }
    }
}

impl Reader {
    fn finish(mut self) -> Text {
        Text {
            blocks: self.close(),
            notes: self.notes,
        }
    }

    fn add(&mut self, block: Block) {
        if let Some(blocks) = self.open.last_mut() {
            blocks.push(block);
        }
    }

    /// The blocks of the innermost thing that's open, which this ends.
    fn close(&mut self) -> Vec<Block> {
        self.open.pop().unwrap_or_default()
    }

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
                    self.add(Block::SceneBreak);
                }
                Event::TaskListMarker(done) => self.text(if done { "☒ " } else { "☐ " }),
                // There are no footnotes to footnotes.
                Event::FootnoteReference(_) if !self.labels.is_empty() => {}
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
            Tag::BlockQuote(_) | Tag::Item => {
                self.flush();
                self.open.push(Vec::new());
            }
            Tag::List(first) => {
                self.flush();
                self.lists.push((first, Vec::new()));
            }
            Tag::FootnoteDefinition(label) => {
                self.flush();
                self.open.push(Vec::new());
                self.labels.push(label.to_string());
            }
            Tag::Table(columns) => {
                self.flush();
                self.table = (columns.len(), Vec::new());
            }
            Tag::TableHead | Tag::TableRow => self.table.1.push(Vec::new()),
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
                    self.add(Block::SceneBreak);
                }
                self.flush();
                self.in_heading = false;
            }
            TagEnd::BlockQuote(_) => {
                self.flush();
                let quoted = self.close();
                self.add(Block::Quote(quoted));
            }
            TagEnd::Item => {
                self.flush();
                let item = self.close();
                if let Some((_, items)) = self.lists.last_mut() {
                    items.push(item);
                }
            }
            TagEnd::List(_) => {
                self.flush();
                if let Some((first, items)) = self.lists.pop() {
                    self.add(Block::List(first, items));
                }
            }
            TagEnd::FootnoteDefinition => {
                self.flush();
                let note = self.close();
                if let Some(label) = self.labels.pop() {
                    self.notes.entry(label).or_insert(note);
                }
            }
            TagEnd::HtmlBlock => self.html_block(),
            TagEnd::Table => {
                let (columns, rows) = std::mem::take(&mut self.table);
                self.add(Block::Table(columns, rows));
            }
            TagEnd::TableHead | TagEnd::TableRow => {}
            TagEnd::TableCell => {
                let cell = self.take_pieces();
                if let Some(row) = self.table.1.last_mut() {
                    row.push(cell);
                }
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

    fn take_pieces(&mut self) -> Vec<Piece> {
        let mut pieces = std::mem::take(&mut self.pieces);
        // Nothing to see at the end of a paragraph, such as the last line break of a code block.
        if let Some(Piece::Text(_, last)) = pieces.last_mut() {
            last.truncate(last.trim_end_matches([' ', '\t', '\n']).len());
        }
        typeset(&mut pieces);
        // An HTML tag left open changes nothing past its own paragraph.
        self.look = Look::default();
        pieces
    }

    /// Ends the paragraph being read, if there is one.
    fn flush(&mut self) {
        if self.pieces.is_empty() {
            return;
        }
        let pieces = self.take_pieces();
        self.add(if self.in_heading {
            Block::Heading(pieces)
        } else {
            Block::Paragraph(pieces)
        });
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    fn set(text: &str) -> String {
        plain(&line(text))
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
    }

    #[test]
    fn reads_what_stands_in_what() {
        let text = |text: &str| Block::Paragraph(line(text));
        let read = scene(
            "> Quoted.\n>\n> 3. Third\n>    - Within\n> 4.\n\n#\n\n| a | b |\n| - | - |\n| c |\n\nNoted.[^1]\n\n[^1]: Below.\n\n    Twice.",
        );
        assert_eq!(
            read.blocks,
            [
                Block::Quote(vec![
                    text("Quoted."),
                    Block::List(
                        Some(3),
                        vec![
                            vec![text("Third"), Block::List(None, vec![vec![text("Within")]])],
                            vec![]
                        ]
                    )
                ]),
                Block::SceneBreak,
                Block::Table(2, vec![vec![line("a"), line("b")], vec![line("c"), vec![]]]),
                Block::Paragraph(vec![
                    Piece::Text(Look::default(), "Noted.".into()),
                    Piece::Mark("1".into())
                ]),
            ]
        );
        assert_eq!(read.notes["1"], [text("Below."), text("Twice.")]);
        assert_eq!(plain(&heading(" The *\"Argo\"* ")), "The “Argo”");
    }
}
