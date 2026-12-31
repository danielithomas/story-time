//! Stitching a book's scenes into one manuscript, and writing it out. Markdown, Word and EPUB need
//! nothing else installed: a Word document is in standard manuscript format, for submissions
//! (`submission.rs`), and an EPUB is an e-book to read (`epub.rs`). The other formats are pandoc's.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process::Stdio;
use std::sync::LazyLock;

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;

use crate::config::Config;
use crate::epub;
use crate::project::{Book, Form, Scene};
use crate::submission;
use crate::text::yaml_escape;
use crate::words::prose;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Docx,
    Epub,
    Html,
    Pdf,
}

impl Format {
    pub const ALL: [Format; 5] = [
        Format::Docx,
        Format::Epub,
        Format::Pdf,
        Format::Html,
        Format::Markdown,
    ];

    /// Also the file extension.
    pub fn key(self) -> &'static str {
        match self {
            Format::Markdown => "md",
            Format::Docx => "docx",
            Format::Epub => "epub",
            Format::Html => "html",
            Format::Pdf => "pdf",
        }
    }

    pub fn from_key(key: &str) -> Option<Format> {
        Format::ALL
            .into_iter()
            .find(|format| format.key().eq_ignore_ascii_case(key))
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Markdown => "Markdown",
            Format::Docx => "Word document",
            Format::Epub => "E-book (EPUB)",
            Format::Html => "Web page",
            Format::Pdf => "PDF",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            Format::Markdown => "One plain-text file",
            Format::Docx => "Standard manuscript format, for editors and agents",
            Format::Epub => "For reading on a phone, tablet or e-reader",
            Format::Html => "For a web browser. Needs pandoc installed",
            Format::Pdf => "Needs pandoc and LaTeX, or save the Word document as a PDF",
        }
    }
}

/// A book's scenes ready to be set out: the placed ones, in the order the contents list them, with
/// notes-to-self removed. Unplaced scenes, scenes with no words yet, and the chapters and parts
/// they leave empty are left out.
pub struct Manuscript {
    pub parts: Vec<Part>,
    /// Whether the contents divide the book into parts, even if some are empty.
    pub has_parts: bool,
    pub chapters: usize,
    pub scenes: usize,
    pub words: usize,
    /// Placed scenes left out because they have no words yet.
    pub skipped: Vec<String>,
}

pub struct Part {
    pub title: Option<String>,
    pub chapters: Vec<Chapter>,
}

pub struct Chapter {
    pub heading: String,
    /// Whether the writer gave it a title, rather than leaving it to be numbered.
    pub titled: bool,
    /// Each scene's Markdown.
    pub scenes: Vec<String>,
}

/// The scene break between the scenes of a chapter.
const SCENE_BREAK: &str = "***";

impl Manuscript {
    pub fn of(book: &Book) -> Result<Manuscript> {
        let contents = book.contents()?;
        let mut manuscript = Manuscript {
            parts: Vec::new(),
            has_parts: contents.has_parts(),
            chapters: 0,
            scenes: 0,
            words: 0,
            skipped: Vec::new(),
        };
        for part in &contents.parts {
            let mut chapters = Vec::new();
            for chapter in &part.chapters {
                let mut scenes = Vec::new();
                for scene in &chapter.scenes {
                    if scene.words == 0 {
                        manuscript.skipped.push(scene.note.name.clone());
                    } else {
                        scenes.push(scene_text(scene));
                        manuscript.words += scene.words;
                    }
                }
                if !scenes.is_empty() {
                    manuscript.scenes += scenes.len();
                    chapters.push(Chapter {
                        heading: chapter.heading(),
                        titled: chapter.title.is_some(),
                        scenes,
                    });
                }
            }
            if !chapters.is_empty() {
                manuscript.chapters += chapters.len();
                manuscript.parts.push(Part {
                    title: part.title.clone(),
                    chapters,
                });
            }
        }
        Ok(manuscript)
    }

    /// Whether it's read straight through as an e-book, as a short story is, with only a break
    /// between its chapters: they have no titles, and it's no longer than that, whatever its
    /// `form` says. (Every scene starts as an untitled chapter, until it's put in one.)
    pub fn reads_through(&self, book: &Book) -> bool {
        let mut chapters = self.parts.iter().flat_map(|part| &part.chapters);
        !self.has_parts
            && !chapters.any(|chapter| chapter.titled)
            && !book.form().is_some_and(Form::is_long)
            && !Form::for_length(self.words as u64).is_long()
    }

