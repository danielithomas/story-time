//! One function per subcommand: call into the core, then print for a person to read.

use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::{Datelike, Days, NaiveDateTime};
use story_time_core::backup;
use story_time_core::check::{self, BIBLE};
use story_time_core::compile::{self, Format};
use story_time_core::config::{FORMAT, META_DIR, UserConfig};
use story_time_core::contents::Place;
use story_time_core::example;
use story_time_core::git;
use story_time_core::history::History;
use story_time_core::ideas;
use story_time_core::ignored::IGNORED_FILE;
use story_time_core::import::{self, Choices, Kind, NewImport, Plan, Role};
use story_time_core::rename;
use story_time_core::scaffold::{self, NewBook, NewProject, NewResearch, Step};
use story_time_core::scratchpad::{self, Scratchpad};
use story_time_core::search;
use story_time_core::structures::Structure;
use story_time_core::sync;
use story_time_core::timeline;
use story_time_core::upgrade;
use story_time_core::vault::{Measured, canonical};
use story_time_core::words::plain_text;
use story_time_core::{Book, Form, NoteKind, Scene, Vault};

use crate::json;
use crate::output::{Align, Table, bar, percent, plural, signed, thousands, wrap};
use crate::reports;

pub fn init(root: &Path, force: bool, example: bool, now: NaiveDateTime) -> Result<()> {
    let root = canonical(root).with_context(|| format!("{} not found", root.display()))?;
    let steps = scaffold::init_vault(&root, force)?;
    let vault = Vault::open(&root)?;
    println!("Bookshelf: {}", root.display());
    for step in &steps {
        let (verb, path) = match step {
            Step::Created(path) => ("created", path),
            Step::Updated(path) => ("updated", path),
            Step::Kept(path) => ("kept   ", path),
        };
        println!("  {verb}  {}", vault.display(path));
    }
    if steps
        .iter()
        .any(|step| matches!(step, Step::Created(path) if path.ends_with("templates.json")))
    {
        println!(
            "\nObsidian's Templates plugin now reads from the templates folder (restart Obsidian if it is open)."
        );
    }
    if example {
        let dir = example::add_example(&vault, now)?;
        println!(
            "\nAdded {}/, an example world with a short book whose scenes explain how story-time \
             works. Delete the folder when you're done with it.",
            vault.display(&dir)
        );
    }
    Ok(())
}

pub fn backup(vault: &Vault, now: NaiveDateTime) -> Result<()> {
    let folder = backup::folder(vault, UserConfig::load()?.backup_folder().as_deref())?;
    match backup::back_up(vault, &folder, now)? {
        Some(copy) => println!("Backed up to {}", copy.display()),
        None => println!(
            "Nothing has changed since the last backup, in {}",
            folder.display()
        ),
    }
    Ok(())
}

pub fn upgrade(vault: &Vault, dry_run: bool, now: NaiveDateTime) -> Result<()> {
    let plan = upgrade::plan(vault)?;
    let shown = |path: &Path| vault.display(path);
    println!("Upgrading {} to format {FORMAT}", vault.root.display());
    for world in &plan.worlds {
        println!(
            "  {}/ becomes a world with one book, {}/",
            shown(&world.from),
            shown(world.book.parent().unwrap_or(&world.book))
        );
        println!("    create  {}", shown(&world.note));
        println!("    create  {}", shown(&world.timeline));
    }
    for (from, to) in &plan.moves {
        println!("    move    {} → {}", shown(from), shown(to));
    }
    for path in &plan.replaced {
        println!(
            "    replace {} (unchanged since story-time 0.1)",
            shown(path)
        );
    }
    println!("    update  the config, Obsidian's templates folder, and links to notes that moved");
    if dry_run {
        println!("\nNothing was changed. Run `story-time upgrade` to make these changes.");
        return Ok(());
    }
    let backup = upgrade::apply(vault, &plan, now)?;
    println!(
        "\nUpgraded. The bookshelf as it was is in {}.",
        shown(&backup)
    );
    if plan.moves.iter().any(|(_, to)| {
        to.file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with("old-"))
    }) {
        println!(
            "Templates you had changed are kept as templates/old-*.md: copy what you want into the new ones."
        );
    }
    Ok(())
}

pub fn new(
    vault: &Vault,
    world: Option<&str>,
    book: &NewBook,
    from_idea: Option<Option<String>>,
    now: NaiveDateTime,
) -> Result<()> {
    let idea = from_idea.map(|name| name.unwrap_or_else(|| book.title.to_string()));
    let spec = NewProject { world, book: *book };
    let (project, created) = scaffold::start_project(vault, &spec, idea.as_deref(), now)?;
    let slug = &project.slug;
    println!("Created {slug}/");
    println!("  {slug}.md  the project note: the world and its books, in order");
    println!("  bible/  characters/, locations/, world/ and the timeline, shared by every book");
    print_book(&created, book);
    if idea.is_some() {
        println!(
            "\nCopied the premise from {} and linked the idea to the project.",
            vault.display(&vault.ideas_path())
        );
    }
    println!("\nNext: story-time add scene \"Scene title\" -p {slug}");
    Ok(())
}

