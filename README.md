# story-time

Write, organise, measure and compile stories kept as Markdown in a folder you choose. Two front ends share one core:

- **Story Time**, a desktop app for writing (`apps/desktop`, built with Tauri)
- **`story-time`**, a command-line tool (`crates/cli`)

Your stories live on a **bookshelf**: a folder of plain Markdown files with a few properties (YAML frontmatter). The files are the source of truth. story-time reads them and writes ordinary Markdown back. It keeps no database and no format of its own, so you can stop using it at any time. A bookshelf can live in git, on OneDrive, or anywhere else a folder can.

Obsidian can open a bookshelf as a vault, and an existing Obsidian vault works as a bookshelf.

## Install

Download the installer for your system from the [releases](https://github.com/danielithomas/story-time/releases). That is all most people need: the desktop app does everything the command does.

The installers aren't signed with a paid certificate, so Windows and macOS ask you to confirm the first time:

- **Windows:** if SmartScreen says "Windows protected your PC", choose **More info**, then **Run anyway**.
- **macOS:** open Story Time once and close the warning. Then in **System Settings → Privacy & Security**, scroll down, choose **Open Anyway**, and then **Open**. An app you [build yourself](#running-it) on your own Mac opens without this.

The `story-time` command is attached to each release too, as an archive for each system: unpack it and put `story-time` in a folder on your PATH. Or build it from source:

```sh
cargo install --path crates/cli     # installs the `story-time` binary to ~/.cargo/bin
```

Building needs Rust 1.90 or later. A Word manuscript or an EPUB e-book needs nothing else installed. [pandoc](https://pandoc.org) is optional; it is used only to compile to HTML or PDF (PDF also needs a LaTeX engine).

## Getting started

```sh
cd ~/stories
story-time init                                   # config, templates, Obsidian template folder
story-time new "Sample Story" --from-idea         # a project (a world) with its first book; premise from the ideas file
story-time add scene "Arrival"                    # books/sample-story/scenes/arrival.md, listed in the book's contents
story-time add character "Mara Chen"              # bible/characters/mara-chen.md
story-time new "Second Story" --in sample-story   # another book in the same world
story-time stats                                  # every book at a glance
```

### Finding the bookshelf

Commands use the first of:

1. `--bookshelf <path>`
2. the `STORY_TIME_BOOKSHELF` environment variable
3. the nearest folder at or above the current directory that holds `.story-time/` or `.obsidian/`
4. `bookshelf = "~/path/to/stories"` in `~/.config/story-time/config.toml`

Option 4 makes every command work from any directory, which helps if the bookshelf moves somewhere like `~/OneDrive/stories`.

## Commands

| Command | What it does |
|---|---|
| `init [--force] [--example]` | Writes `.story-time/config.toml`, the note templates in `templates/`, `.obsidian/templates.json` (pointing Obsidian's Templates plugin at that folder) and, in a git repository, a `.gitignore` entry for compiled output and a `.gitattributes` entry so git merges the writing log from two machines instead of reporting a conflict. Existing files are kept; `--force` replaces only the templates. `--example` adds `example-world/`, a world with a short book whose scenes explain how story-time works, and logs its words as a starting point so they don't count as written. Delete the folder when you're done with it. |
| `new "Title" [--world W \| --in PROJECT] [--form F] [--target N] [--structure S] [--from-idea [NAME]]` | Starts a book. On its own, creates a project: the world, with its project note and world bible (`bible/characters/`, `bible/locations/`, `bible/world/` and the timeline, `bible/<project>-timeline.md`), and the book in `books/<slug>/` with its book note, story flow and `scenes/`. The world takes the book's title unless `--world` names it; when the two would share a folder name, the project's gets `-world` (`sample-story-world/`). `--in` adds the book to an existing project instead. `--structure` lays out the flow note with beats and the word count each lands at (`three-act`, `save-the-cat`, `heros-journey`, `story-circle`, `kishotenketsu`, `freeform`). `--from-idea` copies the premise from the ideas file and appends a link to the new project, `→ [[sample-story-world|Sample Story]]`, to that idea. Nothing in the ideas file is removed or reworded. |
| `import FILE.docx [--title T] [--world W \| --in PROJECT] [--form F] [--target N] [--structure S] [--as KIND=ROLE] [--no-title-page] [--dry-run]` | Makes a book from a Word document, split into parts, chapters and scenes. See "Bringing in a Word document" below. `--dry-run` shows the split without making anything, with the kinds of line that divide the document; `--as heading-1=part` changes what a kind does (`part`, `chapter`, `scene` or `text`) and can be given more than once. |
| `add scene\|character\|location\|world "Name" [-p project] [-b book] [--chapter N \| --unplaced]` | Creates a note from its template: a scene in a book, or a character, location or world note in the project's world bible. It is named with the kebab-case form of the name, with the name itself as its first alias. A new scene is listed at the end of the book's contents as a chapter of its own; `--chapter N` adds it to the end of chapter N instead, and `--unplaced` leaves it out of the contents. |
| `stats [project] [--json]` | All books: world, status, form, scenes, words, progress to target. One project: for each of its books, its scenes chapter by chapter, progress, deadline pacing, length category, manuscript pages and reading time, and words today; then the size of its world bible, scratchpad and research. |
| `outline [project] [-b book] [--json]` | Each scene's status, POV, location, time, word count and synopsis, chapter by chapter, then the unplaced scenes: a corkboard for the terminal. |
| `timeline [project] [-b book] [--json]` | The world's scenes and the timeline note's events in the order they happen, each with its time as Story Time reads it and where the scene is told (its place in the book and its chapter). Then where a book's telling goes back in time, and what can't be placed yet, with the reason. `-b` shows one book's scenes, with the world's events. See "Times and the timeline" below. |
| `today [--json]` | Words written today against the daily goal, per book and scratchpad, plus your streak. |
| `history [--days N] [--json]` | Words written per day. |
| `snapshot` | Records word counts silently, for a cron job or git hook. |
| `sync` | For a bookshelf that keeps a history (`keep_history = true`, or **Keep a history** in the app's Settings), records its changes, the writing log's latest counts included, making its repository the first time, and syncs with your other computers if it has a git remote named `origin` (see "Keeping a history" and "Syncing with your other computers"). |
| `backfill [--dry-run]` | Fills in the writing log from the bookshelf's git history, so days written while story-time wasn't running count on the day they were written (see "The writing log"). Lists the days whose words change; `--dry-run` lists them and adds nothing. |
| `ideas [--json]` | Lists the ideas in the ideas file by heading, with the project each became. |
| `idea Name: description [--non-fiction]` | Appends an idea under `### Fiction` (or `### Non-Fiction`) in the ideas file, in the list style already there. |
| `scrap add TEXT\|- [-p project] [--source S]` | Keeps a fragment as a new note in the bookshelf's scratchpad, or with `-p` a project's, named by the time of capture (`2026-11-05-2109.md`). The text is stored exactly as given; `-` reads it from standard input. `--source` records where it came from, such as `dictation`. |
| `research add "Subject" [-p project] [--source S] [--text TEXT\|-] [--agent]` | Adds a research note to the bookshelf's `research/`, or with `-p` a project's, named like other notes. `--source` is a URL or citation. `--text` gives the note's text instead of the template's prompt (`-` reads it from standard input). `--agent` marks a note an agent wrote: it opens with a callout asking you to check it against its source. |
| `check [project] [--json]` | Suggestions, across all of a project's books: links to notes that don't exist yet, character, location and world notes whose name never appears in a scene, and scenes missing a status or synopsis. Notes with a second copy that OneDrive, Dropbox or the like kept. Spellings close to a world-bible name: a capitalised word in the scenes a typo away from a word of a name (*Marra* for *Mara*: one edit, or two for a name of eight letters or more), or differing from one only in its capitals (*Mckay* for *McKay*). A word the scenes also use in lower case counts as an ordinary word, and a spelling that's meant stops being flagged once it's one of the note's aliases. Times that seem to disagree: a character in two places at once, or a scene told before their birth or after their death ("Checking the times", under Conventions). Also entries in `## Books` or `## Contents` that aren't a book or scene there, scenes listed twice, links Obsidian can't follow to a single note, and file names that aren't kebab-case or no longer match the note's name (`rename` fixes a note's). What you've chosen to ignore in the app isn't listed, only counted. |
| `notes [-p project] [--json]` | Lists every note on the bookshelf, or with `-p` in one project, with what it is (scene, character, research, scrap and so on) and where it is. Templates aren't notes. |
| `search WORDS... [-p project] [--json]` | The notes that have every word, in any case, in their name, text or properties; a `"quoted phrase"` counts as one. Part of a word will do (`house` finds *lighthouse*), except for words of up to three letters, so `the landing` doesn't find every *their*. A property counts by what it says, not what it's called: `location` finds the word, not every scene with one. Notes named by the words come first, then those with the most of them in one line, each with the lines that have the most of them. |
| `show NOTE [--json]` | Prints a note as written. `NOTE` is its name, another of its names, its file name or its path; only notes on the bookshelf can be shown. `--json` gives its `properties` and `body` apart, with its words. |
| `rename NOTE ["New name"]` | Renames a scene, character, location, world note or research note: its name, its file name and every `[[link]]` to it across the bookshelf change together, so a scene keeps its place in its book's contents. Renaming a book's or world's own note renames the book or world: its folder, its story flow or timeline, and the links into it follow, and an idea that became the world gains a link to its new name, since the ideas file is only added to. A world named like one of its books takes `-world`, and a book or world without a permanent `id` is refused, since its writing log would lose track of it. `NOTE` is its name, file name or path. A link that showed the old name shows the new one; other link text is kept. A name another note of the same kind already has (in the same book, for a scene) is refused, and a file name another note in the project has gets a number (`mara-2.md`). Without a new name, the note keeps its name and its file is renamed to match, as `check` suggests. The ideas file and templates are never edited. |
| `backup` | Backs the bookshelf up now, as a zip beside the copies the desktop app makes: `<date>.zip` in a folder named after the bookshelf, in Story Time's data folder (`~/.local/share/story-time/backups/` on Linux) or the `backup_folder` set in `~/.config/story-time/config.toml`. Does nothing if nothing has changed since the last copy. See "Backups" below. |
| `compile [project] [-b book] [--format md\|docx\|epub\|html\|pdf] [-o path]` | The scenes a book's contents list, in order, as one manuscript minus notes-to-self: a heading for each part and chapter, and `***` between scenes. Unplaced scenes are left out. Defaults to `.story-time/build/<project>/<book>.<format>`. `--format docx` writes a Word document, with nothing else to install, in standard manuscript format for sending to editors and agents (after William Shunn's guide): Times New Roman 12-point, double-spaced, one-inch margins, indented paragraphs, your name and `contact` lines top left of the first page with the word count top right, then the title and byline, and `Surname / KEYWORD / page` at the top of every other page. A novel or novella gets a title page of its own and each chapter starts a new page a third of the way down; a shorter piece starts beneath its title, with a centred `#` between scenes. Italics, bold, quotes, lists, tables and footnotes come across as Word's own; `***`, `---` or a lone `#` inside a scene is a scene break too; straight quotes become curly, `word--word` a long dash, `...` an ellipsis. The paper is A4, or US Letter in the United States and Canada (set `paper` to choose). `--format epub` writes an e-book to read on a phone, tablet or e-reader, again with nothing else to install: a title page, a list of contents, and each part and chapter starting a new page, with the same formatting as the Word document, footnotes at the end of their chapter (many readers show them over the page), and a short line for a scene break. The font, its size and the colours are the reader's to choose. A short story whose chapters have no titles reads straight through, with breaks between them. Every export of a book carries the same identifier, so a reader can tell a newer draft from another book. |
| `upgrade [--dry-run]` | Converts a bookshelf from story-time 0.1's layout to the current one, after copying it into `.story-time/backups/<date-time>/`. `--dry-run` lists the changes without making them. See "Upgrading from 0.1" below. |
| `mcp` | Serves an agent through the Model Context Protocol, on standard input and output: it can capture notes, add research, and list, search and read the bookshelf, and nothing it offers changes the story. See "Working with agents". |

**JSON.** `stats`, `outline`, `timeline`, `today`, `history`, `check`, `ideas`, `notes`, `search` and `show` take `--json` and print what they report as JSON instead, for scripts and other programs: Obsidian's Shell Commands plugin, n8n, a dashboard. Keys are snake_case and stay stable, a value that isn't set is `null`, dates are `YYYY-MM-DD`, paths are relative to the bookshelf, and links in properties are given as the names they show (`"pov": "Mara Okafor"`). For example, `story-time stats --json` gives `{"date", "daily_goal", "written_today", "streak", "words", "books": [...]}`, each book with its `project`, `slug`, `title`, `id`, `status`, `form`, `target`, `deadline`, `scenes`, `words`, `placed_scenes`, `placed_words`, `progress` (0 to 1, or more once the target is reached) and `written_today`; `outline --json` gives the book's `parts`, each with `chapters` and their `scenes`, then the `unplaced` scenes; `timeline --json` gives the `units` times are written in, largest first, then what's `placed`, in order, each with its `kind` (`event` or `scene`), `name`, `path`, `book`, `told`, `chapter`, `when` as written, `at` as read, `approximate`, `back` (the telling goes back in time there) and `time` (each unit's value), and what's `undated`, with its `reason`; `check --json` gives each list `check` prints and `clean`; `notes --json` gives `notes`, each with its `path`, `name`, `aliases`, `kind`, `project` and `book`, and `search --json` the same for each of its `results`, with `matches` and `excerpts`.

Without a project argument, commands other than `stats`, `scrap`, `research`, `notes` and `search` use the project folder you are in, or the only project on the bookshelf; `scrap` and `research` use the bookshelf's own folders, and `notes` and `search` the whole bookshelf, unless given `-p`. Otherwise give its slug, title, or an unambiguous part of either (`stats sample`). Books work the same way with `-b`: the book folder you are in, else the project's only book.

## Conventions

**Projects and books.** A project is a world: a folder at the root of the bookshelf holding a note with the same name and `type: project`, such as `sample-world/sample-world.md`. Its world bible sits in `bible/` (`characters/`, `locations/`, `world/` and a timeline note) and is shared by every book set in it. Each book is a folder in `books/` with a note of the same name, a story flow (`<book>-flow.md`) and `scenes/`. The project note lists its books in order under `## Books`; story-time adds each new book there. `research`, `scratchpad` and `templates` are never projects. `docs/bookshelf-format.md` describes the full layout.

**Scratchpads, research and ideas.** A scratchpad is a writer's notebook, one note per fragment (`type: scrap`): the bookshelf's `scratchpad/` for fragments not tied to any world, and a project's `scratchpad/` for those that belong to its world but not yet to a book. Research (`type: research`, with its `source`) is what's true in the real world: a project's in `<project>/research/`, research for several worlds in the bookshelf's `research/`. The ideas file, `scratchpad/ideas.md` by default, is the quick list of one-line ideas; story-time only adds to it.

**Properties** read by story-time (all optional, all editable in Obsidian):

| Note | Property | Meaning |
|---|---|---|
| project, book | `id` | written once when the note is created and never changed; the writing log records each book by its `id` |
| project, book | `title` | the world's or the book's name |
| project | `genre` | a list, shown in `stats` |
| book | `status` | `planning` → `drafting` → `revising` → `complete` → `submitted` → `published`, or `shelved` |
| book | `form` | `short-story`, `novelette`, `novella` or `novel` |
| book | `target` | target words; `90000` or `"90,000"` |
| book | `deadline` | `YYYY-MM-DD`; `stats` works out the words a day needed |
| scene | `status` | `outline` → `draft` → `revised` → `final` |
| scene | `pov`, `location` | links to a character and a location, shown in `stats`, `outline` and the Board |
| scene | `when`, `synopsis` | when it happens in story time, in any form, and a sentence or two about it |
| scrap | `created`, `source`, `used` | when it was kept, where it came from (such as `dictation`), and links to the scenes it led to |
| research | `source` | a URL or citation |
| any note | `aliases` | the first is the note's name, the rest other names it goes by; `check` looks for all of them on the page |

**Names.** Files and folders are named in lowercase kebab-case (`mara-chen.md`), so there are no spaces to quote and no names that differ only in case. A note's real name is its `title` (projects and books) or its first alias (everything else), and that is what story-time shows. Links are written `[[mara-chen|Mara Chen]]`: Obsidian follows the file name and shows the name. story-time resolves a bare link to the nearest note with that file name, in the linking note's project before anywhere else, and also accepts an alias; when a file name exists in more than one place, write the link with a path relative to the note (`[[../../../bible/characters/mara-chen|Mara Chen]]`) so Obsidian opens the right one. To rename a note, use `story-time rename` or the name in the app's inspector, so its file name and the links to it follow.

**Contents.** A book's order is the list under `## Contents` in its note, so moving a scene renames nothing:

```markdown
## Contents

### Part One

- Chapter
  - [[arrival|Arrival]]
  - [[first-light|First Light]]
- The Long Night
  - [[leaving-home|Leaving Home]]
```

A list item that isn't a link is a chapter, titled by its text (`Chapter` for an untitled one), with its scenes indented beneath it as links; a link on its own is a chapter by itself. `###` headings make parts. Untitled chapters are numbered in order ("Chapter 1"); titled ones, such as a prologue, go by their title. Scenes in `scenes/` that the list leaves out are *unplaced*: they count toward the book's words but not its manuscript. story-time only ever rewrites this section, and only when the note hasn't changed on disk.

**Times and the timeline.** A scene's `when` says when it happens in story time, in your own words, and each world's timeline note lists what no scene shows, one event a line: `- Year 3, day 12: the landing`. There's no calendar to set up. Story Time reads numbered units of any name, largest first (`Year 3, day 12, evening`, `Cycle 7, shift 2`, `day 12 of Year 3`), real dates (`5 March 1888`, `1888-03-05`), seasons and times of day (`winter`, `dawn`, `14:30`), approximate times (`about Year 40`, `c. 1888`), and times counted from something else: an event or scene by name or link (`three days after the landing`, `the morning after [[the-crash|The Crash]]`), or the scene told before it (`a year later`, `the next day`). A time that leaves out its larger units takes them from the scene told before it, so `Day 4` after `Year 3, day 2` is in Year 3. What it can't place stays visible, with the reason, until you give it a time. `story-time timeline` and the app's Timeline view show the result; `docs/bookshelf-format.md` has the full rules.

**The whole world.** In the app, the Timeline view's *The whole world* draws every book on one timeline, with time running across in order, not to scale. Zoom (or Ctrl and the mouse wheel) chooses what a column stands for, from years down to times of day, in whatever units the world uses. Lanes are by book, point of view or location, and a band shows the stretch of time each book's contents cover. Under them are characters' ages, counted from their birth in the timeline note until their death, if it gives one. A line counts when it opens by saying so, with the character's link or one of their names: `- Year -20: [[mara-okafor|Mara Okafor]] is born`, `- Year 6: Theo and Ines die in the fire`, `- Year 6: the death of Theo`. An age reads "22 or 23" when the times don't say whether that year's birthday has come.

**Checking the times.** `check`, and Check in the app, point out a character in two places at once (two scenes told from their point of view at the same clock time on the same day, in different locations), and a scene told by a character before their birth or after their death in the timeline note. They go by a scene's point of view, since a name in the prose may only be someone remembered or talked about, and only by scenes in a book's contents. They speak up only when the times leave no doubt: "about year 6", two scenes the same evening, or a birth in "Year 1" and a scene in "Year 1, day 3" say nothing.

**Word counts** cover the prose a reader would read, in scenes and scratchpads. Scratchpad words count toward the daily goal but toward no book; the world bible and research aren't counted. Counts leave out properties, headings (chapter and scene titles), `%% Obsidian comments %%`, `<!-- HTML comments -->`, callouts such as `> [!todo]`, code blocks and embeds. Links count as the text they display. Hyphenated words count once; words joined by an em dash count separately.

**Templates** in the bookshelf's `templates/` folder override the built-in ones, so editing a template in Obsidian changes what `add` and `new` create. Obsidian fills `{{title}}` and `{{date}}`. story-time also fills `{{id}}`, `{{project}}`, `{{book}}`, `{{slug}}`, `{{form}}`, `{{target}}`, `{{premise}}`, `{{flow_link}}`, `{{timeline_link}}`, `{{structure}}` and `{{structure_name}}`. Those placeholders stay literal if you insert the project or story-flow template by hand.

**The bookshelf format.** `docs/bookshelf-format.md` specifies this layout, format 1, and `format = 1` in `.story-time/config.toml` records it. story-time refuses to open a bookshelf whose `format` is newer than it understands, rather than misread or change it. A config file without `format` comes from story-time 0.1: commands stop and ask you to run `story-time upgrade`. A folder with no config file is new, and `init` sets it up.

**Bringing in a Word document.** `story-time import`, or **+ New**, then **From a Word document…** in the app, makes a book from writing you already have in a `.docx` file. The document is only read, never changed.

- **What divides it.** Headings start the parts, chapters and scenes, whichever levels you used; so do lines such as "Chapter One", "Part Two" or "Epilogue" without a heading style, and chapters that are only numbered. Lines such as `***` or `#` start scenes, as do blank lines where the document doesn't usually leave one. A document with none of these but page breaks is divided by those. What stands before the first chapter, such as a title and an address, becomes an unplaced scene called "Title page".
- **Names.** A scene is named by its heading, by its chapter if it's the only scene there, or by its opening words. A chapter that's only numbered, such as "Chapter One", becomes an untitled chapter, which Story Time numbers itself, unless that would give it a different number.
- **What comes across.** Every word, with bold, italics, strikethrough, quotes, lists and footnotes. Underlining becomes italics, which it stands for in a manuscript. Comments become `%% notes to self %%`, with who made them. Tracked changes are read as if accepted, and the words in tables and text boxes become paragraphs. Pictures, hidden text and Word's own table of contents are left out, as are fonts and layout, and the app and command say what there was. Where Markdown would take a character for formatting, it gets a backslash (`5\*3`), which exporting leaves out.
- **What it makes.** A book in a new world, or an existing one, being drafted, with each scene a draft. Its words are its starting point, so they don't count as written that day.

Word's older `.doc` files, and documents with a password, need saving as `.docx` without one first.

**Upgrading from 0.1.** `story-time upgrade` (or the desktop app, when it opens such a bookshelf) first copies the bookshelf, apart from `.git/` and compiled output, into `.story-time/backups/<date-time>/`, which `.gitignore` then leaves out of git. Then it:

- moves the ideas file to `scratchpad/ideas.md` exactly as it is, and other notes in `Scratchpad/` to `scratchpad/` as scraps;
- replaces 0.1's templates with the new ones in `templates/`. A template you changed is kept as `templates/old-<name>.md`, and any of your own move across under a kebab-case name;
- turns each project into a world with one book. `sample-story/` becomes `sample-story-world/`: the project note becomes the book's note in `books/sample-story/` (with the story flow), each chapter becomes a scene listed in the book's contents as a chapter titled as before, in the same order, and characters, locations and world notes move into `bible/`. A new project note lists the book, and a timeline note is added;
- renames notes to kebab-case, keeping each note's name as its first alias, and rewrites links to notes that moved so Obsidian still follows them. The ideas file and templates are never edited;
- updates `config.toml` (keeping your settings and comments) and points Obsidian's Templates plugin at `templates/`;
- records a last count in the writing log under each project's old name and a first one under each book's new `id`, so no words are lost or counted twice.

Nothing is changed if a file is in the way of a move; the upgrade says which. To undo an upgrade, put the backup's contents back.

**The writing log** is `.story-time/history.csv`. Each time `stats`, `today`, `history` or `snapshot` runs, it appends a line for every book and scratchpad whose count changed, recorded under the book's `id` so renaming the book or its project keeps its history. A project's scratchpad is recorded under the project's `id`, and the bookshelf's as `scratchpad`. (A book without an `id` is recorded as `<project>/<book>`, a project's scratchpad as `<project>/scratchpad`.) Moving a scene into a scratchpad doesn't count as writing or as words lost. Words written on a day are the net change from the previous snapshot, so deleting words counts against the day. If you write without running a command, those words count toward the next day you do. To log every day, schedule a snapshot:

```cron
55 23 * * * $HOME/.cargo/bin/story-time --bookshelf $HOME/stories snapshot
```

In a bookshelf kept in git, `story-time backfill` (or **Fill in from git** on the app's Progress screen) fills in the days story-time missed from the commits. For each day with a commit that changed the bookshelf, it measures the day's last commit as story-time measures the bookshelf now and adds the counts the log doesn't already have for that moment, timed by the clock of the computer that made the commit. It follows the repository's main line (each merge's first parent) and leaves out commits from before story-time set up the bookshelf or upgraded it from 0.1. Words written on a day with no commit still count toward the next day that has one or that story-time measures. Running it again adds nothing. It only reads the repository: past commits are copied to a temporary folder, and nothing in the bookshelf is checked out or committed. It needs the `git` program.

## Working with agents

Story Time is for a human to write in. An AI agent can help around the writing but not write it: it can take down notes you dictate, add research with its source, and search and read the bookshelf, and nothing Story Time offers it creates, changes, moves or deletes a scene, chapter, world-bible note or story flow.

- **What agents add.** A captured note is a new scrap in a scratchpad, named by the time, its text exactly as given, with a `source` (`dictation`, or `agent`). A research note opens with a callout asking you to check it against its source; delete the callout once you have. Agents never edit, move or delete either. Using them is up to you: a scrap can become a scene or lead to one, as any other can.
- **The skill.** `skills/story-time/SKILL.md` tells an agent which commands it may use and why, in the Agent Skills format that Claude Code and other agents read. Copy the `skills/story-time` folder into your agent's skills folder (`~/.claude/skills/` for Claude Code). A skill describes the boundary but doesn't enforce it: an agent that can run other commands or edit files can still change anything.
- **The MCP server.** For a firm boundary, run the agent where it can't reach the bookshelf's files, and give it `story-time mcp` instead: a Model Context Protocol server whose only tools are `capture_note`, `add_research`, `list_notes`, `search`, `read_note`, `outline`, `timeline`, `stats`, `today`, `check` and `list_ideas`. The reading tools return what the matching command's `--json` prints. For Claude Code, `claude mcp add story-time -- story-time mcp --bookshelf ~/Documents/Stories`; for an agent configured in JSON, `{"mcpServers": {"story-time": {"command": "story-time", "args": ["mcp", "--bookshelf", "/home/you/Documents/Stories"]}}}`.

## The desktop app

Story Time is a dedicated writing program laid out like Scrivener. The first time it opens, it offers two things:

- **Start writing** asks what you're writing (a working title, or nothing yet) and where it should live, then opens your book on its first scene. If OneDrive, Dropbox, iCloud Drive or Google Drive has a folder on this computer, a `Story-Time` folder in it is suggested first, so your writing is kept online and reaches your other computers with nothing to set up; otherwise it's `Story-Time` in your Documents folder, or any folder you choose. If you've already begun it in Word, tick that, and you choose the document next ("Bringing in a Word document", above). The example book from `init --example` comes too unless you untick it. Under **Advanced**, a git repository's address syncs the bookshelf through git instead (below).
- **Open my bookshelf** lists the bookshelves it finds in your home and Documents folders and those cloud folders, for a second computer or a new installation, or opens any folder you choose.

Before setting up a folder that already holds other files, it says what it will add and asks. A new book opens on an empty first scene, ready to write in; the new-book dialog needs only a title, with the world, form, target and structure under **More options**.


- **Binder** (left): the open book's overview and story flow; its contents, part by part and chapter by chapter, with each scene's status and word count; its unplaced scenes; then the world bible: the project's overview, timeline, characters, locations and world notes; then the world's research and scratchpad, and the general research and scratchpad that belong to no world, with the ideas file. Each area has its own icon, coloured by whether it's the book's, the world's or notes. Click an area's heading, a part or a chapter to fold it away or open it again, and the button beside Contents to do that to every chapter. A folded chapter shows how many scenes it has, and stands out if the open scene is in it; opening a scene from anywhere opens its chapter. What's folded is remembered for each book, on this computer. A `+` adds a scene at the end, to a chapter, or unplaced, a world-bible or research note, or an empty scrap. With more than one book in a project, the top bar picks the book; **+ New** adds another book set in the same world, starts a new project, or makes a book from a Word document.
- **Editor** (centre): a distraction-free page in Literata, with spellcheck, find and replace (Ctrl+F), and Markdown that is styled rather than shown raw. `%% notes to self %%` are dimmed.
- **Inspector** (right): the open note's properties, such as a scene's place in the book, status, point of view, location, time and synopsis, a book's status, form, target and deadline, a world's genres, or a research note's source. Changing a scene's, world-bible note's or research note's name renames it, as `story-time rename` does: its file name and every link to it follow, and the message says how many links changed. A book's or world's **Title** renames the book or world, folder and all. A book's overview has **Delete book…**: its scenes move to the world's scratchpad, keeping their properties so they can go back into a book, and the rest of the book goes to the system trash (tick **Delete its scenes too** to send them with it). A world's note has **Delete world…**, which sends the whole world to the trash in one piece, so restoring it brings it back as it was. Both ask you to type `DELETE`, and Story Time can't undo them, though the trash can. Below the properties, **Delete…** moves a scene, world-bible note, research note or scrap to the system trash, where it can be restored, after saying how many links will lead nowhere; a deleted scene comes out of its book's contents. **Cut to the scratchpad** moves a scene to its world's scratchpad and out of the contents, keeping its properties, and **Put back** returns it to the open book as an unplaced scene. Any other scrap, in the world's scratchpad or the bookshelf's, can be **used as a scene** in the open book: it asks for a name if the scrap has none, and the scrap's text stays exactly as it is. A scrap that only led to a scene can stay in the scratchpad with a `used` link to it, chosen under **Led to a scene**, so the notebook keeps its history. Links to it, and its own, follow it either way.
- **Views:** *Board* (scene cards with synopses, grouped by chapter, to reorder by dragging), *Timeline* (the open book as it's told beside the order things happen, with the world's timeline events, a line joining each scene's two places so a crossing shows where the telling moves through time out of order, and what has no time yet; or the whole world, below), *Progress* (target, deadline pacing, last 30 days, scenes by status, and **Fill in from git** for a bookshelf kept in git), *Check* (world-bible gaps, with one-click "create this note", spellings close to a bible name with "add to its other names" for one that's meant, times that seem to disagree, and Rename for a file name that no longer matches its note's name; anything there can be ignored for good, below), *Ideas* (capture ideas, or start a project from one).
- **Focus mode** (F11, Esc to leave): just the page, full screen, with typewriter scrolling: the line you're writing stays in the middle of the window, so your eyes stay in one place. Settings chooses whether that happens in focus mode, always, or never.
- **Settings** (click the bookshelf's name in the top bar, or Ctrl+,): the bookshelf's daily goal, author name and spelling languages, the contact details and paper for manuscripts, and whether it keeps a history, saved in its `.story-time/config.toml` with the file's comments kept; where the bookshelf is, opening another or starting a new one; and, for this computer, backups and finding missing notes, the colours (the system's, light or dark) and typewriter scrolling.

**Bringing in a Word document.** Choosing one shows how it would split before anything is made, by the rules above. **What divides it** lists the kinds of line that do, such as Heading 1 or `***`, and what each starts; change one and the split follows. Below that are the parts, chapters and scenes, each with its name to change, how it opens and its word count. Choose **No break here** beside a scene to join it to the one above, or make it a new chapter instead, and untick anything you'd rather leave behind. **Undo change** goes back a step.

**Searching.** **Search** in the top bar, or Ctrl+Shift+F, finds notes across the whole bookshelf as you type, as `story-time search` does (above): scenes, the world bible, research, scratchpads and ideas. Each result says what the note is and shows the lines with your words; choosing one opens the note there with the words marked, in its own book and world, and F3 goes on to the next place they appear. The arrow keys move through the results, and Enter in the box opens the first. With more than one world, **This world** keeps to the open one. Words selected in the page are what it looks for when it opens; otherwise it's as you left it.

**Reordering on the Board.** Drag a scene's card to move it within its chapter, into another chapter, into a new chapter at the end, or to Unplaced, and drag an unplaced scene into the book. Drag a chapter by its heading to move it with all its scenes, into another part if you like. With a card or a chapter's handle selected, Alt and the arrow keys move it one place. A chapter that a move leaves empty stays, ready for other scenes, until you delete it: **Delete** beside a chapter's heading (or the Delete key on its handle) takes it out of the contents with anything noted beneath it, and its scenes stay in the book as unplaced scenes; Undo puts it back. Ticking **Delete its scenes too** sends them to the system trash as well, once you type `DELETE`, and that can't be undone in Story Time. An empty chapter goes at once. Each move rewrites only the book's contents list, renaming nothing; Undo in the message that follows, or Ctrl+Z on the Board, puts it back. Each book keeps its last 100 moves to undo, one at a time, even after Story Time closes: they belong to this computer, so they're kept in Story Time's data folder beside the backups, not in the bookshelf. If the book note changed elsewhere since the Board showed it, nothing moves and the Board catches up; if it changed since a move, that move can no longer be undone, so the change is never overwritten.

Writing saves itself a moment after you stop typing. Before every save, Story Time checks that the file hasn't changed on disk since it was opened, for example through a sync service such as OneDrive, or on another computer. If it has, nothing is overwritten: you choose which version to keep. Switching back to the window reloads a note that was edited elsewhere.

**Ignoring a suggestion.** Everything in Check is a suggestion: nothing in it stops you moving, renaming or writing anything. **Ignore** beside one tells Story Time you've seen it and it's meant, a ghost who narrates, say, and it isn't mentioned again, even if the scene's time changes or the notes are renamed. A different clash, with another scene, still is. **Ignored** at the end of Check lists what you've ignored, and **Stop ignoring** there brings one back. The list is kept in the bookshelf's `.story-time/ignored.toml`, so it holds on your other computers too. Two things can't be ignored, because they need you to do something: a note with two versions, and a file with a mistake in it that Story Time can't read.

**Backups.** The app backs the open bookshelf up by itself: once a day while it's open and again when it closes, unless nothing has changed. Each copy is a zip of the whole bookshelf, apart from `.git/` and compiled output, kept outside the bookshelf so a synced folder doesn't upload it and git doesn't see it. A later copy replaces that day's earlier one, and the copies from the 30 most recent days that have one are kept. Settings for each computer, in the app's Settings or `~/.config/story-time/config.toml`, turn automatic backups off (`backup = false`) or put them elsewhere (`backup_folder = "..."`), such as a USB drive or another cloud folder, so one lost disk doesn't take both.

**Earlier versions.** Under **Earlier versions** at the foot of the inspector, a note lists how it read in those backups, newest first: each version that differs from the next, with when it was written and how many words it had. Choosing one shows it beside the note as it is now, with the differences marked, and you bring back as much of it as you like, sentence by sentence or all at once. The note as it was goes to the system trash. A backup keeps one version a day, so this isn't every change you made; for that, keep a history. Renaming or moving a note doesn't lose its earlier versions, unless it was largely rewritten the same day, and bringing one back leaves its name as it is now.

**Missing notes.** **Find missing notes** in Settings, under Backups, lists the notes your backups have that aren't on the bookshelf any more, and **Bring back** returns one to where it was. Nothing is overwritten: if another note has its file name by then, Story Time says so and changes nothing. A scene deleted in Story Time comes back unplaced, ready to drag into a chapter. It leaves out empty notes, and notes whose book or world has gone too: for those, look in the trash, or unzip what you need from a backup.

**OneDrive, Dropbox and the like.** A bookshelf in a cloud folder reaches your other computers with nothing to set up. If a note changes on two of them before the service catches up, the service can't merge the two, so it keeps one under the note's name and the other in a second copy beside it, such as `arrival-DESKTOP-AB12CD.md`. Story Time treats that copy as another version of the note rather than another scene: it isn't listed, counted or exported, and the status bar says the note has two versions. Opening the note offers **Compare the two** (as for git, below), **Use the copy** or **Keep this one**, and any version you don't keep whole goes to the system trash. Until you choose, the note can't be renamed, cut or deleted. A file counts as a copy only when the note is beside it, both go by the same name inside, and its file name is one these services give (OneDrive, Dropbox, Google Drive, iCloud Drive, Nextcloud and Syncthing); anything else is a note of its own. The writing log's own copies are read along with it.

**Keeping a history.** With **Keep a history** turned on in Settings, under **Advanced** (off by default), Story Time records every change to the bookshelf a few minutes after you stop writing, and when it closes, so earlier versions of every note are kept. It uses git, which must be installed (Story Time says so if it isn't), and the setting is kept in the bookshelf's `keep_history`, so it travels with the bookshelf. Turning it on makes the bookshelf a git repository if it isn't one already, or isn't tracked by one it sits in, adds the `.gitignore` and `.gitattributes` lines `init` writes, and records the bookshelf as it is. Each entry is a commit of the whole bookshelf folder, named after the notes that changed ("Arrival, The Landing and 2 other notes", with all of them listed below when there are more); a change to nothing but the writing log waits for the next one. In a repository that holds more than the bookshelf, only the bookshelf's folder is committed. Commits use your git settings, or the bookshelf's `author` and Story Time if git doesn't know who you are. Turning it off keeps what was recorded. Don't keep a history in a OneDrive, Dropbox or iCloud folder: the service can damage it while copying, and Settings warns when a bookshelf is in one. `story-time sync` records the changes from the command line.

**Syncing with your other computers.** A bookshelf that keeps a history can sync through a repository on a service such as GitHub, GitLab or Codeberg: create an empty private one, and paste its address under **Advanced**, either when you start the bookshelf or later in Settings. Keep a bookshelf that syncs this way out of OneDrive, Dropbox and the like, which can damage a git repository while they copy it. On the other computer, choose **Open my bookshelf**, then **Advanced**, and paste the same address; Story Time copies the bookshelf into a new folder named after the repository and opens it, and the bookshelf keeps its history there too. From then on Story Time syncs when the bookshelf opens, a few minutes after you stop writing, when you come back to the window after ten minutes or more, and when you click the sync status in the status bar ("Synced 9:41 PM"); as it closes, it shares what's left without waiting. Signing in is up to git on each computer, through a credential helper (such as Git Credential Manager, which GitHub Desktop sets up) or an SSH key, so Story Time never sees a password. A failed sync says why in plain words (no connection, signing in, nothing at that address), and your writing stays safe on the computer until the next one.

Changes to different notes merge. Prose is never merged: when a note was changed on both computers before they synced, this computer's version is kept, and the status bar says how many notes have two versions. Opening one shows a banner offering **Compare the two**, **Use the other version** or **Keep this one**. Comparing shows where the two differ, sentence by sentence with the differing words marked, and any properties set differently; long stretches that read the same are folded away. At each difference you keep this computer's sentences, the other computer's, or both one after the other to edit together afterwards, and **Save this version** saves the note put together from your choices. The choice, made on either computer, settles it on both, and both versions stay in the history. A note changed on one computer and deleted on the other is kept. Settings and other files keep this computer's side of a clash, and the writing log keeps both sides' lines. `story-time sync` syncs from the command line too, for a bookshelf with a git remote named `origin`, and lists any notes with two versions. Story Time doesn't sync a bookshelf that's part of a larger repository.

Shortcuts: Ctrl+S save now, Ctrl+1–6 switch views, Ctrl+, settings, Ctrl+F find in the open note, Ctrl+Shift+F search every note, F11 focus mode, Ctrl+Z on the Board to undo a move.

### Running it

The first time on Debian or Ubuntu, install the system webview's development files:

```sh
sudo apt install pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev librsvg2-dev libssl-dev \
  libxdo-dev libayatana-appindicator3-dev libdbus-1-dev
```

Then:

```sh
cd apps/desktop
npm install
npm run tauri dev      # run with live reload
npm run tauri build    # build installers (.deb, .rpm, .AppImage) into target/release/bundle
```

On Windows, install the [Tauri prerequisites](https://tauri.app/start/prerequisites/) and run the same npm commands to get an `.msi` installer; on macOS, the same gets a `.app` and a `.dmg`.

Spellcheck uses the system dictionaries (hunspell on Linux). Set the language per folder in `.story-time/config.toml`, for example `spelling = ["en_AU"]`; the default is the system language.

## Architecture

```
crates/
├── core/            story-time-core: the library. Finding the bookshelf, projects, notes and
│                    properties, word counting, templates, structures, scaffolding, ideas,
│                    history, checks, search, compile, syncing.
└── cli/             story-time: the command-line front end. Argument parsing and printing,
                     and the MCP server for agents (src/mcp.rs).
apps/desktop/
├── src-tauri/       story-time-desktop: Tauri commands wrapping the core (src/commands.rs).
└── src/             The interface: Svelte 5 + TypeScript, CodeMirror 6 for the editor.
skills/story-time/   The skill telling agents what they may do (see "Working with agents").
```

All behaviour lives in `core`, and each front end only presents it. The desktop app's Rust side is a thin layer of commands, and the interface calls them through `src/lib/api.ts`. A web version for other devices would be one more front end: a server crate (for example axum) serving the same Svelte interface.

[docs/writing-practice.md](docs/writing-practice.md) covers the writing practices behind the features, and ideas for what to build next.

## Development

```sh
cargo test                   # core and CLI: unit tests, plus end-to-end tests in crates/cli/tests
cargo clippy --all-targets
cargo fmt
cargo check --workspace      # also the desktop crate (needs the system packages above)
(cd apps/desktop && npm run check)   # type-check the interface
```

Plain `cargo` commands cover only the core and CLI (see `default-members` in `Cargo.toml`), so they work on machines without the webview libraries.

### Checking the desktop screens

Development builds (`npm run tauri dev`) read four optional variables, handled in `apps/desktop/src/lib/dev.ts`. Release builds leave that file out.

| Variable | Effect |
|---|---|
| `VITE_START_VIEW=board` | Open straight into a view (`write`, `board`, `timeline`, `progress`, `check`, `ideas`, `settings`, `focus`, `new-project`, `new-book`). |
| `VITE_SNAPSHOT_DIR=/tmp/shots` | Tour every screen and save a PNG of each in that folder, which must exist, made by the webview itself from the window's own contents (WebKitGTK on Linux, WebView2 on Windows; not on macOS). With no bookshelf set, it shows the screens before one opens: welcome, starting a bookshelf, and asking before setting up a folder. Along the way it types a test sentence into the open note through the editor, which exercises autosave, and on the Board drags the second scene before the first and undoes it, then starts dragging the last chapter and cancels. It also exports the open book as a Word document. |
| `VITE_SNAPSHOT_WORD=/tmp/draft.docx` | On the tour, bring in this Word document: how it splits, then the book made from it. |
| `VITE_THEME=light` | Use the light palette whatever the system prefers. |

Point the app at a throwaway folder by giving it its own config and data directories, so your real stories and settings are untouched:

```sh
mkdir -p /tmp/st/config/story-time /tmp/st/shots && echo 'bookshelf = "/tmp/st/shelf"' > /tmp/st/config/story-time/config.toml
XDG_CONFIG_HOME=/tmp/st/config XDG_DATA_HOME=/tmp/st/data VITE_SNAPSHOT_DIR=/tmp/st/shots npm run tauri dev
```

Windows has nothing like the `XDG_*` variables, so development builds of the app and the CLI read `STORY_TIME_CONFIG_DIR` and `STORY_TIME_DATA_DIR` instead, on any system; release builds ignore them. They name Story Time's own folders, so the config file goes straight into the first. `STORY_TIME_HOME_DIR`, also only for development builds, is the home folder the welcome screen looks in for cloud folders and bookshelves, so its screens can be checked without your own showing. `WEBVIEW2_USER_DATA_FOLDER` keeps the webview's storage, where the theme and other appearance settings live, apart too. In PowerShell:

```powershell
$st = "$env:TEMP\st"; New-Item -ItemType Directory -Force "$st\config", "$st\shots" | Out-Null
Set-Content "$st\config\config.toml" "bookshelf = '$st\shelf'"
$env:STORY_TIME_CONFIG_DIR = "$st\config"; $env:STORY_TIME_DATA_DIR = "$st\data"
$env:WEBVIEW2_USER_DATA_FOLDER = "$st\webview"; $env:VITE_SNAPSHOT_DIR = "$st\shots"
npm run tauri dev
```

The tour leaves the app open; close it (`pkill -x story-time-desk` on Linux, `Stop-Process -Name story-time-desktop` on Windows) before running another, or two tours will type into the same note. If the screens come out unstyled on Linux and the dev server logs `failed to load virtual css module`, WebKit served components from its cache of an earlier session: give it an empty cache directory with `XDG_CACHE_HOME`.

### Releases

Pushing a version tag builds the installers on GitHub (`.github/workflows/release.yml`): `.deb`, `.rpm` and `.AppImage` on Ubuntu 22.04, `.msi` and `-setup.exe` on Windows, and a `.dmg` each for Apple silicon and Intel Macs. They are attached to a draft release, which stays private until you publish it.

The Mac app has an ad-hoc signature (`signingIdentity` is `-` in `tauri.conf.json`): free, and enough for Apple silicon to run it, but macOS still asks the first time. Signing and notarising it to remove that needs an Apple Developer Program membership.

The `.deb` and `.rpm` install a second, hidden launcher (`apps/desktop/src-tauri/linux/`), so that Linux desktops on Wayland show Story Time's icon on its window rather than a stand-in. A development build has no launcher at all, so it shows the stand-in: on KDE, a yellow W.

1. Set the new version in `Cargo.toml` (`[workspace.package]`), `apps/desktop/src-tauri/tauri.conf.json` and `apps/desktop/package.json` (`npm version 0.2.0 --no-git-tag-version` updates its lock file too), then run `cargo check` so `Cargo.lock` follows. The workflow stops if the tag and the versions disagree.
2. Commit, then tag and push: `git tag -a v0.2.0 -m "v0.2.0" && git push origin main v0.2.0`.
3. When the run finishes, check the draft release on GitHub and publish it.

Versions follow [semantic versioning](https://semver.org). Before 1.0, raise the minor version (0.2.0) for new features or any change to the bookshelf format, configuration or CLI, and the patch version (0.1.1) for fixes. To build an existing tag again, run the Release workflow from the Actions tab and give it the tag.

## Licence

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or <https://www.apache.org/licenses/LICENSE-2.0>)
- MIT licence ([LICENSE-MIT](LICENSE-MIT) or <https://opensource.org/licenses/MIT>)

at your option.

The app's page font is [Literata](https://github.com/googlefonts/literata), under the SIL Open Font License, and its sidebar icons are from [Lucide](https://lucide.dev), under the ISC licence. Both licences are in `apps/desktop/public/licences`, and ship inside the app.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by you, as defined in the Apache-2.0 licence, shall be dual licensed as above, without any additional terms or conditions.
