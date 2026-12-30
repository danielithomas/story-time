//! `story-time`: organise, measure and compile the stories on a bookshelf of Markdown files.

mod commands;
mod json;
mod mcp;
mod output;
mod reports;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::Result;
use chrono::Local;
use clap::builder::{PossibleValue, PossibleValuesParser};
use clap::{Args, Parser, Subcommand};
use story_time_core::compile::Format;
use story_time_core::contents::Place;
use story_time_core::scaffold::{NewBook, NewResearch};
use story_time_core::structures::STRUCTURES;
use story_time_core::{Form, NoteKind, Vault};

use crate::output::thousands;

#[derive(Parser)]
#[command(
    name = "story-time",
    version,
    about = "Organise, measure and compile the stories on a bookshelf: a folder of Markdown files, which Obsidian can open too."
)]
struct Cli {
    /// The bookshelf folder. Defaults to the nearest folder holding .story-time or .obsidian,
    /// then to `bookshelf` in ~/.config/story-time/config.toml.
    #[arg(
        long,
        alias = "vault",
        value_name = "PATH",
        global = true,
        env = "STORY_TIME_BOOKSHELF"
    )]
    bookshelf: Option<PathBuf>,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set up a bookshelf: config, note templates, and the folder for Obsidian's Templates plugin.
    Init {
        /// Replace existing templates with the built-in versions.
        #[arg(long)]
        force: bool,
        /// Add an example world with one short book whose scenes explain how story-time works.
        #[arg(long)]
        example: bool,
    },
    /// Start a book: in a new project (a world, with its world bible), or with --in, in an
    /// existing one.
    New {
        /// The book's title; its folder is named after it ("Sample Story" → sample-story).
        title: String,
        /// Name the new project's world, if it isn't the book's title.
        #[arg(long, conflicts_with = "in_project")]
        world: Option<String>,
        /// Add the book to this existing project (slug or title) instead of starting a new one.
        #[arg(long = "in", value_name = "PROJECT")]
        in_project: Option<String>,
        #[arg(long, default_value = "novel", value_parser = form_values())]
        form: String,
        /// Target length in words. Defaults to a typical length for the form.
        #[arg(long)]
        target: Option<u64>,
        /// How to lay out the story flow note.
        #[arg(long, default_value = "three-act", value_parser = structure_values())]
        structure: String,
        /// Copy the premise from the idea with this name in the ideas file (default: the title),
        /// and link the idea to the new project. Put this after the title.
        #[arg(long, value_name = "IDEA", conflicts_with = "in_project")]
        from_idea: Option<Option<String>>,
    },
    /// Make a book from writing you already have in a Word document (.docx), split into chapters
    /// and scenes by its headings, scene breaks, blank lines or page breaks. Look at the split
    /// first with --dry-run. The document is never changed, and its words don't count as written
    /// today.
    Import {
        /// The Word document.
        file: PathBuf,
        /// The book's title (default: the document's own).
        #[arg(long)]
        title: Option<String>,
        /// Name the new project's world, if it isn't the book's title.
        #[arg(long, conflicts_with = "in_project")]
        world: Option<String>,
        /// Add the book to this existing project (slug or title) instead of starting a new one.
        #[arg(long = "in", value_name = "PROJECT")]
        in_project: Option<String>,
        /// The kind of book (default: a novel if it has chapters, or else by its length).
        #[arg(long, value_parser = form_values())]
        form: Option<String>,
        /// Target length in words. Defaults to a typical length for the form.
        #[arg(long)]
        target: Option<u64>,
        /// How to lay out the story flow note.
        #[arg(long, default_value = "three-act", value_parser = structure_values())]
        structure: String,
        /// Change what a kind of line does, as in `--as heading-1=part`. --dry-run lists the kinds
        /// the document has. Each can be a part, chapter, scene or text.
        #[arg(long = "as", value_name = "KIND=ROLE")]
        roles: Vec<String>,
        /// Treat what stands before the first chapter as the start of the book, not a title page.
        #[arg(long)]
        no_title_page: bool,
        /// Show the split without making anything.
        #[arg(long)]
        dry_run: bool,
    },
    /// Add a scene to a book, or a character, location or world note to a project's world bible.
    Add {
        #[arg(value_parser = kind_values())]
        kind: String,
        /// The note's name.
        name: String,
        /// Project slug or title (default: the project you are in, or the only one).
        #[arg(short, long)]
        project: Option<String>,
        /// For a scene, the book (default: the book you are in, or the project's only one).
        #[arg(short, long)]
        book: Option<String>,
        /// Add the scene to the end of this chapter in the book's contents, counting from 1.
        /// Without it, the scene goes at the end of the contents as a chapter of its own.
        #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
        chapter: Option<u32>,
        /// Leave the scene out of the book's contents, to place it later.
        #[arg(long, conflicts_with = "chapter")]
        unplaced: bool,
    },
    /// Word counts and progress for every book, or scene by scene for one project's books.
    Stats {
        project: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// Each scene's status, point of view and synopsis, chapter by chapter: a corkboard for the
    /// terminal.
    Outline {
        project: Option<String>,
        /// The book (default: the book you are in, or the project's only one).
        #[arg(short, long)]
        book: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// The world's scenes and timeline events in the order they happen, with where each scene is
    /// told, the places the telling goes back in time, and what can't be placed yet.
    Timeline {
        project: Option<String>,
        /// Show only this book's scenes, with the world's events (default: every book's).
        #[arg(short, long)]
        book: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// Words written today against your daily goal, and your writing streak.
    Today {
        #[command(flatten)]
        output: Output,
    },
    /// Words written per day.
    History {
        #[arg(long, default_value_t = 14)]
        days: u32,
        #[command(flatten)]
        output: Output,
    },
    /// Record word counts without printing anything (for cron jobs or git hooks).
    Snapshot,
    /// Record the bookshelf's changes in its history, for a bookshelf that keeps one
    /// (`keep_history = true` in its config, or Keep a history in the app's Settings), and sync
    /// with other computers if it has a sync address (the git remote `origin`).
    Sync,
    /// Fill in the writing log from the bookshelf's git history, so days written while story-time
    /// wasn't running still count. Filling in again adds nothing.
    Backfill {
        /// Show which days would change without adding to the writing log.
        #[arg(long)]
        dry_run: bool,
    },
    /// List the ideas in the ideas file, with the project each became.
    Ideas {
        #[command(flatten)]
        output: Output,
    },
    /// Capture an idea in the ideas file.
    Idea {
        /// The idea, written as "Name: description". Quotes are optional.
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// File it under Non-Fiction instead of Fiction.
        #[arg(long)]
        non_fiction: bool,
    },
    /// Keep a fragment in a scratchpad: the bookshelf's, or with --project, a world's. Scratchpad
    /// words count towards the daily goal but towards no book.
    Scrap {
        #[command(subcommand)]
        action: ScrapAction,
    },
    /// Keep research: what is true in the real world, with its source. Research isn't counted.
    Research {
        #[command(subcommand)]
        action: ResearchAction,
    },
    /// Find world-bible gaps: links to notes that don't exist yet, notes that never appear on the
    /// page, contents that don't match the scenes, and scenes missing a status or synopsis.
    Check {
        project: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// List the notes on the bookshelf, or in one project, with what each is.
    Notes {
        /// Only this project's notes (slug or title).
        #[arg(short, long)]
        project: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// Find the notes that have every word searched for, in any case, in their name, text or
    /// properties. A "quoted phrase" counts as one. Notes named by the words come first.
    Search {
        /// The words to look for.
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
        /// Only this project's notes (slug or title).
        #[arg(short, long)]
        project: Option<String>,
        #[command(flatten)]
        output: Output,
    },
    /// Print a note as written.
    Show {
        /// The note: its name, its file name, or the path to it.
        note: String,
        #[command(flatten)]
        output: Output,
    },
    /// Rename a scene, character, location, world note or research note: its name, its file name
    /// and every link to it change together.
    Rename {
        /// The note: its name, its file name, or the path to it.
        note: String,
        /// Its new name. Without one, it keeps its name and its file is renamed to match, as
        /// `check` suggests for a file name that no longer matches.
        name: Option<String>,
    },
    /// Convert a bookshelf from story-time 0.1's layout to the current one, after copying it into
    /// .story-time/backups/.
    Upgrade {
        /// List the changes without making them.
        #[arg(long)]
        dry_run: bool,
    },
    /// Back up the bookshelf now, as a zip with the copies the desktop app makes each day: in
    /// Story Time's data folder, or `backup_folder` in ~/.config/story-time/config.toml.
    Backup,
    /// Stitch the scenes a book's contents list into one manuscript.
    Compile {
        project: Option<String>,
        /// The book (default: the book you are in, or the project's only one).
        #[arg(short, long)]
        book: Option<String>,
        #[arg(long, default_value = "md", value_parser = format_values())]
        format: String,
        /// Where to write it (default: .story-time/build/<project>/<book>.<format> on the bookshelf).
        #[arg(short, long)]
        output: Option<PathBuf>,
    },
    /// Serve an agent through the Model Context Protocol, on standard input and output. It can
    /// capture notes, add research, and list, search and read the bookshelf, but nothing it
    /// offers writes or changes the story.
    Mcp,
}

/// How a report is printed.
#[derive(Args)]
struct Output {
    /// Print JSON instead, for scripts and other programs.
    #[arg(long)]
    json: bool,
}

#[derive(Subcommand)]
enum ScrapAction {
    /// Capture a note, named by the time of capture. Its text is kept exactly as given.
    Add {
        /// The text, or - to read it from standard input.
        #[arg(required = true, num_args = 1..)]
        text: Vec<String>,
        /// Put it in this project's scratchpad (slug or title) instead of the bookshelf's.
        #[arg(short, long)]
        project: Option<String>,
        /// Where it came from, such as `dictation`.
        #[arg(long)]
        source: Option<String>,
    },
}

#[derive(Subcommand)]
enum ResearchAction {
    /// Add a research note named after its subject.
    Add {
        /// What it is about: the note's name.
        name: String,
        /// Put it in this project's research (slug or title) instead of the bookshelf's.
        #[arg(short, long)]
        project: Option<String>,
        /// Where it came from: a URL or citation.
        #[arg(long)]
        source: Option<String>,
        /// What it says, or - to read it from standard input. Without it, the note starts from
        /// the template.
        #[arg(long)]
        text: Option<String>,
        /// An agent wrote it: the note opens with a callout asking the writer to check it against
        /// its source.
        #[arg(long)]
        agent: bool,
    },
}

fn form_values() -> PossibleValuesParser {
    PossibleValuesParser::new(Form::ALL.map(|form| {
        PossibleValue::new(form.key()).help(format!(
            "{}, {} (default target {})",
            form.label(),
            form.range(),
            thousands(form.default_target() as i64)
        ))
    }))
}

fn structure_values() -> PossibleValuesParser {
    PossibleValuesParser::new(
        STRUCTURES.map(|s| PossibleValue::new(s.key).help(format!("{}: {}", s.name, s.summary))),
    )
}

fn kind_values() -> PossibleValuesParser {
    PossibleValuesParser::new(
        NoteKind::ALL.map(|kind| PossibleValue::new(kind.key()).help(kind.describe())),
    )
}

fn format_values() -> PossibleValuesParser {
    PossibleValuesParser::new(Format::ALL.map(|format| {
        PossibleValue::new(format.key()).help(format!("{}. {}", format.name(), format.describe()))
    }))
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("story-time: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: Cli) -> Result<()> {
    let cwd = env::current_dir()?;
    // Before 0.3 the bookshelf was called a vault, and the old variable still works.
    let bookshelf = cli
        .bookshelf
        .or_else(|| env::var_os("STORY_TIME_VAULT").map(PathBuf::from));
    let now = Local::now().naive_local();
    if let Command::Init { force, example } = cli.command {
        return commands::init(&bookshelf.unwrap_or(cwd), force, example, now);
    }
    let vault = Vault::discover(bookshelf.as_deref(), &cwd)?;
    if let Command::Mcp = cli.command {
        return mcp::serve(&vault.root);
    }
    if let Command::Upgrade { dry_run } = cli.command {
        return commands::upgrade(&vault, dry_run, now);
    }
    vault.config.ensure_current()?;
    // Values below were validated by clap's possible-values parsers.
    match cli.command {
        Command::Init { .. } | Command::Upgrade { .. } | Command::Mcp => {
            unreachable!("handled above")
        }
        Command::New {
            title,
            world,
            in_project,
            form,
            target,
            structure,
            from_idea,
        } => {
            let form = Form::from_key(&form).expect("validated form");
            let structure =
                story_time_core::structures::find(&structure).expect("validated structure");
            let book = NewBook {
                title: &title,
                form,
                target,
                structure,
                premise: None,
            };
            match in_project {
                Some(project) => commands::new_book(&vault, &cwd, &project, &book, now),
                None => commands::new(&vault, world.as_deref(), &book, from_idea, now),
            }
        }
        Command::Import {
            file,
            title,
            world,
            in_project,
            form,
            target,
            structure,
            roles,
            no_title_page,
            dry_run,
        } => {
            let wanted = commands::Wanted {
                title: title.as_deref(),
                world: world.as_deref(),
                project: in_project.as_deref(),
                form: form.map(|form| Form::from_key(&form).expect("validated form")),
                target,
                structure: story_time_core::structures::find(&structure)
                    .expect("validated structure"),
            };
            let choices = commands::import_choices(&roles, no_title_page)?;
            commands::import(&vault, &cwd, &file, &choices, &wanted, dry_run, now)
        }
        Command::Add {
            kind,
            name,
            project,
            book,
            chapter,
            unplaced,
        } => {
            let kind = NoteKind::from_key(&kind).expect("validated kind");
            let place = match (chapter, unplaced) {
                (_, true) => Place::Unplaced,
                (Some(n), _) => Place::Chapter(n as usize - 1),
                (None, false) => Place::End,
            };
            commands::add(
                &vault,
                &cwd,
                kind,
                &name,
                project.as_deref(),
                book.as_deref(),
                place,
                now,
            )
        }
        Command::Stats {
            project: None,
            output,
        } => commands::stats_all(&vault, now, output.json),
        Command::Stats {
            project: Some(project),
            output,
        } => commands::stats_project(&vault, &cwd, &project, now, output.json),
        Command::Outline {
            project,
            book,
            output,
        } => commands::outline(
            &vault,
            &cwd,
            project.as_deref(),
            book.as_deref(),
            output.json,
        ),
        Command::Timeline {
            project,
            book,
            output,
        } => commands::timeline(
            &vault,
            &cwd,
            project.as_deref(),
            book.as_deref(),
            output.json,
        ),
        Command::Today { output } => commands::today(&vault, now, output.json),
        Command::History { days, output } => commands::history(&vault, days, now, output.json),
        Command::Ideas { output } => commands::ideas(&vault, output.json),
        Command::Snapshot => vault.snapshot(now).map(drop),
        Command::Sync => commands::sync(&vault, now),
        Command::Backfill { dry_run } => commands::backfill(&vault, now, dry_run),
        Command::Backup => commands::backup(&vault, now),
        Command::Idea { text, non_fiction } => commands::idea(&vault, &text.join(" "), non_fiction),
        Command::Scrap {
            action:
                ScrapAction::Add {
                    text,
                    project,
                    source,
                },
        } => commands::scrap_add(
            &vault,
            &cwd,
            &text.join(" "),
            project.as_deref(),
            source.as_deref(),
            now,
        ),
        Command::Research {
            action:
                ResearchAction::Add {
                    name,
                    project,
                    source,
                    text,
                    agent,
                },
        } => commands::research_add(
            &vault,
            &cwd,
            project.as_deref(),
            &NewResearch {
                name: &name,
                source: source.as_deref(),
                text: None,
                by_agent: agent,
            },
            text.as_deref(),
            now,
        ),
        Command::Check { project, output } => {
            commands::check(&vault, &cwd, project.as_deref(), output.json)
        }
        Command::Notes { project, output } => {
            commands::notes(&vault, &cwd, project.as_deref(), output.json)
        }
        Command::Search {
            query,
            project,
            output,
        } => commands::search(
            &vault,
            &cwd,
            &query.join(" "),
            project.as_deref(),
            output.json,
        ),
        Command::Show { note, output } => commands::show(&vault, &cwd, &note, output.json),
        Command::Rename { note, name } => commands::rename(&vault, &cwd, &note, name.as_deref()),
        Command::Compile {
            project,
            book,
            format,
            output,
        } => {
            let format = Format::from_key(&format).expect("validated format");
            commands::compile(
                &vault,
                &cwd,
                project.as_deref(),
                book.as_deref(),
                format,
                output,
            )
        }
    }
}