pub fn new_book(
    vault: &Vault,
    cwd: &Path,
    project: &str,
    book: &NewBook,
    now: NaiveDateTime,
) -> Result<()> {
    let project = vault.find_project(Some(project), cwd)?;
    let created = scaffold::start_book(vault, &project, book, now)?;
    println!("Added {} to {}/", created.title(), project.slug);
    print_book(&created, book);
    println!(
        "\nNext: story-time add scene \"Scene title\" -p {} -b {}",
        project.slug, created.slug
    );
    Ok(())
}

fn print_book(book: &Book, spec: &NewBook) {
    let slug = &book.slug;
    let target = book.target().unwrap_or(spec.form.default_target());
    println!("  books/{slug}/");
    println!("    {slug}.md       book note: logline, premise, contents, status and target");
    println!(
        "    {slug}-flow.md  story flow: {} for about {} words",
        spec.structure.name,
        thousands(target as i64)
    );
    println!("    scenes/");
}

/// The book to make from a Word document, where the writer has said.
pub struct Wanted<'a> {
    pub title: Option<&'a str>,
    pub world: Option<&'a str>,
    pub project: Option<&'a str>,
    pub form: Option<Form>,
    pub target: Option<u64>,
    pub structure: &'static Structure,
}

/// Reads `--as heading-1=part` and the like.
pub fn import_choices(roles: &[String], no_title_page: bool) -> Result<Choices> {
    let mut choices = Choices {
        no_title_page,
        ..Choices::default()
    };
    for given in roles {
        let change = given.split_once('=').and_then(|(kind, role)| {
            let kind = Kind::from_key(kind.trim())?;
            let role = Role::from_key(role.trim())?;
            kind.roles().contains(&role).then_some((kind, role))
        });
        let (kind, role) = change.with_context(|| {
            format!(
                "--as {given} isn't a change it can make. Give a kind of line that --dry-run \
                 lists and what it should be, as in heading-1=part"
            )
        })?;
        choices.kinds.insert(kind, role);
    }
    Ok(choices)
}

pub fn import(
    vault: &Vault,
    cwd: &Path,
    file: &Path,
    choices: &Choices,
    wanted: &Wanted,
    dry_run: bool,
    now: NaiveDateTime,
) -> Result<()> {
    let plan = Plan::of(&cwd.join(file), choices)?;
    let title = wanted.title.unwrap_or(&plan.title);
    if dry_run {
        print_split(&plan, title);
        println!("\nNothing was made. Run it again without --dry-run to make the book.");
        return Ok(());
    }
    let project = wanted
        .project
        .map(|name| vault.find_project(Some(name), cwd));
    let project = project.transpose()?;
    let new = NewImport {
        title,
        project: project.as_ref(),
        world: wanted.world,
        form: wanted.form.unwrap_or(plan.form()),
        target: wanted.target,
        structure: wanted.structure,
    };
    let made = import::import(vault, &cwd.join(file), &plan.hash, choices, &new, now)?;
    println!(
        "Made {title} in {}/, with {} and {} words. They don't count as written today.",
        vault.display(&made.book.dir),
        plural(made.scenes as u64, "scene", "scenes"),
        thousands(made.words as i64)
    );
    print_left(&plan);
    println!(
        "\nNext: story-time outline {} -b {}",
        made.project.slug, made.book.slug
    );
    Ok(())
}

/// How a document would split, and what each kind of line in it does.
fn print_split(plan: &Plan, title: &str) {
    println!("{title}: {} words", thousands(plan.words as i64));
    if let Some(page) = &plan.title_page {
        println!("\n  {} (left out of the contents)", page.name);
    }
    for part in &plan.parts {
        println!();
        if let Some(title) = &part.title {
            println!("  {title}");
        }
        for chapter in &part.chapters {
            let number = chapter.number.unwrap_or_default();
            let numbered = format!("Chapter {number}");
            println!("    {}", chapter.title.as_ref().unwrap_or(&numbered));
            for scene in &chapter.scenes {
                println!("      {} ({})", scene.name, thousands(scene.words as i64));
            }
        }
    }
    if !plan.kinds.is_empty() {
        println!("\nDivided by (change one with --as KIND=ROLE):");
        let mut table = Table::new(&[
            ("Kind", Align::Left),
            ("Role", Align::Left),
            ("Lines", Align::Right),
            ("Such as", Align::Left),
        ]);
        for divider in &plan.kinds {
            table.row(vec![
                divider.kind.key(),
                divider.role.key().to_string(),
                divider.count.to_string(),
                divider.examples.join(", "),
            ]);
        }
        table.print(2);
    }
    print_left(plan);
}

fn print_left(plan: &Plan) {
    let notes = plan.notes();
    if !notes.is_empty() {
        println!();
    }
    for line in notes.iter().flat_map(|note| wrap(note, 80)) {
        println!("{line}");
    }
}

#[allow(clippy::too_many_arguments)]
pub fn add(
    vault: &Vault,
    cwd: &Path,
    kind: NoteKind,
    name: &str,
    project: Option<&str>,
    book: Option<&str>,
    place: Place,
    now: NaiveDateTime,
) -> Result<()> {
    let project = vault.find_project(project, cwd)?;
    let note = if kind == NoteKind::Scene {
        let book = project.find_book(book, cwd)?;
        let note = scaffold::add_scene(vault, &project, &book, name, place, now.date())?;
        println!("Created {}", vault.display(&note.path));
        let title = book.title();
        match place {
            Place::Unplaced => println!("It is unplaced: {title}'s contents don't list it yet."),
            Place::End => {
                println!("Listed at the end of {title}'s contents, as a chapter of its own.")
            }
            Place::Chapter(n) => println!(
                "Listed at the end of chapter {} in {title}'s contents.",
                n + 1
            ),
        }
        note
    } else {
        if place != Place::End {
            bail!("--chapter and --unplaced are for scenes");
        }
        let note = scaffold::add_note(vault, &project, kind, name, now.date())?;
        println!("Created {}", vault.display(&note.path));
        note
    };
    if let Some(other) = note.same_name {
        eprintln!(
            "Note: {} has the same name, so Obsidian links to that name may go to either note.",
            vault.display(&other)
        );
    }
    Ok(())
}

