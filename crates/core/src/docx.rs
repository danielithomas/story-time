//! Writing Word documents, with nothing else installed: Markdown, as `typeset.rs` reads it, to
//! Word's paragraphs, and the package around them. What the document looks like is its caller's to
//! say (`submission.rs`): this names the styles it uses in [`style`], and the caller defines them.

use std::collections::HashMap;
use std::io::{Cursor, Write};

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use zip::ZipWriter;
use zip::write::SimpleFileOptions;

use crate::text::xml_escape;
use crate::typeset::{self, Block, Look, Piece};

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

/// The text a Word document is made of, added to from the top down.
#[derive(Debug, Default)]
pub struct Body {
    xml: String,
    footnotes: Vec<String>,
    /// The number each numbered list starts from.
    lists: Vec<u64>,
}

impl Body {
    /// Adds paragraphs that are already Word's.
    pub fn raw(&mut self, xml: &str) {
        self.xml.push_str(xml);
    }

    /// Adds a one-line paragraph of plain text, such as a title.
    pub fn line(&mut self, style: &str, text: &str) {
        let runs = self.runs(&typeset::line(text), &HashMap::new());
        self.raw(&paragraph(style, "", &runs));
    }

    /// Adds a one-line paragraph written in Markdown, such as a chapter's title.
    pub fn heading(&mut self, style: &str, text: &str) {
        let runs = self.runs(&typeset::heading(text), &HashMap::new());
        self.raw(&paragraph(style, "", &runs));
    }

    pub fn scene_break(&mut self) {
        self.raw(&scene_break());
    }

    /// Adds a scene's Markdown.
    pub fn markdown(&mut self, text: &str) {
        let scene = typeset::scene(text);
        self.add(&scene.blocks, &scene.notes, Place::default(), &mut false);
    }

    /// Adds `blocks`. In a list, `fresh` is whether the item still needs its bullet or number.
    fn add(&mut self, blocks: &[Block], notes: &Notes, place: Place, fresh: &mut bool) {
        for block in blocks {
            match block {
                Block::Paragraph(pieces) => {
                    let runs = self.runs(pieces, notes);
                    let paragraph = self.paragraph(&runs, place, fresh);
                    self.raw(&paragraph);
                }
                Block::Heading(pieces) => {
                    let runs = self.runs(pieces, notes);
                    let paragraph = if place.in_note {
                        self.paragraph(&runs, place, fresh)
                    } else {
                        paragraph(style::SUBHEADING, "", &runs)
                    };
                    self.raw(&paragraph);
                }
                Block::SceneBreak => self.scene_break(),
                Block::Quote(quoted) => {
                    let place = Place {
                        quoted: true,
                        ..place
                    };
                    self.add(quoted, notes, place, fresh);
                }
                Block::List(first, items) => {
                    let list = match first {
                        Some(first) => {
                            self.lists.push(*first);
                            BULLETS + self.lists.len()
                        }
                        None => BULLETS,
                    };
                    let place = Place {
                        depth: place.depth + 1,
                        list,
                        ..place
                    };
                    for item in items {
                        self.add(item, notes, place, &mut true);
                    }
                }
                Block::Table(columns, rows) => self.table(*columns, rows, notes),
            }
        }
    }

