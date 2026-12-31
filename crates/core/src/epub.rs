//! Writing e-books, with nothing else installed: a draft to read on a phone, tablet or e-reader.
//! It's an EPUB 3 with a title page, a list of contents (and the older kind too, for older
//! readers), and a file for each part and chapter, so each starts on a new page.
//!
//! The text is what `typeset.rs` reads, as for Word. The style sheet says only what makes a page
//! of fiction (indented paragraphs, centred headings, a short line for a scene break) and leaves
//! the font, its size and the colours to the reader. Run a changed e-book through EPUBCheck
//! (<https://www.w3.org/publishing/epubcheck/>): shops refuse one with errors.

use std::collections::HashMap;
use std::io::{Cursor, Write};
use std::sync::LazyLock;

use anyhow::Result;
use chrono::{DateTime, SecondsFormat, Utc};
use regex::Regex;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::compile::Manuscript;
use crate::config::Config;
use crate::project::Book;
use crate::text::xml_escape;
use crate::typeset::{self, Block, Look, Piece};

const DECLARATION: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;

/// What an e-book says about itself, besides its title.
#[derive(Debug, Clone)]
pub struct Details {
    pub author: Option<String>,
    /// The language it's in, such as `en-AU`: readers hyphenate and read aloud by it.
    pub language: String,
}

impl Details {
    pub fn of(config: &Config) -> Details {
        let languages = config.languages(&["LC_ALL", "LANG"]);
        Details {
            author: config.author.clone().filter(|a| !a.trim().is_empty()),
            language: languages
                .iter()
                .find_map(|code| language_tag(code))
                .unwrap_or_else(|| "en".into()),
        }
    }
}

/// `en_AU.UTF-8`, as systems write a language, the way e-books do: `en-AU`.
fn language_tag(code: &str) -> Option<String> {
    static TAG: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^[A-Za-z]{2,3}(-[A-Za-z0-9]{2,8})*$").unwrap());
    let code = code.split(['.', '@']).next()?.trim().replace('_', "-");
    TAG.is_match(&code).then_some(code)
}

/// Something in the list of contents: its title, and the file it's in.
struct Entry {
    title: Vec<Piece>,
    file: String,
    within: Vec<Entry>,
}

/// A file of the book.
struct File {
    name: String,
    title: String,
    /// What kind of page it is, in the words of EPUB's own vocabulary.
    kind: &'static str,
    body: String,
}

/// The book as an e-book: the bytes of an `.epub` file.
pub fn document(book: &Book, manuscript: &Manuscript, details: &Details) -> Result<Vec<u8>> {
    let title = typeset::plain(&typeset::line(&book.title()));
    let (files, entries) = if manuscript.reads_through(book) {
        text(&title, manuscript)
    } else {
        chapters(&title, manuscript)
    };
    Package {
        id: format!("story-time:{}", book.log_key()),
        title,
        details,
        files,
        entries,
        made: Utc::now(),
    }
    .write()
}

/// A short piece whole, with a break between its scenes and chapters.
fn text(title: &str, manuscript: &Manuscript) -> (Vec<File>, Vec<Entry>) {
    let name = "text.xhtml".to_string();
    let mut page = Page::new(2);
    let chapters = manuscript.parts.iter().flat_map(|part| &part.chapters);
    page.scenes(chapters.flat_map(|chapter| &chapter.scenes));
    let entry = Entry {
        title: typeset::line(title),
        file: name.clone(),
        within: Vec::new(),
    };
    let file = File {
        name,
        title: title.to_string(),
        kind: "bodymatter",
        body: format!("<section>\n{}</section>\n", page.finish()),
    };
    (vec![file], vec![entry])
}