pub fn stats_all(vault: &Vault, now: NaiveDateTime, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::stats(vault, &vault.root, None, now)?);
    }
    let (measured, history) = vault.snapshot(now)?;
    if measured.is_empty() {
        println!("No books yet. Start one with: story-time new \"Title\"");
        return Ok(());
    }
    let mut table = Table::new(&[
        ("Book", Align::Left),
        ("World", Align::Left),
        ("Status", Align::Left),
        ("Form", Align::Left),
        ("Scenes", Align::Right),
        ("Words", Align::Right),
        ("Target", Align::Right),
        ("Progress", Align::Left),
    ]);
    for Measured {
        project,
        book,
        contents,
        words,
    } in &measured
    {
        let target = book.target();
        let (title, world) = (book.title(), project.title());
        table.row(vec![
            title.clone(),
            if world == title { String::new() } else { world },
            book.status().unwrap_or_default(),
            book.form()
                .map(|form| form.label().to_string())
                .unwrap_or_default(),
            contents.scenes().count().to_string(),
            thousands(*words as i64),
            target.map(|t| thousands(t as i64)).unwrap_or_default(),
            target
                .map(|t| {
                    format!(
                        "{} {}",
                        bar(*words as f64 / t as f64, 20),
                        percent(*words, t)
                    )
                })
                .unwrap_or_default(),
        ]);
    }
    println!();
    table.print(2);
    let total = measured.iter().map(|m| m.words).sum();
    println!();
    println!(
        "  {} in all · {} today of a {}-word goal · {}",
        plural(total, "word", "words"),
        signed(history.written_on(now.date(), None)),
        thousands(vault.config.daily_goal as i64),
        streak(history.streak(now.date())),
    );
    Ok(())
}