    /// The manuscript as one Markdown file: a heading for each part and chapter, and a scene break
    /// between the scenes of a chapter.
    pub fn markdown(&self, title: &str, author: Option<&str>) -> String {
        let mut out = format!("---\ntitle: \"{}\"\n", yaml_escape(title));
        if let Some(author) = author {
            out.push_str(&format!("author: \"{}\"\n", yaml_escape(author)));
        }
        out.push_str("---\n\n");
        let chapter_heading = if self.has_parts { "##" } else { "#" };
        for part in &self.parts {
            if let Some(title) = &part.title {
                out.push_str(&format!("# {title}\n\n"));
            }
            for chapter in &part.chapters {
                out.push_str(&format!("{chapter_heading} {}\n\n", chapter.heading));
                out.push_str(&chapter.scenes.join(&format!("\n{SCENE_BREAK}\n\n")));
                out.push('\n');
            }
        }
        format!("{}\n", out.trim_end())
    }
}

/// A scene's prose, without the title heading its note opens with: the contents give the
/// manuscript its headings.
pub(crate) fn scene_text(scene: &Scene) -> String {
    let text = prose(&scene.note.body);
    let mut lines = text.trim().lines().peekable();
    if lines.peek().is_some_and(|line| line.starts_with("# ")) {
        lines.next();
    }
    paragraphs(lines.collect::<Vec<_>>().join("\n").trim())
}

static STRUCTURAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:#{1,6}\s|>|\||(?:[-*+]|\d+[.)])\s)").unwrap());
/// What can go on in the indented lines after it: a list item or a footnote.
static CONTINUED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:(?:[-*+]|\d+[.)])\s|\[\^[^\]]+\]:)").unwrap());

/// Obsidian shows every line break, but Markdown joins adjacent lines into one paragraph. In
/// fiction a line break almost always means a new paragraph, so consecutive prose lines are
/// separated with a blank line; lists, quotes, tables and headings are left alone. A paragraph
/// indented by hand, as on a typewriter, loses its indent, which Markdown would take for code.
/// Runs of blank lines (often left where comments were removed) collapse to one.
fn paragraphs(text: &str) -> String {
    let mut continued = false;
    let lines: Vec<&str> = text
        .lines()
        .map(|line| {
            let indented = line.starts_with([' ', '\t']);
            if line.trim().is_empty() || (indented && continued) {
                return line;
            }
            let line = line.trim_start();
            continued = CONTINUED.is_match(line);
            line
        })
        .collect();
    let is_prose = |line: &str| {
        !line.trim().is_empty() && !line.starts_with([' ', '\t']) && !STRUCTURAL.is_match(line)
    };
    let mut out = String::with_capacity(text.len() + lines.len());
    for (i, line) in lines.iter().enumerate() {
        if line.trim().is_empty() && (out.is_empty() || out.ends_with("\n\n")) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
        if lines
            .get(i + 1)
            .is_some_and(|next| is_prose(line) && is_prose(next))
        {
            out.push('\n');
        }
    }
    out
}

/// Writes `book` as a manuscript in `format` at `out`. A Word document is in standard manuscript
/// format, for sending to editors and agents, and an EPUB is set as an e-book; the others have a
/// plain title block. Refused if the book's contents have no scenes with words in them yet.
pub fn write(book: &Book, config: &Config, format: Format, out: &Path) -> Result<Manuscript> {
    let manuscript = Manuscript::of(book)?;
    if manuscript.scenes == 0 {
        bail!(
            "{} has no scenes with words in them in its contents yet",
            book.title()
        );
    }
    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let markdown = || manuscript.markdown(&book.title(), config.author.as_deref());
    match format {
        Format::Markdown => save(out, markdown().as_bytes())?,
        Format::Docx => {
            let details = submission::Details::of(config);
            save(out, &submission::document(book, &manuscript, &details)?)?;
        }
        Format::Epub => {
            let details = epub::Details::of(config);
            save(out, &epub::document(book, &manuscript, &details)?)?;
        }
        Format::Html | Format::Pdf => pandoc(&markdown(), out, format)?,
    }
    Ok(manuscript)
}

fn save(out: &Path, content: &[u8]) -> Result<()> {
    fs::write(out, content).map_err(|e| {
        // Word keeps the document it has open to itself (ERROR_SHARING_VIOLATION).
        if cfg!(windows) && e.raw_os_error() == Some(32) {
            anyhow!(
                "{} is open in another program, such as Word: close it there and try again",
                out.display()
            )
        } else {
            anyhow!(e).context(format!("writing {}", out.display()))
        }
    })
}