/// A file for each part and chapter, under its heading.
fn chapters(title: &str, manuscript: &Manuscript) -> (Vec<File>, Vec<Entry>) {
    let mut files = Vec::new();
    let mut entries = Vec::new();
    // A chapter's heading is a level below a part's.
    let level = if manuscript.has_parts { 2 } else { 1 };
    let mut add = |kind: &'static str, number: usize, level: usize, heading: &str, text: &str| {
        let mut pieces = typeset::heading(heading);
        if typeset::plain(&pieces).trim().is_empty() {
            pieces = typeset::line(title);
        }
        let name = format!("{kind}-{number}.xhtml");
        files.push(File {
            name: name.clone(),
            title: typeset::plain(&pieces),
            kind: "bodymatter",
            body: format!(
                "<section class=\"{kind}\" epub:type=\"{kind}\" role=\"doc-{kind}\" aria-labelledby=\"heading\">\n<h{level} id=\"heading\">{}</h{level}>\n{text}</section>\n",
                inline(&pieces)
            ),
        });
        Entry {
            title: pieces,
            file: name,
            within: Vec::new(),
        }
    };
    let (mut parts, mut chapters) = (0, 0);
    for part in &manuscript.parts {
        let mut within = Vec::new();
        let entry = part.title.as_ref().map(|heading| {
            parts += 1;
            add("part", parts, 1, heading, "")
        });
        for chapter in &part.chapters {
            chapters += 1;
            let mut page = Page::new(level + 1);
            page.scenes(&chapter.scenes);
            let text = page.finish();
            within.push(add("chapter", chapters, level, &chapter.heading, &text));
        }
        match entry {
            Some(entry) => entries.push(Entry { within, ..entry }),
            None => entries.extend(within),
        }
    }
    (files, entries)
}

/// A scene's footnotes, by label.
type Notes = HashMap<String, Vec<Block>>;

/// The text of a file, added to from the top down.
struct Page {
    body: String,
    /// The footnotes marked so far, which go at the end.
    notes: Vec<String>,
    /// The level of a heading inside a scene.
    subheading: usize,
}

impl Page {
    fn new(subheading: usize) -> Page {
        Page {
            body: String::new(),
            notes: Vec::new(),
            subheading,
        }
    }

    fn finish(mut self) -> String {
        if !self.notes.is_empty() {
            self.body.push_str(&format!(
                "<div class=\"notes\">\n{}</div>\n",
                self.notes.concat()
            ));
        }
        self.body
    }

    /// Adds scenes, with a break between them.
    fn scenes<'a>(&mut self, scenes: impl IntoIterator<Item = &'a String>) {
        for (i, scene) in scenes.into_iter().enumerate() {
            if i > 0 {
                self.body.push_str(SCENE_BREAK);
            }
            let scene = typeset::scene(scene);
            self.add(&scene.blocks, &scene.notes);
        }
    }

    fn add(&mut self, blocks: &[Block], notes: &Notes) {
        for block in blocks {
            match block {
                Block::Paragraph(pieces) => {
                    let text = self.inline(pieces, notes);
                    self.body.push_str(&format!("<p>{text}</p>\n"));
                }
                Block::Heading(pieces) => {
                    let text = self.inline(pieces, notes);
                    let level = self.subheading;
                    self.body
                        .push_str(&format!("<h{level}>{text}</h{level}>\n"));
                }
                Block::SceneBreak => self.body.push_str(SCENE_BREAK),
                Block::Quote(quoted) => {
                    self.body.push_str("<blockquote>\n");
                    self.add(quoted, notes);
                    self.body.push_str("</blockquote>\n");
                }
                Block::List(first, items) => {
                    let tag = if first.is_some() { "ol" } else { "ul" };
                    let start = match first {
                        Some(first) if *first != 1 => format!(" start=\"{first}\""),
                        _ => String::new(),
                    };
                    self.body.push_str(&format!("<{tag}{start}>\n"));
                    for item in items.iter().filter(|item| !item.is_empty()) {
                        self.body.push_str("<li>");
                        self.add(item, notes);
                        self.body.push_str("</li>\n");
                    }
                    self.body.push_str(&format!("</{tag}>\n"));
                }
                Block::Table(_, rows) => self.table(rows, notes),
            }
        }
    }

    fn table(&mut self, rows: &[Vec<Vec<Piece>>], notes: &Notes) {
        self.body.push_str("<table>\n");
        for (i, row) in rows.iter().enumerate() {
            // Markdown's tables always have a row of headings, which can be empty.
            if i == 0 && row.iter().all(Vec::is_empty) {
                continue;
            }
            let tag = if i == 0 { "th" } else { "td" };
            self.body.push_str("<tr>");
            for cell in row {
                let text = self.inline(cell, notes);
                self.body.push_str(&format!("<{tag}>{text}</{tag}>"));
            }
            self.body.push_str("</tr>\n");
        }
        self.body.push_str("</table>\n");
    }

    fn inline(&mut self, pieces: &[Piece], notes: &Notes) -> String {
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

    /// Adds a footnote, and returns its mark. The two link to each other, and each mark gets a
    /// footnote of its own, so there's one place to go back to. Many readers show the note over
    /// the page instead.
    fn footnote(&mut self, note: &[Block], notes: &Notes) -> String {
        let number = self.notes.len() + 1;
        let around = std::mem::take(&mut self.body);
        self.add(note, notes);
        let text = std::mem::replace(&mut self.body, around);
        let back = format!("<a href=\"#mark-{number}\" role=\"doc-backlink\">{number}</a>");
        let text = match text.strip_prefix("<p>") {
            Some(rest) => format!("<p>{back} {rest}"),
            None => format!("<p>{back}</p>\n{text}"),
        };
        self.notes.push(format!(
            "<aside id=\"note-{number}\" epub:type=\"footnote\" role=\"doc-footnote\">\n{text}</aside>\n"
        ));
        format!(
            "<a id=\"mark-{number}\" class=\"mark\" href=\"#note-{number}\" epub:type=\"noteref\" role=\"doc-noteref\">{number}</a>"
        )
    }
}