pub fn stats_project(
    vault: &Vault,
    cwd: &Path,
    query: &str,
    now: NaiveDateTime,
    json: bool,
) -> Result<()> {
    if json {
        return json::print(&reports::stats(vault, cwd, Some(query), now)?);
    }
    let project = vault.find_project(Some(query), cwd)?;
    let (measured, history) = vault.snapshot(now)?;
    let books: Vec<Measured> = measured
        .into_iter()
        .filter(|m| m.project.slug == project.slug)
        .collect();
    if books.is_empty() {
        println!(
            "\n  {} has no books yet. Add one with: story-time new \"Title\" --in {}",
            project.title(),
            project.slug
        );
    }
    for measured in &books {
        book_stats(vault, measured, &history, now);
    }
    let bible = BIBLE
        .iter()
        .map(|kind| {
            let count = project.notes(*kind)?.len() as u64;
            Ok(match kind {
                NoteKind::Character => plural(count, "character", "characters"),
                NoteKind::Location => plural(count, "location", "locations"),
                _ => plural(count, "world note", "world notes"),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    println!(
        "\n  World bible of {}: {}",
        project.title(),
        bible.join(" · ")
    );
    let scratchpad = Scratchpad::of_project(&project)?;
    let research = scratchpad::research(&project.research_dir())?;
    println!(
        "  Scratchpad: {}, {} · Research: {}",
        plural(scratchpad.notes.len() as u64, "note", "notes"),
        plural(scratchpad.words, "word", "words"),
        plural(research.len() as u64, "note", "notes"),
    );
    Ok(())
}

fn book_stats(vault: &Vault, measured: &Measured, history: &History, now: NaiveDateTime) {
    let Measured {
        project,
        book,
        contents,
        words,
    } = measured;
    let words = *words;
    println!("\n  {}", book.title());
    let details: Vec<String> = [
        book.status(),
        book.form().map(|form| form.label().to_string()),
        Some(project.genre().join(", ")).filter(|genre| !genre.is_empty()),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !details.is_empty() {
        println!("  {}", details.join(" · "));
    }
    println!();
    if contents.scenes().next().is_none() && contents.chapters().next().is_none() {
        println!(
            "  No scenes yet. Add one with: story-time add scene \"Title\" -p {} -b {}",
            project.slug, book.slug
        );
    } else {
        let mut table = Table::new(&[
            ("Chapter", Align::Left),
            ("Scene", Align::Left),
            ("Status", Align::Left),
            ("POV", Align::Left),
            ("Words", Align::Right),
        ]);
        let row = |first: String, scene: &Scene| {
            vec![
                first,
                scene.title(),
                scene.status().unwrap_or_default(),
                scene.pov().unwrap_or_default(),
                thousands(scene.words as i64),
            ]
        };
        let blank = || vec![String::new(); 5];
        for part in &contents.parts {
            if let Some(title) = &part.title {
                let mut heading = blank();
                heading[0] = title.to_uppercase();
                table.row(heading);
            }
            for chapter in &part.chapters {
                if chapter.scenes.is_empty() {
                    let mut empty = blank();
                    empty[0] = chapter.heading();
                    empty[1] = "(no scenes yet)".to_string();
                    table.row(empty);
                }
                for (i, scene) in chapter.scenes.iter().enumerate() {
                    let first = if i == 0 {
                        chapter.heading()
                    } else {
                        String::new()
                    };
                    table.row(row(first, scene));
                }
            }
        }
        for (i, scene) in contents.unplaced.iter().enumerate() {
            let first = if i == 0 {
                "Unplaced".to_string()
            } else {
                String::new()
            };
            table.row(row(first, scene));
        }
        let mut total = blank();
        total[1] = "Total".to_string();
        total[4] = thousands(words as i64);
        table.row(total);
        table.print(2);
    }
    println!();

    if let Some(target) = book.target() {
        let left = target.saturating_sub(words);
        let remaining = if left == 0 {
            "target reached".to_string()
        } else {
            format!("{} to go", thousands(left as i64))
        };
        println!(
            "  Progress     {} {} of {} ({remaining})",
            bar(words as f64 / target as f64, 20),
            percent(words, target),
            thousands(target as i64)
        );
        if let Some(deadline) = book.deadline() {
            let days_left = (deadline - now.date()).num_days();
            if days_left > 0 && left > 0 {
                let per_day = left.div_ceil(days_left as u64);
                println!(
                    "  Deadline     {deadline} · {} left · {} a day",
                    plural(days_left as u64, "day", "days"),
                    plural(per_day, "word", "words")
                );
            } else if left > 0 {
                println!("  Deadline     {deadline} has passed");
            }
        }
    }
    let placed = contents.placed_words();
    if placed > 0 {
        let form = Form::for_length(placed);
        println!(
            "  Length       {} territory ({})",
            form.label(),
            form.range()
        );
        let pages = placed.div_ceil(vault.config.words_per_page.max(1));
        let minutes = placed.div_ceil(vault.config.reading_wpm.max(1));
        println!(
            "  Manuscript   about {} · {} to read",
            plural(pages, "page", "pages"),
            duration(minutes)
        );
    }
    if !contents.unplaced.is_empty() {
        println!(
            "  Unplaced     {} · {}, not in the manuscript",
            plural(contents.unplaced.len() as u64, "scene", "scenes"),
            plural(words - placed, "word", "words")
        );
    }
    println!(
        "  Today        {} words",
        signed(history.written_on(now.date(), Some(&book.log_key())))
    );
}

pub fn outline(
    vault: &Vault,
    cwd: &Path,
    project: Option<&str>,
    book: Option<&str>,
    json: bool,
) -> Result<()> {
    if json {
        return json::print(&reports::outline(vault, cwd, project, book)?);
    }
    let project = vault.find_project(project, cwd)?;
    let book = project.find_book(book, cwd)?;
    let contents = book.contents()?;
    println!("\n  {}: outline\n", book.title());
    if contents.scenes().next().is_none() && contents.chapters().next().is_none() {
        println!("  No scenes yet.");
        return Ok(());
    }
    for part in &contents.parts {
        if let Some(title) = &part.title {
            println!("  {}\n", title.to_uppercase());
        }
        for chapter in &part.chapters {
            println!("  {}", chapter.heading());
            if chapter.scenes.is_empty() {
                println!("    (no scenes yet)");
            }
            for scene in &chapter.scenes {
                print_scene(scene);
            }
            println!();
        }
    }
    if !contents.unplaced.is_empty() {
        println!("  Unplaced (not in the contents)");
        for scene in &contents.unplaced {
            print_scene(scene);
        }
        println!();
    }
    Ok(())
}

pub fn timeline(
    vault: &Vault,
    cwd: &Path,
    project: Option<&str>,
    book: Option<&str>,
    json: bool,
) -> Result<()> {
    if json {
        return json::print(&reports::timeline(vault, cwd, project, book)?);
    }
    let project = vault.find_project(project, cwd)?;
    let book = book
        .map(|book| project.find_book(Some(book), cwd))
        .transpose()?;
    let mut world = timeline::timeline(&project)?;
    if let Some(book) = &book {
        world.keep_book(&book.slug);
    }
    let several_books = book.is_none() && project.books()?.len() > 1;
    let title = book
        .as_ref()
        .map_or_else(|| project.title(), |book| book.title());
    println!("\n  {title}: in the order things happen\n");
    if world.placed.is_empty() && world.undated.is_empty() {
        println!("  No scenes or events yet.");
        return Ok(());
    }
    let shorten = |text: &str| {
        let text = plain_text(text);
        if text.chars().count() > 60 {
            format!("{}…", text.chars().take(59).collect::<String>().trim_end())
        } else {
            text
        }
    };
    let name = |what: &timeline::What| match what {
        timeline::What::Event { text } => shorten(text),
        timeline::What::Scene(scene) => scene.name.clone(),
    };
    let told = |what: &timeline::What| match what {
        timeline::What::Event { .. } => "(timeline)".to_string(),
        timeline::What::Scene(scene) => match (&scene.told, several_books) {
            (None, _) => "not in the contents".to_string(),
            (Some(told), true) => format!("{} {}", scene.book_title, told.position),
            (Some(told), false) => format!("{} · {}", told.position, told.chapter),
        },
    };
    if world.placed.is_empty() {
        println!("  Nothing has a time yet.");
    } else {
        let mut table = Table::new(&[
            ("When", Align::Left),
            ("What", Align::Left),
            ("Told", Align::Left),
        ]);
        for placed in &world.placed {
            let mut what = name(&placed.entry.what);
            if let timeline::What::Scene(_) = &placed.entry.what
                && let Some(when) = &placed.entry.when
                && !when.eq_ignore_ascii_case(&placed.at)
            {
                what = format!("{what} (\"{}\")", shorten(when));
            }
            let at = if placed.time.approximate {
                format!("~{}", placed.at)
            } else {
                placed.at.clone()
            };
            table.row(vec![at, what, told(&placed.entry.what)]);
        }
        table.print(2);
    }

    // Where a book's telling goes back in time.
    let mut back = Vec::new();
    for placed in world.placed.iter().filter(|placed| placed.back) {
        let timeline::What::Scene(scene) = &placed.entry.what else {
            continue;
        };
        let Some(told) = &scene.told else { continue };
        let before = world
            .placed
            .iter()
            .filter_map(|other| match &other.entry.what {
                timeline::What::Scene(other) if other.book == scene.book => {
                    other.told.as_ref().map(|t| (t.position, other))
                }
                _ => None,
            })
            .filter(|(position, _)| *position < told.position)
            .max_by_key(|(position, _)| *position);
        if let Some((position, other)) = before {
            let which = if position + 1 == told.position {
                "told just before it"
            } else {
                "the last scene before it with a time"
            };
            back.push(format!(
                "{} (scene {}) happens before {} (scene {position}), {which}.",
                scene.name, told.position, other.name
            ));
        }
    }
    if !back.is_empty() {
        println!("\n  Told out of order");
        for line in back {
            for (i, line) in wrap(&line, 72).into_iter().enumerate() {
                println!("{}{line}", if i == 0 { "    " } else { "      " });
            }
        }
    }

    if !world.undated.is_empty() {
        println!("\n  Not on the timeline");
        for undated in &world.undated {
            let mut what = name(&undated.entry.what);
            match &undated.entry.what {
                timeline::What::Event { .. } => what.push_str(" (timeline)"),
                timeline::What::Scene(_) => {
                    if let Some(when) = &undated.entry.when {
                        what = format!("{what} (\"{}\")", shorten(when));
                    }
                }
            }
            let line = format!("{what}: {}", undated.reason);
            for (i, line) in wrap(&line, 72).into_iter().enumerate() {
                println!("{}{line}", if i == 0 { "    " } else { "      " });
            }
        }
    }
    println!();
    Ok(())
}

fn print_scene(scene: &Scene) {
    let facts: Vec<String> = [
        scene.status(),
        scene.pov(),
        scene.location(),
        scene.when(),
        Some(plural(scene.words as u64, "word", "words")),
    ]
    .into_iter()
    .flatten()
    .collect();
    println!("    {}  [{}]", scene.title(), facts.join(" · "));
    let synopsis = scene
        .synopsis()
        .unwrap_or_else(|| "(no synopsis yet)".to_string());
    for line in wrap(&synopsis, 70) {
        println!("      {line}");
    }
}

pub fn today(vault: &Vault, now: NaiveDateTime, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::today(vault, now)?);
    }
    let (measured, history) = vault.snapshot(now)?;
    let day = now.date();
    let written = history.written_on(day, None);
    let goal = vault.config.daily_goal;
    let progress = written.max(0) as u64;
    println!("\n  {}", day.format("%A %-d %B %Y"));
    println!(
        "  {} words  {}  {} of your {}-word goal{}",
        signed(written),
        bar(
            if goal > 0 {
                progress as f64 / goal as f64
            } else {
                0.0
            },
            20
        ),
        percent(progress, goal),
        thousands(goal as i64),
        if goal > 0 && progress >= goal {
            " ✓"
        } else {
            ""
        },
    );
    let mut table = Table::new(&[("", Align::Left), ("", Align::Right)]);
    let books = measured.iter().map(|m| (m.book.title(), m.book.log_key()));
    let scratchpads = vault
        .scratchpads()?
        .into_iter()
        .map(|scratchpad| (scratchpad.title(), scratchpad.log_key()));
    for (title, key) in books.chain(scratchpads) {
        let words = history.written_on(day, Some(&key));
        if words != 0 {
            table.row(vec![title, signed(words)]);
        }
    }
    table.print(4);
    println!("  {}", streak(history.streak(day)));
    if history.daily(None).keys().all(|logged| *logged >= day) {
        println!(
            "\n  The log starts today. Words written from now on are counted each time you run"
        );
        println!(
            "  stats, today or history, so run one after each session, or schedule `story-time snapshot`."
        );
    }
    Ok(())
}

pub fn sync(vault: &Vault, now: NaiveDateTime) -> Result<()> {
    if !vault.config.keep_history {
        bail!(
            "this bookshelf doesn't keep a history. Turn on Keep a history in the app's Settings, \
             or set `keep_history = true` in .story-time/config.toml"
        );
    }
    vault.snapshot(now)?;
    match git::commit(vault)? {
        Some(commit) => println!("Recorded: {}.", commit.message),
        None => println!("Nothing new to record."),
    }
    let Some(address) = sync::address(vault) else {
        return Ok(());
    };
    let synced = sync::sync(vault)?;
    let brought = if synced.changed.is_empty() {
        String::new()
    } else {
        format!(
            ", bringing in changes to {}",
            plural(synced.changed.len() as u64, "file", "files")
        )
    };
    println!("Synced with {address}{brought}.");
    let waiting = sync::waiting(vault)?;
    if !waiting.is_empty() {
        let names: Vec<String> = waiting
            .iter()
            .map(|waiting| vault.display(&waiting.path))
            .collect();
        println!(
            "Changed here and on another computer, so this computer's version was kept: {}. \
             Open {} in Story Time to choose which version to keep.",
            names.join(", "),
            if names.len() == 1 { "it" } else { "each" }
        );
    }
    Ok(())
}

pub fn backfill(vault: &Vault, now: NaiveDateTime, dry_run: bool) -> Result<()> {
    let filled = git::backfill(vault, now, !dry_run)?;
    let left_out = || {
        if filled.skipped > 0 {
            println!(
                "Left out {}, from before story-time set up or upgraded the bookshelf.",
                plural(filled.skipped as u64, "earlier day", "earlier days")
            );
        }
    };
    let (Some(first), Some(last)) = (filled.days.first(), filled.days.last()) else {
        println!("The git history has no commits of this bookshelf to read.");
        left_out();
        return Ok(());
    };
    let from = if first.year() == last.year() {
        first.format("%-d %B")
    } else {
        first.format("%-d %B %Y")
    };
    println!(
        "Read {} of git history, from {from} to {}.",
        plural(filled.days.len() as u64, "day", "days"),
        last.format("%-d %B %Y")
    );
    left_out();
    if filled.changed.is_empty() {
        println!("The writing log already has everything in it.");
        return Ok(());
    }
    let shown = |words: i64| {
        if words == 0 {
            "·".to_string()
        } else {
            signed(words)
        }
    };
    println!();
    println!("  {:<15}  {:>7}  {:>7}", "Words written", "was", "now");
    for (day, was, is) in &filled.changed {
        println!(
            "  {:<15}  {:>7}  {:>7}",
            day.format("%a %e %b %Y").to_string(),
            shown(*was),
            shown(*is)
        );
    }
    println!();
    let days = plural(filled.changed.len() as u64, "day", "days");
    if dry_run {
        println!("{days} would change. Nothing was added (--dry-run).");
    } else {
        println!("Filled in the writing log: {days} changed.");
    }
    Ok(())
}

pub fn history(vault: &Vault, days: u32, now: NaiveDateTime, json: bool) -> Result<()> {
    let (_, history) = vault.snapshot(now)?;
    let daily = history.daily(None);
    let goal = vault.config.daily_goal as i64;
    let today = now.date();
    let range: Vec<_> = (0..u64::from(days))
        .rev()
        .filter_map(|back| today.checked_sub_days(Days::new(back)))
        .collect();
    let written: Vec<i64> = range
        .iter()
        .map(|day| daily.get(day).copied().unwrap_or(0))
        .collect();
    if json {
        return json::print(&json::history(vault.config.daily_goal, &range, &written));
    }
    let scale = written.iter().copied().max().unwrap_or(0).max(goal).max(1) as f64;
    println!();
    for (day, words) in range.iter().zip(&written) {
        let shown = if *words == 0 {
            "·".to_string()
        } else {
            signed(*words)
        };
        let mark = if goal > 0 && *words >= goal {
            " ✓"
        } else {
            ""
        };
        println!(
            "  {}  {shown:>7}  {}{mark}",
            day.format("%a %e %b"),
            bar(*words as f64 / scale, 30)
        );
    }
    let total: i64 = written.iter().sum();
    let active = written.iter().filter(|words| **words > 0).count() as u64;
    let best = written.iter().copied().max().unwrap_or(0).max(0);
    println!();
    println!(
        "  {} over {} · wrote on {} of them · best {} · goal {}",
        plural(total.max(0) as u64, "word", "words"),
        plural(u64::from(days), "day", "days"),
        active,
        thousands(best),
        thousands(goal),
    );
    Ok(())
}

/// `-` means the text comes from standard input.
fn text_or_stdin(text: &str) -> Result<String> {
    if text != "-" {
        return Ok(text.to_string());
    }
    io::read_to_string(io::stdin()).context("reading standard input")
}

pub fn scrap_add(
    vault: &Vault,
    cwd: &Path,
    text: &str,
    project: Option<&str>,
    source: Option<&str>,
    now: NaiveDateTime,
) -> Result<()> {
    let text = text_or_stdin(text)?;
    if text.trim().is_empty() {
        bail!("there is no text to keep");
    }
    let project = project
        .map(|query| vault.find_project(Some(query), cwd))
        .transpose()?;
    let added = scaffold::add_scrap(vault, project.as_ref(), &text, source, now)?;
    println!("Created {}", vault.display(&added.path));
    Ok(())
}

pub fn research_add(
    vault: &Vault,
    cwd: &Path,
    project: Option<&str>,
    research: &NewResearch,
    text: Option<&str>,
    now: NaiveDateTime,
) -> Result<()> {
    let text = text.map(text_or_stdin).transpose()?;
    let project = project
        .map(|query| vault.find_project(Some(query), cwd))
        .transpose()?;
    let research = NewResearch {
        text: text.as_deref(),
        ..*research
    };
    let added = scaffold::add_research(vault, project.as_ref(), &research, now.date())?;
    println!("Created {}", vault.display(&added.path));
    if let Some(other) = added.same_name {
        eprintln!(
            "Note: {} has the same name, so Obsidian links to that name may go to either note.",
            vault.display(&other)
        );
    }
    Ok(())
}

pub fn ideas(vault: &Vault, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::ideas(vault)?);
    }
    let entries = ideas::list_ideas(&ideas::read(vault)?);
    if entries.is_empty() {
        println!("No ideas yet. Capture one with: story-time idea \"Name: description\"");
        return Ok(());
    }
    let projects = vault.projects()?;
    let mut section = None;
    for idea in &entries {
        if section != Some(&idea.section) {
            println!("\n  {}", idea.section);
            section = Some(&idea.section);
        }
        let started = idea
            .project
            .as_ref()
            .and_then(|slug| projects.iter().find(|project| project.slug == *slug))
            .map(|project| format!("  → {}", project.title()))
            .unwrap_or_default();
        println!("    {}{started}", idea.text);
    }
    println!();
    Ok(())
}

pub fn idea(vault: &Vault, text: &str, non_fiction: bool) -> Result<()> {
    let section = if non_fiction {
        "Non-Fiction"
    } else {
        "Fiction"
    };
    ideas::capture(vault, section, text)?;
    println!(
        "Added to {} under {section}.",
        vault.display(&vault.ideas_path())
    );
    Ok(())
}

pub fn check(vault: &Vault, cwd: &Path, project: Option<&str>, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::check(vault, cwd, project)?);
    }
    let project = vault.find_project(project, cwd)?;
    let report = check::check(vault, &project)?;
    println!("\n  World bible check: {}\n", project.title());
    let ignored = || {
        if !report.ignored.is_empty() {
            println!(
                "\n  {} not shown, as you chose: see the end of Check in the \
                 Story Time app,\n  or {}.",
                plural(report.ignored.len() as u64, "suggestion", "suggestions"),
                vault.display(&vault.root.join(META_DIR).join(IGNORED_FILE))
            );
        }
    };
    if report.is_clean() {
        println!("  Nothing to report.");
        ignored();
        return Ok(());
    }
    if !report.conflicts.is_empty() {
        println!("  Times that seem to disagree:");
        for conflict in &report.conflicts {
            println!("    {}", conflict.describe());
        }
        println!();
    }
    for (heading, links) in [
        (
            "Linked, but no note by that name yet:",
            &report.undocumented,
        ),
        (
            "Links that could mean more than one note (Obsidian may open the wrong one):",
            &report.ambiguous_links,
        ),
        (
            "Links by a note's name rather than its file name (Obsidian can't follow them):",
            &report.alias_links,
        ),
    ] {
        if links.is_empty() {
            continue;
        }
        println!("  {heading}");
        let mut table = Table::new(&[("Link", Align::Left), ("Linked from", Align::Left)]);
        for (target, sources) in links {
            table.row(vec![
                target.clone(),
                sources.iter().cloned().collect::<Vec<_>>().join(", "),
            ]);
        }
        table.print(4);
        println!();
    }
    if !report.broken_entries.is_empty() {
        println!("  In a list of books or a book's contents, but not one of its books or scenes:");
        let mut table = Table::new(&[("Entry", Align::Left), ("Listed in", Align::Left)]);
        for (target, sources) in &report.broken_entries {
            table.row(vec![
                target.clone(),
                sources.iter().cloned().collect::<Vec<_>>().join(", "),
            ]);
        }
        table.print(4);
        println!();
    }
    if !report.not_on_page.is_empty() {
        println!(
            "  Documented, but not on the page yet (no scene mentions the name, title or an alias):"
        );
        let mut table = Table::new(&[("Kind", Align::Left), ("Note", Align::Left)]);
        for (kind, name) in &report.not_on_page {
            table.row(vec![kind.key().to_string(), name.clone()]);
        }
        table.print(4);
        println!();
    }
    if !report.near_misses.is_empty() {
        println!("  Spellings close to a world-bible name (typos?):");
        let mut table = Table::new(&[
            ("Word", Align::Left),
            ("Close to", Align::Left),
            ("In", Align::Left),
        ]);
        for miss in &report.near_misses {
            let close = if miss.case_only {
                format!("{} (capitals differ)", miss.term)
            } else if miss.term == miss.name {
                miss.term.clone()
            } else {
                format!("{} ({})", miss.term, miss.name)
            };
            let scenes = miss.scenes.iter().cloned().collect::<Vec<_>>().join(", ");
            table.row(vec![miss.word.clone(), close, scenes]);
        }
        table.print(4);
        println!(
            "    A spelling that's meant stops being flagged once it's one of the note's aliases.\n"
        );
    }
    if !report.copies.is_empty() {
        println!("  Notes with two versions, because cloud storage kept a second copy:");
        let mut table = Table::new(&[("Note", Align::Left), ("Second copy", Align::Left)]);
        for copy in &report.copies {
            table.row(vec![vault.display(&copy.note), vault.display(&copy.path)]);
        }
        table.print(4);
        println!(
            "    The copies aren't counted or compiled. Open the note in the Story Time app to \
             compare the two\n    and choose, or put them together yourself and delete the copy.\n"
        );
    }
    for (heading, renames) in [
        ("Names that aren't kebab-case:", &report.misnamed),
        (
            "File names that no longer match the note's name:",
            &report.drifted,
        ),
    ] {
        if renames.is_empty() {
            continue;
        }
        println!("  {heading}");
        let mut table = Table::new(&[("File", Align::Left), ("Rename to", Align::Left)]);
        for (path, name) in renames {
            table.row(vec![vault.display(path), name.clone()]);
        }
        table.print(4);
        println!("    A note can be renamed to match with `story-time rename <file>`.\n");
    }
    for (label, scenes) in [
        (
            "Listed more than once in the contents (only the first counts)",
            &report.repeated,
        ),
        ("Scenes without a status", &report.without_status),
        ("Scenes without a synopsis", &report.without_synopsis),
        ("Empty scenes", &report.empty_scenes),
    ] {
        if !scenes.is_empty() {
            let names: Vec<&str> = scenes.iter().map(|scene| scene.name.as_str()).collect();
            println!("  {label}: {}", names.join(", "));
        }
    }
    if !report.unreadable_frontmatter.is_empty() {
        println!(
            "\n  Files with a mistake in them, so they can't be read (for a note, in its properties):"
        );
        for (path, error) in &report.unreadable_frontmatter {
            println!("    {}: {error}", vault.display(path));
        }
    }
    ignored();
    Ok(())
}

