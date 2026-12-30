//! Standard manuscript format, for sending work to editors and agents, after William Shunn's
//! guide: 12-point Times New Roman, double-spaced, one-inch margins, paragraphs indented half an
//! inch, and a running header with the author's surname, a keyword from the title and the page
//! number. The first page has the author's name and contact details top left, the word count top
//! right, and the title and byline. A novel or novella then starts on a new page, and each chapter
//! starts a new page a third of the way down; a shorter piece starts beneath the title, with a
//! centred `#` between its scenes and chapters.

use std::env;

use anyhow::Result;
use chrono::Utc;

use crate::compile::Manuscript;
use crate::config::Config;
use crate::docx::{Body, Package, escape, style};
use crate::project::{Book, Form};
use crate::text::thousands;

/// The paper a manuscript is set for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paper {
    A4,
    Letter,
}

impl Paper {
    /// The bookshelf's `paper` setting, or else US Letter in the United States and Canada (going
    /// by its spelling languages, then the system's locale: `LC_ALL`, `LC_PAPER` or `LANG`, or on
    /// Windows, which sets none of them, its regional format) and A4 elsewhere.
    pub fn of(config: &Config) -> Paper {
        match config.paper.as_deref().map(str::to_lowercase).as_deref() {
            Some("letter") => return Paper::Letter,
            Some("a4") => return Paper::A4,
            _ => {}
        }
        let american = |code: &str| {
            let code = code.replace('-', "_");
            code.contains("_US") || code.contains("_CA")
        };
        let languages = match &config.spelling {
            Some(languages) if !languages.is_empty() => languages.clone(),
            _ => ["LC_ALL", "LC_PAPER", "LANG"]
                .iter()
                .filter_map(|key| env::var(key).ok())
                .find(|value| !value.is_empty())
                // Windows sets none of them, but keeps a regional format of its own.
                .or_else(crate::system::regional_format)
                .into_iter()
                .collect(),
        };
        if languages.iter().any(|code| american(code)) {
            Paper::Letter
        } else {
            Paper::A4
        }
    }

    /// Width and height in twentieths of a point.
    fn size(self) -> (u32, u32) {
        match self {
            Paper::A4 => (11906, 16838),
            Paper::Letter => (12240, 15840),
        }
    }
}

/// What the first page and the running header need.
#[derive(Debug, Clone)]
pub struct Details {
    pub author: Option<String>,
    pub contact: Vec<String>,
    pub paper: Paper,
}

impl Details {
    pub fn of(config: &Config) -> Details {
        Details {
            author: config.author.clone().filter(|a| !a.trim().is_empty()),
            contact: config.contact.clone(),
            paper: Paper::of(config),
        }
    }

    /// The surname in the running header: the last word of the author's name.
    fn surname(&self) -> Option<&str> {
        self.author.as_deref()?.split_whitespace().last()
    }
}

/// One inch, the margin all round, in twentieths of a point.
const INCH: u32 = 1440;

/// Whether a book is long enough for a title page of its own and chapters on new pages.
fn is_long(book: &Book) -> bool {
    matches!(book.form(), Some(Form::Novel | Form::Novella))
}

/// The word count on the first page: to the nearest thousand for a novel or novella, else the
/// nearest hundred, as editors expect.
fn about(words: usize, long: bool) -> String {
    let step = if long { 1000 } else { 100 };
    let rounded = ((words + step / 2) / step * step).max(step);
    format!("about {} words", thousands(rounded as i64))
}

/// The keyword from the title in the running header: a short title whole, or else its longest
/// word, leaving out a leading article.
fn keyword(title: &str) -> String {
    let mut words: Vec<&str> = title.split_whitespace().collect();
    if words.len() > 1 && ["the", "a", "an"].contains(&words[0].to_lowercase().as_str()) {
        words.remove(0);
    }
    let keyword = if words.len() <= 2 {
        words.join(" ")
    } else {
        let mut longest = words[0];
        for word in &words[1..] {
            if word.chars().count() > longest.chars().count() {
                longest = word;
            }
        }
        longest.to_string()
    };
    keyword
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_uppercase()
}