const SCENE_BREAK: &str = "<hr/>\n";

/// A title, which has no footnotes.
fn inline(pieces: &[Piece]) -> String {
    Page::new(0).inline(pieces, &Notes::new())
}

/// Text of one look.
fn run(look: Look, text: &str) -> String {
    let mut out = String::new();
    for (i, line) in text.split('\n').enumerate() {
        if i > 0 {
            out.push_str("<br/>");
            out.push_str(&indented(line));
        } else {
            out.push_str(&xml_escape(line));
        }
    }
    if out.is_empty() {
        return out;
    }
    for (on, tag) in [
        (look.code, "code"),
        (look.raised, "sup"),
        (look.lowered && !look.raised, "sub"),
        (look.underlined, "u"),
        (look.struck, "s"),
        (look.italic, "em"),
        (look.bold, "strong"),
    ] {
        if on {
            out = format!("<{tag}>{out}</{tag}>");
        }
    }
    out
}

/// A line of text that isn't its paragraph's first, keeping how far it's set in: a web page, which
/// is what an e-book is made of, would leave the spaces out.
fn indented(line: &str) -> String {
    let text = line.trim_start_matches([' ', '\t']);
    let spaces: usize = line[..line.len() - text.len()]
        .chars()
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    // One is only what stood between a line break and the next word.
    let spaces = if spaces > 1 { spaces } else { 0 };
    format!("{}{}", "\u{a0}".repeat(spaces), xml_escape(text))
}

const STYLE: &str = include_str!("epub.css");

/// Everything that goes into the file.
struct Package<'a> {
    /// The same each time a book is exported, so a reader can tell a newer draft from another book.
    id: String,
    title: String,
    details: &'a Details,
    /// The parts and chapters.
    files: Vec<File>,
    entries: Vec<Entry>,
    made: DateTime<Utc>,
}