pub fn notes(vault: &Vault, cwd: &Path, project: Option<&str>, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::notes(vault, cwd, project)?);
    }
    let project = project
        .map(|query| vault.find_project(Some(query), cwd))
        .transpose()?;
    let listed = search::notes(vault, project.as_ref())?;
    if listed.is_empty() {
        println!("No notes yet.");
        return Ok(());
    }
    let mut table = Table::new(&[
        ("Kind", Align::Left),
        ("Name", Align::Left),
        ("Path", Align::Left),
    ]);
    for note in &listed {
        table.row(vec![
            note.placed.kind.to_string(),
            note.name.clone(),
            vault.display(&note.path),
        ]);
    }
    println!();
    table.print(2);
    println!("\n  {}", plural(listed.len() as u64, "note", "notes"));
    Ok(())
}

pub fn search(
    vault: &Vault,
    cwd: &Path,
    query: &str,
    project: Option<&str>,
    json: bool,
) -> Result<()> {
    if json {
        return json::print(&reports::search(vault, cwd, query, project)?);
    }
    let project = project
        .map(|query| vault.find_project(Some(query), cwd))
        .transpose()?;
    let found = search::search(vault, query, project.as_ref())?;
    if found.is_empty() {
        println!("No note has all of: {query}");
        return Ok(());
    }
    for hit in &found {
        println!(
            "\n  {}  ({} · {})",
            hit.note.name,
            hit.note.placed.kind,
            vault.display(&hit.note.path)
        );
        for excerpt in &hit.excerpts {
            println!("    {}", excerpt.text);
        }
    }
    println!("\n  {}", plural(found.len() as u64, "note", "notes"));
    Ok(())
}