/// Has pandoc write the manuscript to `out`.
fn pandoc(markdown: &str, out: &Path, format: Format) -> Result<()> {
    let mut pandoc = match crate::system::command("pandoc")
        .args(["--from", "markdown", "--standalone", "--output"])
        .arg(out)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            bail!(
                "making {} needs pandoc, a free program that isn't on this computer \
                 (https://pandoc.org). A Word document or an e-book needs nothing else installed",
                match format {
                    Format::Html => "a web page",
                    _ => "a PDF",
                }
            )
        }
        Err(e) => return Err(e).context("starting pandoc"),
    };
    pandoc
        .stdin
        .take()
        .context("pandoc stdin")?
        .write_all(markdown.as_bytes())
        .context("sending the manuscript to pandoc")?;
    let result = pandoc.wait_with_output().context("waiting for pandoc")?;
    if !result.status.success() {
        bail!(
            "pandoc failed: {}",
            String::from_utf8_lossy(&result.stderr).trim()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;
    use crate::contents::Place;
    use crate::note::set_section;
    use crate::project::Form;
    use crate::scaffold::{NewBook, NewProject, add_scene, create_project};
    use crate::structures::FREEFORM;
    use chrono::NaiveDate;
    use tempfile::TempDir;

    #[test]
    fn separates_prose_lines_only() {
        let text = "First line.\nSecond line.\n\n\n\n- item one\n- item two\n> quoted\n> more\n*Italic opening.*\nNext.\n***\nAfter the break.";
        assert_eq!(
            paragraphs(text),
            "First line.\n\nSecond line.\n\n- item one\n- item two\n> quoted\n> more\n*Italic opening.*\n\nNext.\n\n***\n\nAfter the break.\n"
        );
    }

    #[test]
    fn a_paragraph_indented_by_hand_is_still_a_paragraph() {
        assert_eq!(
            paragraphs(
                "\tShe landed.\n\tIt rained.\n\n    Then:\n- one\n  - within\n\n  more\nDone."
            ),
            "She landed.\n\nIt rained.\n\nThen:\n- one\n  - within\n\n  more\nDone.\n"
        );
    }

    #[test]
    fn follows_the_contents() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let today = NaiveDate::from_ymd_opt(2026, 11, 6).unwrap();
        let spec = NewProject {
            world: None,
            book: NewBook {
                title: "Sample Story",
                form: Form::ShortStory,
                target: None,
                structure: &FREEFORM,
                premise: None,
            },
        };
        let (project, book) = create_project(&vault, &spec, today).unwrap();
        for (name, place) in [
            ("Arrival", Place::End),
            ("First Light", Place::Chapter(0)),
            ("Empty", Place::Chapter(0)),
            ("Night", Place::End),
            ("Aside", Place::Unplaced),
        ] {
            let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
            add_scene(&vault, &project, &book, name, place, today).unwrap();
        }
        for (name, text) in [
            ("arrival", "# Arrival\n\nShe landed.\nIt rained."),
            ("first-light", "Dawn came. %% too short? %%"),
            ("night", "Dark."),
            ("aside", "Not in the book."),
        ] {
            fs::write(
                book.scenes_dir().join(format!("{name}.md")),
                format!("---\nstatus: draft\n---\n{text}\n"),
            )
            .unwrap();
        }
        let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
        let built = Manuscript::of(&book).unwrap();
        assert_eq!(
            built.markdown(&book.title(), Some("A. Writer")),
            "---\ntitle: \"Sample Story\"\nauthor: \"A. Writer\"\n---\n\n# Chapter 1\n\nShe landed.\n\nIt rained.\n\n***\n\nDawn came.\n\n# Chapter 2\n\nDark.\n"
        );
        assert_eq!((built.chapters, built.scenes, built.words), (2, 3, 7));
        assert_eq!(built.skipped, ["empty"]);

        let content = fs::read_to_string(&book.note.path).unwrap();
        let parts = "### Part One\n\n- The Landing\n  - [[arrival|Arrival]]\n- [[first-light]]\n\n### Part Two\n\n- [[night]]";
        let lines: Vec<String> = parts.lines().map(String::from).collect();
        fs::write(&book.note.path, set_section(&content, "Contents", &lines)).unwrap();
        let book = Book::load(&book.dir, &project.slug).unwrap().unwrap();
        assert_eq!(
            Manuscript::of(&book).unwrap().markdown(&book.title(), None),
            "---\ntitle: \"Sample Story\"\n---\n\n# Part One\n\n## The Landing\n\nShe landed.\n\nIt rained.\n\n## Chapter 1\n\nDawn came.\n\n# Part Two\n\n## Chapter 2\n\nDark.\n"
        );
    }

    #[test]
    fn formats_round_trip() {
        for format in Format::ALL {
            assert_eq!(Format::from_key(format.key()), Some(format));
        }
    }
}