impl Package<'_> {
    fn write(&self) -> Result<Vec<u8>> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        // This comes first, uncompressed, so what the file is can be read off its first bytes.
        zip.start_file(
            "mimetype",
            SimpleFileOptions::default().compression_method(CompressionMethod::Stored),
        )?;
        zip.write_all(b"application/epub+zip")?;
        let mut add = |name: &str, text: &str| -> Result<()> {
            zip.start_file(name, SimpleFileOptions::default())?;
            Ok(zip.write_all(text.as_bytes())?)
        };
        add(
            "META-INF/container.xml",
            &format!(
                r#"{DECLARATION}
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="EPUB/package.opf" media-type="application/oebps-package+xml"/></rootfiles></container>
"#
            ),
        )?;
        add("EPUB/package.opf", &self.package())?;
        add("EPUB/style.css", STYLE)?;
        add("EPUB/toc.ncx", &self.old_contents())?;
        for file in [self.title_page(), self.contents()]
            .iter()
            .chain(&self.files)
        {
            add(&format!("EPUB/{}", file.name), &self.page(file))?;
        }
        Ok(zip.finish()?.into_inner())
    }

    fn page(&self, file: &File) -> String {
        format!(
            r#"{DECLARATION}
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="{language}" xml:lang="{language}">
<head>
<title>{}</title>
<link rel="stylesheet" type="text/css" href="style.css"/>
</head>
<body epub:type="{}">
{}</body>
</html>
"#,
            xml_escape(&file.title),
            file.kind,
            file.body,
            language = self.details.language,
        )
    }

    fn title_page(&self) -> File {
        let author = self
            .details
            .author
            .as_ref()
            .map_or(String::new(), |author| {
                format!("<p class=\"author\">{}</p>\n", xml_escape(author.trim()))
            });
        File {
            name: "title.xhtml".into(),
            title: self.title.clone(),
            kind: "frontmatter",
            body: format!(
                "<section class=\"title\" epub:type=\"titlepage\">\n<h1>{}</h1>\n{author}</section>\n",
                xml_escape(&self.title)
            ),
        }
    }

    /// Whether the list of contents is a page of the book. A list of one thing isn't worth one,
    /// only a place in the reader's menu.
    fn lists_contents(&self) -> bool {
        self.files.len() > 1
    }

    /// The list of contents, which is a page of the book and what a reader's own menu shows, and
    /// where its main pages are.
    fn contents(&self) -> File {
        fn list(entries: &[Entry]) -> String {
            let items: String = entries
                .iter()
                .map(|entry| {
                    let within = match entry.within.is_empty() {
                        true => String::new(),
                        false => format!("\n{}", list(&entry.within)),
                    };
                    let title = inline(&entry.title);
                    format!("<li><a href=\"{}\">{title}</a>{within}</li>\n", entry.file)
                })
                .collect();
            format!("<ol>\n{items}</ol>\n")
        }
        // A page can only lead to the others that are read in order.
        let own = match self.lists_contents() {
            true => "<li><a epub:type=\"toc\" href=\"contents.xhtml\">Contents</a></li>\n",
            false => "",
        };
        let start = self.files.first().map_or("title.xhtml", |file| &file.name);
        File {
            name: "contents.xhtml".into(),
            title: "Contents".into(),
            kind: "frontmatter",
            body: format!(
                r#"<nav epub:type="toc" role="doc-toc">
<h1 id="heading">Contents</h1>
{}</nav>
<nav class="landmarks" epub:type="landmarks" hidden="hidden">
<ol>
<li><a epub:type="titlepage" href="title.xhtml">Title page</a></li>
{own}<li><a epub:type="bodymatter" href="{start}">Start reading</a></li>
</ol>
</nav>
"#,
                list(&self.entries)
            ),
        }
    }

    /// The contents as EPUB 2 had them, for readers that look nowhere else.
    fn old_contents(&self) -> String {
        fn points(entries: &[Entry], count: &mut usize) -> String {
            let mut out = String::new();
            for entry in entries {
                *count += 1;
                out.push_str(&format!(
                    "<navPoint id=\"point-{count}\" playOrder=\"{count}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/>",
                    xml_escape(&typeset::plain(&entry.title)),
                    entry.file
                ));
                out.push_str(&points(&entry.within, count));
                out.push_str("</navPoint>\n");
            }
            out
        }
        format!(
            r#"{DECLARATION}
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1" xml:lang="{}">
<head><meta name="dtb:uid" content="{}"/></head>
<docTitle><text>{}</text></docTitle>
<navMap>
{}</navMap>
</ncx>
"#,
            self.details.language,
            xml_escape(&self.id),
            xml_escape(&self.title),
            points(&self.entries, &mut 0)
        )
    }

    /// What the book is, and its files in the order they're read.
    fn package(&self) -> String {
        let author = self.details.author.as_ref().map_or(String::new(), |author| {
            format!(
                "<dc:creator id=\"author\">{}</dc:creator>\n<meta refines=\"#author\" property=\"role\" scheme=\"marc:relators\">aut</meta>\n",
                xml_escape(author.trim())
            )
        });
        let access: String = [
            ("accessMode", "textual"),
            ("accessModeSufficient", "textual"),
            ("accessibilityFeature", "displayTransformability"),
            ("accessibilityFeature", "readingOrder"),
            ("accessibilityFeature", "structuralNavigation"),
            ("accessibilityFeature", "tableOfContents"),
            ("accessibilityHazard", "none"),
        ]
        .iter()
        .map(|(property, value)| format!("<meta property=\"schema:{property}\">{value}</meta>\n"))
        .collect();
        let mut manifest = String::new();
        let mut spine = String::new();
        let texts = self.files.iter().map(|file| file.name.as_str());
        for name in ["title.xhtml", "contents.xhtml"].into_iter().chain(texts) {
            let id = name.trim_end_matches(".xhtml");
            let properties = match id {
                "contents" => " properties=\"nav\"",
                _ => "",
            };
            manifest.push_str(&format!(
                "<item id=\"{id}\" href=\"{name}\" media-type=\"application/xhtml+xml\"{properties}/>\n"
            ));
            if id != "contents" || self.lists_contents() {
                spine.push_str(&format!("<itemref idref=\"{id}\"/>\n"));
            }
        }
        format!(
            r#"{DECLARATION}
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id" xml:lang="{language}">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
<dc:identifier id="id">{}</dc:identifier>
<dc:title>{}</dc:title>
<dc:language>{language}</dc:language>
{author}<meta property="dcterms:modified">{}</meta>
{access}</metadata>
<manifest>
{manifest}<item id="style" href="style.css" media-type="text/css"/>
<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/>
</manifest>
<spine toc="ncx">
{spine}</spine>
</package>
"#,
            xml_escape(&self.id),
            xml_escape(&self.title),
            self.made.to_rfc3339_opts(SecondsFormat::Secs, true),
            language = self.details.language,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;
    use crate::compile::{Chapter, Part};
    use crate::project::Form;
    use crate::scaffold::{NewBook, NewProject, create_project};
    use crate::structures::FREEFORM;
    use chrono::NaiveDate;
    use std::collections::HashSet;
    use std::fs;
    use std::io::Read;
    use tempfile::TempDir;
    use zip::ZipArchive;

    fn book(form: Form) -> (TempDir, Book) {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let new = NewProject {
            world: None,
            book: NewBook {
                title: "Salt & \"Smoke\"",
                form,
                target: None,
                structure: &FREEFORM,
                premise: None,
            },
        };
        let today = NaiveDate::from_ymd_opt(2026, 12, 31).unwrap();
        let (_, book) = create_project(&vault, &new, today).unwrap();
        (dir, book)
    }

    /// Chapters, each a title and its scenes.
    type Chapters<'a> = &'a [(&'a str, &'a [&'a str])];

    /// A manuscript of these parts, each a title and its chapters.
    /// A chapter whose title starts with "Chapter" is one the writer left untitled.
    fn manuscript(parts: &[(Option<&str>, Chapters)]) -> Manuscript {
        let parts: Vec<Part> = parts
            .iter()
            .map(|(title, chapters)| Part {
                title: title.map(String::from),
                chapters: chapters
                    .iter()
                    .map(|(heading, scenes)| Chapter {
                        heading: heading.to_string(),
                        titled: !heading.starts_with("Chapter"),
                        scenes: scenes.iter().map(|scene| scene.to_string()).collect(),
                    })
                    .collect(),
            })
            .collect();
        Manuscript {
            has_parts: parts.iter().any(|part| part.title.is_some()),
            parts,
            chapters: 1,
            scenes: 1,
            words: 100,
            skipped: Vec::new(),
        }
    }

    fn details() -> Details {
        Details {
            author: Some("Dana & Writer".into()),
            language: "en-AU".into(),
        }
    }

    /// The book's files by name, after checking what every e-book needs: files that are listed and
    /// well formed, and links that lead somewhere.
    fn export(book: &Book, manuscript: &Manuscript) -> HashMap<String, String> {
        let epub = document(book, manuscript, &details()).unwrap();
        assert_eq!(&epub[30..58], b"mimetypeapplication/epub+zip");
        let mut archive = ZipArchive::new(Cursor::new(&epub)).unwrap();
        let mut files = HashMap::new();
        for i in 1..archive.len() {
            let mut file = archive.by_index(i).unwrap();
            let mut text = String::new();
            file.read_to_string(&mut text).unwrap();
            files.insert(
                file.name().unwrap().trim_start_matches("EPUB/").to_string(),
                text,
            );
        }
        let package = &files["package.opf"];
        let mut places = HashSet::new();
        let mut links = Vec::new();
        for (name, text) in &files {
            if name.ends_with(".css") {
                continue;
            }
            let options = roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            };
            let xml = roxmltree::Document::parse_with_options(text, options)
                .unwrap_or_else(|e| panic!("{name}: {e}\n{text}"));
            places.insert(name.clone());
            for node in xml.descendants() {
                if let Some(id) = node.attribute("id") {
                    assert!(
                        places.insert(format!("{name}#{id}")),
                        "{id} twice in {name}"
                    );
                }
                for link in ["href", "src"].iter().filter_map(|a| node.attribute(*a)) {
                    links.push(match link.strip_prefix('#') {
                        Some(id) => format!("{name}#{id}"),
                        None => link.to_string(),
                    });
                }
            }
            if !["package.opf", "META-INF/container.xml"].contains(&name.as_str()) {
                assert!(
                    package.contains(&format!("href=\"{name}\"")),
                    "{name} listed"
                );
            }
        }
        places.insert("style.css".into());
        for link in links {
            assert!(places.contains(&link), "{link} leads nowhere");
        }
        files
    }

    /// The text of a file, from its `<body>` on.
    fn body(file: &str) -> &str {
        let start = file.find("<body").unwrap();
        file[start..].split_once("\n").unwrap().1
    }

    #[test]
    fn a_novel_has_a_page_for_each_part_and_chapter() {
        let (_dir, book) = book(Form::Novel);
        let files = export(
            &book,
            &manuscript(&[
                (None, &[("Prologue", &["Before."])]),
                (
                    Some("Part *One*"),
                    &[
                        ("Chapter 1", &["She landed.\n\nIt rained.", "Dawn."]),
                        ("Salt & Water", &["Dark."]),
                    ],
                ),
            ]),
        );
        assert_eq!(
            body(&files["chapter-2.xhtml"]),
            "<section class=\"chapter\" epub:type=\"chapter\" role=\"doc-chapter\" aria-labelledby=\"heading\">\n<h2 id=\"heading\">Chapter 1</h2>\n<p>She landed.</p>\n<p>It rained.</p>\n<hr/>\n<p>Dawn.</p>\n</section>\n</body>\n</html>\n"
        );
        assert!(files["part-1.xhtml"].contains("<h1 id=\"heading\">Part <em>One</em></h1>"));
        let contents = &files["contents.xhtml"];
        assert!(
            contents.contains("<ol>\n<li><a href=\"chapter-1.xhtml\">Prologue</a></li>\n<li><a href=\"part-1.xhtml\">Part <em>One</em></a>\n<ol>\n<li><a href=\"chapter-2.xhtml\">Chapter 1</a></li>\n<li><a href=\"chapter-3.xhtml\">Salt &amp; Water</a></li>\n</ol>\n</li>\n</ol>"),
            "{contents}"
        );
        assert!(files["toc.ncx"].contains("<text>Part One</text>"));
        let package = &files["package.opf"];
        let spine = package.split_once("<spine").unwrap().1;
        let order: Vec<&str> = spine.split("idref=\"").skip(1).collect();
        let order: Vec<&str> = order.iter().map(|s| s.split('"').next().unwrap()).collect();
        assert_eq!(
            order,
            [
                "title",
                "contents",
                "chapter-1",
                "part-1",
                "chapter-2",
                "chapter-3"
            ]
        );
        assert!(
            files["title.xhtml"]
                .contains("<h1>Salt &amp; “Smoke”</h1>\n<p class=\"author\">Dana &amp; Writer</p>")
        );
        assert!(package.contains("<dc:title>Salt &amp; “Smoke”</dc:title>"));
        assert!(package.contains("<dc:language>en-AU</dc:language>"));
        let id = format!(">story-time:{}<", book.id().unwrap());
        assert!(package.contains(&id), "the same in every draft: {package}");
    }

    #[test]
    fn a_short_story_reads_straight_through_unless_its_chapters_have_titles() {
        let (_dir, story) = book(Form::ShortStory);
        let untitled: Chapters = &[("Chapter 1", &["One.", "Two."]), ("Chapter 2", &["Three."])];
        let files = export(&story, &manuscript(&[(None, untitled)]));
        assert_eq!(
            body(&files["text.xhtml"]),
            "<section>\n<p>One.</p>\n<hr/>\n<p>Two.</p>\n<hr/>\n<p>Three.</p>\n</section>\n</body>\n</html>\n"
        );
        assert!(!files["package.opf"].contains("idref=\"contents\""));
        assert!(files["contents.xhtml"].contains("<a href=\"text.xhtml\">Salt &amp; “Smoke”</a>"));

        let has_chapters = |book: &Book, manuscript: &Manuscript| {
            export(book, manuscript).contains_key("chapter-1.xhtml")
        };
        assert!(has_chapters(
            &story,
            &manuscript(&[(None, &[("Arrival", &["One."]), ("Chapter 1", &["Two."])])])
        ));
        let mut long = manuscript(&[(None, untitled)]);
        long.words = 60_000;
        assert!(has_chapters(&story, &long), "it's no short story");
        let (_dir, novel) = book(Form::Novel);
        assert!(has_chapters(&novel, &manuscript(&[(None, untitled)])));
    }

    #[test]
    fn sets_a_scene_as_its_writer_saw_it() {
        let set = |text: &str| {
            let mut page = Page::new(2);
            page.scenes([&text.to_string()]);
            page.finish()
        };
        assert_eq!(
            set("\"5 < 6,\" she *said, **twice***.<br>Then ~~not~~ H<sub>2</sub>O & `x--y`."),
            "<p>“5 &lt; 6,” she <em>said, </em><strong><em>twice</em></strong>.<br/>Then <s>not</s> H<sub>2</sub>O &amp; <code>x--y</code>.</p>\n"
        );
        assert_eq!(
            set("> Roses,\n> violets.\n\n3. Go\n4.\n5. Stay\n   - Here\n\n## The *Argo*\n\n***"),
            "<blockquote>\n<p>Roses,<br/>violets.</p>\n</blockquote>\n<ol start=\"3\">\n<li><p>Go</p>\n</li>\n<li><p>Stay</p>\n<ul>\n<li><p>Here</p>\n</li>\n</ul>\n</li>\n</ol>\n<h2>The <em>Argo</em></h2>\n<hr/>\n"
        );
        assert_eq!(
            set("| Name | HP |\n| --- | --- |\n| Mara | 12 |"),
            "<table>\n<tr><th>Name</th><th>HP</th></tr>\n<tr><td>Mara</td><td>12</td></tr>\n</table>\n"
        );
        assert_eq!(
            set("One.[^a] Two.[^a] Three.[^none]\n\n[^a]: Below."),
            "<p>One.<a id=\"mark-1\" class=\"mark\" href=\"#note-1\" epub:type=\"noteref\" role=\"doc-noteref\">1</a> Two.<a id=\"mark-2\" class=\"mark\" href=\"#note-2\" epub:type=\"noteref\" role=\"doc-noteref\">2</a> Three.[^none]</p>\n<div class=\"notes\">\n<aside id=\"note-1\" epub:type=\"footnote\" role=\"doc-footnote\">\n<p><a href=\"#mark-1\" role=\"doc-backlink\">1</a> Below.</p>\n</aside>\n<aside id=\"note-2\" epub:type=\"footnote\" role=\"doc-footnote\">\n<p><a href=\"#mark-2\" role=\"doc-backlink\">2</a> Below.</p>\n</aside>\n</div>\n"
        );
    }

    #[test]
    fn keeps_a_verse_set_in() {
        let set = |text: &str| run(Look::default(), text);
        assert_eq!(
            set("Roses\n  are\n\tred\n and"),
            "Roses<br/>\u{a0}\u{a0}are<br/>\u{a0}\u{a0}\u{a0}\u{a0}red<br/>and"
        );
    }

    #[test]
    fn says_its_language_as_e_books_do() {
        for (code, tag) in [
            ("en_AU", Some("en-AU")),
            ("en_AU.UTF-8", Some("en-AU")),
            ("de-DE", Some("de-DE")),
            ("sr_RS@latin", Some("sr-RS")),
            ("fr", Some("fr")),
            ("C", None),
            ("POSIX", None),
            ("", None),
        ] {
            assert_eq!(language_tag(code).as_deref(), tag, "{code}");
        }
        let config = Config {
            author: Some(" ".into()),
            spelling: Some(vec!["English".into(), "en_GB".into()]),
            ..Config::default()
        };
        let details = Details::of(&config);
        assert_eq!((details.author, details.language.as_str()), (None, "en-GB"));
    }
}