/// The first page's own styles.
const CONTACT: &str = "Contact";
const TITLE: &str = "Title";
const AUTHOR: &str = "Author";
/// The empty line, a third of a page high, that starts a chapter's page.
const CHAPTER_TOP: &str = "ChapterTop";

/// The book in standard manuscript format, as the bytes of a Word document.
pub fn document(book: &Book, manuscript: &Manuscript, details: &Details) -> Result<Vec<u8>> {
    let title = book.title();
    let long = is_long(book);
    let mut body = Body::default();
    first_page(&mut body, &title, manuscript.words, long, details);
    text(&mut body, manuscript, long);
    Package {
        title: &title,
        author: details.author.as_deref(),
        styles: &styles(),
        header: &header(details, &title),
        paper: details.paper.size(),
        margin: INCH,
        made: Utc::now(),
    }
    .write(&body)
}

/// The author's name and contact details, the word count opposite, then the title and byline.
fn first_page(body: &mut Body, title: &str, words: usize, long: bool, details: &Details) {
    let (width, _) = details.paper.size();
    let edge = width - 2 * INCH;
    let line = |properties: &str, runs: &str| {
        format!(r#"<w:p><w:pPr><w:pStyle w:val="{CONTACT}"/>{properties}</w:pPr>{runs}</w:p>"#)
    };
    let run = |text: &str| {
        format!(
            r#"<w:r><w:t xml:space="preserve">{}</w:t></w:r>"#,
            escape(text)
        )
    };
    body.raw(&line(
        &format!(r#"<w:tabs><w:tab w:val="right" w:pos="{edge}"/></w:tabs>"#),
        &format!(
            "{}<w:r><w:tab/></w:r>{}",
            run(details.author.as_deref().unwrap_or_default()),
            run(&about(words, long))
        ),
    ));
    for contact in &details.contact {
        body.raw(&line("", &run(contact)));
    }
    body.line(TITLE, title);
    if let Some(author) = &details.author {
        body.line(AUTHOR, &format!("by {author}"));
    }
}

/// The scenes: under a heading for each part and chapter of a novel or novella, and otherwise with
/// only a break between them.
fn text(body: &mut Body, manuscript: &Manuscript, long: bool) {
    let chapter_style = if manuscript.has_parts {
        "Heading2"
    } else {
        "Heading1"
    };
    let new_page = |body: &mut Body, style, title: &str| {
        body.line(CHAPTER_TOP, "");
        body.heading(style, title);
    };
    let mut started = false;
    for part in &manuscript.parts {
        if long && let Some(title) = &part.title {
            new_page(body, "Heading1", title);
        }
        for chapter in &part.chapters {
            if long {
                new_page(body, chapter_style, &chapter.heading);
            }
            for (i, scene) in chapter.scenes.iter().enumerate() {
                if i > 0 || (started && !long) {
                    body.scene_break();
                }
                body.markdown(scene);
                started = true;
            }
        }
    }
}

const FONT: &str = r#"<w:rFonts w:ascii="Times New Roman" w:hAnsi="Times New Roman" w:eastAsia="Times New Roman" w:cs="Times New Roman"/>"#;

/// Double spacing, and nothing between paragraphs.
const DOUBLE: &str = r#"<w:spacing w:before="0" w:after="0" w:line="480" w:lineRule="auto"/>"#;
const SINGLE: &str = r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="auto"/>"#;

/// Word's definitions of the styles the document goes by: Times New Roman 12-point,
/// double-spaced, for everything.
fn styles() -> String {
    let own = |id: &str, name: &str, custom: bool, paragraph: &str| {
        let custom = if custom { r#" w:customStyle="1""# } else { "" };
        format!(
            r#"<w:style w:type="paragraph"{custom} w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/><w:qFormat/><w:pPr>{paragraph}</w:pPr></w:style>"#
        )
    };
    let flush = r#"<w:ind w:firstLine="0"/>"#;
    let centred = r#"<w:ind w:firstLine="0"/><w:jc w:val="center"/>"#;
    let heading = |level: usize, after: usize| {
        format!(
            r#"<w:keepNext/><w:spacing w:after="{after}"/>{centred}<w:outlineLvl w:val="{level}"/>"#
        )
    };
    let mut out = format!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr>{FONT}<w:color w:val="000000"/><w:sz w:val="24"/><w:szCs w:val="24"/></w:rPr></w:rPrDefault><w:pPrDefault><w:pPr><w:widowControl/>{DOUBLE}</w:pPr></w:pPrDefault></w:docDefaults><w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:qFormat/></w:style><w:style w:type="character" w:default="1" w:styleId="DefaultParagraphFont"><w:name w:val="Default Paragraph Font"/></w:style>"#
    );
    for (id, name, custom, paragraph) in [
        (
            style::BODY,
            "Body Text",
            false,
            r#"<w:ind w:firstLine="720"/>"#.to_string(),
        ),
        (
            style::QUOTE,
            "Block Text",
            false,
            r#"<w:ind w:left="720" w:right="720" w:firstLine="0"/>"#.to_string(),
        ),
        (style::LIST, "List Paragraph", false, flush.to_string()),
        // A third of the way down a new page, less the top margin. It's a line of that height, not
        // space above the heading: that can be left out at the top of a page (LibreOffice does).
        (
            CHAPTER_TOP,
            "Chapter Top",
            true,
            r#"<w:keepNext/><w:pageBreakBefore/><w:spacing w:line="3840" w:lineRule="exact"/>"#
                .to_string(),
        ),
        ("Heading1", "heading 1", false, heading(0, 480)),
        ("Heading2", "heading 2", false, heading(1, 480)),
        (style::SUBHEADING, "heading 3", false, heading(2, 0)),
        // The title sits about halfway down the first page.
        (
            TITLE,
            "Title",
            false,
            format!(r#"<w:spacing w:before="4320"/>{centred}"#),
        ),
        (AUTHOR, "Author", true, centred.to_string()),
        (CONTACT, "Contact", true, SINGLE.to_string()),
        (style::SCENE_BREAK, "Scene Break", true, centred.to_string()),
        (style::FOOTNOTE, "footnote text", false, String::new()),
        (
            "Header",
            "header",
            false,
            format!(r#"{SINGLE}<w:jc w:val="right"/>"#),
        ),
    ] {
        out.push_str(&own(id, name, custom, &paragraph));
    }
    out.push_str(&format!(
        r#"<w:style w:type="character" w:styleId="{}"><w:name w:val="footnote reference"/><w:rPr><w:vertAlign w:val="superscript"/></w:rPr></w:style>"#,
        style::FOOTNOTE_MARK
    ));
    out
}

/// The running header: "Surname / KEYWORD / page", on every page but the first.
fn header(details: &Details, title: &str) -> String {
    let mut text = String::new();
    if let Some(surname) = details.surname() {
        text.push_str(&format!("{} / ", escape(surname)));
    }
    text.push_str(&format!("{} / ", escape(&keyword(title))));
    format!(
        r#"<w:p><w:pPr><w:pStyle w:val="Header"/></w:pPr><w:r><w:t xml:space="preserve">{text}</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_the_word_count_as_editors_expect() {
        assert_eq!(about(3249, false), "about 3,200 words");
        assert_eq!(about(3250, false), "about 3,300 words");
        assert_eq!(about(81_499, true), "about 81,000 words");
        assert_eq!(about(12, false), "about 100 words", "never none");
    }

    #[test]
    fn picks_a_keyword_from_the_title() {
        assert_eq!(keyword("The Deep"), "DEEP");
        assert_eq!(keyword("Sample Story"), "SAMPLE STORY");
        assert_eq!(keyword("A Tour of Story Time"), "STORY");
        assert_eq!(keyword("Leaving: Home?"), "LEAVING: HOME");
    }

    #[test]
    fn chooses_paper_by_setting_then_language() {
        let config = |paper: Option<&str>, spelling: Option<&[&str]>| Config {
            paper: paper.map(String::from),
            spelling: spelling.map(|s| s.iter().map(|c| c.to_string()).collect()),
            ..Config::default()
        };
        assert_eq!(
            Paper::of(&config(Some("Letter"), Some(&["en_AU"]))),
            Paper::Letter
        );
        assert_eq!(Paper::of(&config(Some("a4"), Some(&["en_US"]))), Paper::A4);
        assert_eq!(Paper::of(&config(None, Some(&["en_US"]))), Paper::Letter);
        assert_eq!(Paper::of(&config(None, Some(&["en-CA"]))), Paper::Letter);
        assert_eq!(
            Paper::of(&config(None, Some(&["en_AU", "fr_FR"]))),
            Paper::A4
        );
    }

    use crate::compile::{Chapter, Part};
    use crate::contents::Place;
    use crate::scaffold::{NewBook, NewProject, add_scene, create_project};
    use crate::structures::THREE_ACT;
    use crate::vault::Vault;
    use chrono::NaiveDate;
    use regex::Regex;
    use std::fs;
    use std::io::{Cursor, Read};
    use tempfile::TempDir;
    use zip::ZipArchive;

    /// A book of `form` with two chapters of a scene each, and a third scene in the first.
    fn book(form: Form) -> (TempDir, Vault, Book) {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 11, 15).unwrap();
        let new = NewProject {
            world: None,
            book: NewBook {
                title: "The Long Night",
                form,
                target: None,
                structure: &THREE_ACT,
                premise: None,
            },
        };
        let (project, book) = create_project(&vault, &new, today).unwrap();
        for (name, place, text) in [
            ("Arrival", Place::End, "Mara came ashore & waited."),
            ("Departure", Place::End, "She left at dawn."),
            ("Coda", Place::Chapter(0), "The tide came in."),
        ] {
            let current = Book::load(&book.dir, &project.slug).unwrap().unwrap();
            let path = add_scene(&vault, &project, &current, name, place, today)
                .unwrap()
                .path;
            fs::write(
                &path,
                format!("---\ntype: scene\naliases: [{name}]\n---\n# {name}\n\n{text}\n"),
            )
            .unwrap();
        }
        let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
        (dir, vault, book)
    }

    fn details() -> Details {
        Details {
            author: Some("Dana R. Writer".into()),
            contact: vec!["12 Example Street".into(), "dana@example.com".into()],
            paper: Paper::A4,
        }
    }

    /// The document's parts, by name.
    fn export(book: &Book, details: &Details) -> impl Fn(&str) -> String + use<> {
        let docx = document(book, &Manuscript::of(book).unwrap(), details).unwrap();
        move |name| part(&docx, name)
    }

    fn part(docx: &[u8], name: &str) -> String {
        let mut archive = ZipArchive::new(Cursor::new(docx)).unwrap();
        let mut text = String::new();
        archive
            .by_name(name)
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        text
    }

    const SCENE_BREAK: &str = r#"<w:pStyle w:val="SceneBreak"/>"#;

    #[test]
    fn a_short_piece_starts_beneath_its_title() {
        let (_dir, _vault, book) = book(Form::ShortStory);
        let text = export(&book, &details())("word/document.xml");
        assert!(text.contains(">Dana R. Writer</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t xml:space=\"preserve\">about 100 words<"));
        assert!(text.contains(">12 Example Street<") && text.contains(">dana@example.com<"));
        assert!(
            text.contains(
                "w:val=\"Title\"/></w:pPr><w:r><w:t xml:space=\"preserve\">The Long Night<"
            )
        );
        assert!(text.contains(">by Dana R. Writer<"));
        assert!(text.contains(">Mara came ashore &amp; waited.<"), "{text}");
        assert!(
            !text.contains("Heading"),
            "no chapter headings in a short piece: {text}"
        );
        assert_eq!(
            text.matches(SCENE_BREAK).count(),
            2,
            "between scenes and chapters"
        );
    }

    #[test]
    fn a_novel_has_a_title_page_and_chapter_headings() {
        let (_dir, _vault, book) = book(Form::Novel);
        let text = export(&book, &details())("word/document.xml");
        assert!(text.contains(">about 1,000 words<"));
        for chapter in ["Chapter 1", "Chapter 2"] {
            assert!(
                text.contains(&format!(
                    "<w:pStyle w:val=\"ChapterTop\"/></w:pPr><w:r></w:r></w:p><w:p><w:pPr><w:pStyle w:val=\"Heading1\"/></w:pPr><w:r><w:t xml:space=\"preserve\">{chapter}<"
                )),
                "{text}"
            );
        }
        assert_eq!(
            text.matches(SCENE_BREAK).count(),
            1,
            "between the scenes of a chapter"
        );
    }

    #[test]
    fn every_page_but_the_first_has_the_running_header() {
        let (_dir, _vault, book) = book(Form::Novel);
        let part = export(&book, &details());
        let header = part("word/header1.xml");
        assert!(
            header.contains(">Writer / LONG NIGHT / </w:t>") && header.contains(" PAGE "),
            "{header}"
        );
        let document = part("word/document.xml");
        assert!(document.contains("<w:titlePg/>") && document.contains("r:id=\"header\""));
        assert!(
            document.contains("<w:pgSz w:w=\"11906\" w:h=\"16838\"/>"),
            "A4: {document}"
        );
        assert!(part("word/_rels/document.xml.rels").contains("Id=\"header\""));
        assert!(part("[Content_Types].xml").contains("/word/header1.xml"));
    }

    #[test]
    fn every_style_used_is_defined() {
        let (_dir, _vault, book) = book(Form::Novel);
        let scene = "> Quoted.\n\n- Listed\n\n## Within\n\n***\n\nNoted.[^1]\n\n[^1]: Below.";
        let manuscript = Manuscript {
            parts: vec![Part {
                title: Some("Part One".into()),
                chapters: vec![Chapter {
                    heading: "Chapter 1".into(),
                    scenes: vec![scene.into()],
                }],
            }],
            has_parts: true,
            chapters: 1,
            scenes: 1,
            words: 5,
            skipped: Vec::new(),
        };
        let docx = document(&book, &manuscript, &details()).unwrap();
        let styles = part(&docx, "word/styles.xml");
        let mut used = 0;
        let style = Regex::new(r#"<w:[pr]Style w:val="([^"]+)"/>"#).unwrap();
        for name in ["document", "header1", "footnotes"] {
            let text = part(&docx, &format!("word/{name}.xml"));
            for found in style.captures_iter(&text) {
                used += 1;
                let id = &found[1];
                assert!(styles.contains(&format!("w:styleId=\"{id}\"")), "{id}");
            }
        }
        assert!(used >= 14, "{used}");
    }

    #[test]
    fn exports_a_word_manuscript_with_nothing_else_installed() {
        let (dir, vault, book) = book(Form::Novel);
        let mut config = vault.config.clone();
        config.author = Some("Dana Writer".into());
        config.paper = Some("letter".into());
        let out = dir.path().join("out").join("the-long-night.docx");
        let built =
            crate::compile::write(&book, &config, crate::compile::Format::Docx, &out).unwrap();
        assert_eq!((built.chapters, built.scenes, built.words), (2, 3, 12));
        let files: Vec<_> = fs::read_dir(out.parent().unwrap()).unwrap().collect();
        assert_eq!(files.len(), 1, "nothing left beside it");
        let docx = fs::read(&out).unwrap();
        assert!(part(&docx, "word/header1.xml").contains("Writer / LONG NIGHT / "));
        assert!(part(&docx, "word/document.xml").contains("w:w=\"12240\""));
    }
}