    /// A paragraph in the style of where it is.
    fn paragraph(&self, runs: &str, place: Place, fresh: &mut bool) -> String {
        if place.in_note {
            // The footnote's own number comes first.
            let number = if self.xml.is_empty() {
                format!(
                    r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteRef/></w:r><w:r><w:t xml:space="preserve"> </w:t></w:r>"#,
                    style::FOOTNOTE_MARK
                )
            } else {
                String::new()
            };
            paragraph(style::FOOTNOTE, "", &format!("{number}{runs}"))
        } else if place.depth > 0 {
            let depth = place.depth.min(DEEPEST);
            let properties = if std::mem::take(fresh) {
                format!(
                    r#"<w:numPr><w:ilvl w:val="{}"/><w:numId w:val="{}"/></w:numPr>"#,
                    depth - 1,
                    place.list
                )
            } else {
                format!(r#"<w:ind w:left="{}"/>"#, depth * STEP)
            };
            paragraph(style::LIST, &properties, runs)
        } else if place.quoted {
            paragraph(style::QUOTE, "", runs)
        } else {
            paragraph(style::BODY, "", runs)
        }
    }

    fn table(&mut self, columns: usize, rows: &[Vec<Vec<Piece>>], notes: &Notes) {
        // Two tables with nothing between them would be one.
        if self.xml.ends_with("</w:tbl>") {
            self.raw(&paragraph(style::BODY, "", ""));
        }
        self.raw(TABLE);
        self.raw("<w:tblGrid>");
        self.raw(&"<w:gridCol/>".repeat(columns));
        self.raw("</w:tblGrid>");
        for row in rows {
            self.raw("<w:tr>");
            for cell in row {
                let runs = self.runs(cell, notes);
                self.raw(&format!(
                    r#"<w:tc><w:tcPr><w:tcW w:w="0" w:type="auto"/></w:tcPr>{}</w:tc>"#,
                    paragraph(style::LIST, "", &runs)
                ));
            }
            self.raw("</w:tr>");
        }
        self.raw("</w:tbl>");
    }

    fn runs(&mut self, pieces: &[Piece], notes: &Notes) -> String {
        let mut out = String::new();
        for piece in pieces {
            match piece {
                Piece::Text(look, text) => out.push_str(&run(*look, text)),
                Piece::Mark(label) => {
                    if let Some(note) = notes.get(label) {
                        out.push_str(&self.footnote(note, notes));
                    }
                }
            }
        }
        out
    }

    /// Adds a footnote, and returns its mark. Each mark gets a footnote, even when two share a
    /// label: Word's belong to one mark.
    fn footnote(&mut self, note: &[Block], notes: &Notes) -> String {
        let place = Place {
            in_note: true,
            ..Place::default()
        };
        let around = std::mem::take(&mut self.xml);
        self.add(note, notes, place, &mut false);
        let note = std::mem::replace(&mut self.xml, around);
        let id = FIRST_FOOTNOTE + self.footnotes.len();
        self.footnotes.push(note);
        format!(
            r#"<w:r><w:rPr><w:rStyle w:val="{}"/></w:rPr><w:footnoteReference w:id="{id}"/></w:r>"#,
            style::FOOTNOTE_MARK
        )
    }
}

/// A scene's footnotes, by label.
type Notes = HashMap<String, Vec<Block>>;

/// Where a paragraph stands.
#[derive(Debug, Clone, Copy, Default)]
struct Place {
    quoted: bool,
    in_note: bool,
    /// How many lists it's in, and the number of the innermost.
    depth: usize,
    list: usize,
}

fn scene_break() -> String {
    paragraph(style::SCENE_BREAK, "", "<w:r><w:t>#</w:t></w:r>")
}

fn paragraph(style: &str, properties: &str, runs: &str) -> String {
    format!(r#"<w:p><w:pPr><w:pStyle w:val="{style}"/>{properties}</w:pPr>{runs}</w:p>"#)
}

/// Text of one look.
fn run(look: Look, text: &str) -> String {
    let mut out = format!("<w:r>{}", properties(look));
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
                    xml_escape(stretch)
                ));
            }
        }
    }
    out.push_str("</w:r>");
    out
}

/// How Word is told of a look.
fn properties(look: Look) -> String {
    let mut out = String::new();
    // In the order Word's schema asks for.
    for (on, property) in [
        (
            look.code,
            r#"<w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" w:cs="Courier New"/>"#,
        ),
        (look.bold, "<w:b/>"),
        (look.italic, "<w:i/>"),
        (look.struck, "<w:strike/>"),
        (look.underlined, r#"<w:u w:val="single"/>"#),
        (look.raised, r#"<w:vertAlign w:val="superscript"/>"#),
        (
            look.lowered && !look.raised,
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

const TABLE: &str = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:jc w:val="center"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:left w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:right w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="auto"/></w:tblBorders><w:tblCellMar><w:left w:w="115" w:type="dxa"/><w:right w:w="115" w:type="dxa"/></w:tblCellMar></w:tblPr>"#;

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
            format!("<dc:creator>{}</dc:creator>", xml_escape(author))
        });
        format!(
            r#"{DECLARATION}<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><dc:title>{}</dc:title>{author}<dcterms:created xsi:type="dcterms:W3CDTF">{made}</dcterms:created><dcterms:modified xsi:type="dcterms:W3CDTF">{made}</dcterms:modified></cp:coreProperties>"#,
            xml_escape(self.title)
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
    use regex::Regex;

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
    fn sets_quotes_whichever_side_of_the_italics_they_fall() {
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