pub fn show(vault: &Vault, cwd: &Path, note: &str, json: bool) -> Result<()> {
    if json {
        return json::print(&reports::show(vault, cwd, note)?);
    }
    let path = search::find(vault, cwd, note)?;
    let (_, content) = search::read(vault, &path)?;
    print!("{content}");
    if !content.ends_with('\n') {
        println!();
    }
    Ok(())
}

pub fn rename(vault: &Vault, cwd: &Path, note: &str, name: Option<&str>) -> Result<()> {
    let path = rename::find(vault, cwd, note)?;
    let old_name = story_time_core::note::Note::load(&path)?.title();
    let renamed = rename::rename(vault, &path, name)?;
    let file = vault.display(&renamed.path);
    if renamed.path == path && renamed.name == old_name {
        println!("Nothing to rename: {file} already matches its name, {old_name}.");
        return Ok(());
    }
    if renamed.name == old_name {
        println!("Renamed {} to {file}.", vault.display(&path));
    } else {
        println!("Renamed {old_name} to {}: {file}.", renamed.name);
    }
    if renamed.links > 0 {
        println!(
            "Updated {} in {}.",
            plural(renamed.links as u64, "link", "links"),
            plural(renamed.notes as u64, "note", "notes")
        );
    }
    if let Some(other) = renamed.same_name {
        println!(
            "{} has the same file name, so bare links to it may open either note in Obsidian.",
            vault.display(&other)
        );
    }
    Ok(())
}

pub fn compile(
    vault: &Vault,
    cwd: &Path,
    project: Option<&str>,
    book: Option<&str>,
    format: Format,
    output: Option<PathBuf>,
) -> Result<()> {
    let project = vault.find_project(project, cwd)?;
    let book = project.find_book(book, cwd)?;
    let out = output.unwrap_or_else(|| {
        vault
            .build_dir()
            .join(&project.slug)
            .join(format!("{}.{}", book.slug, format.key()))
    });
    let manuscript = compile::write(&book, &vault.config, format, &out)?;
    println!(
        "Compiled {} ({}, {}) into {}",
        plural(manuscript.chapters as u64, "chapter", "chapters"),
        plural(manuscript.scenes as u64, "scene", "scenes"),
        plural(manuscript.words as u64, "word", "words"),
        out.display()
    );
    if !manuscript.skipped.is_empty() {
        println!(
            "Left out, as they have no words yet: {}",
            manuscript.skipped.join(", ")
        );
    }
    Ok(())
}

fn streak(days: u32) -> String {
    match days {
        0 => "no current streak".to_string(),
        1 => "1-day streak".to_string(),
        n => format!("{n}-day streak"),
    }
}

fn duration(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}
