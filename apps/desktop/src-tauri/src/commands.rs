//! The commands the interface calls. Each one opens the vault afresh, so edits to its config
//! take effect at once, and reports failures as readable messages.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use chrono::{Days, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use story_time_core::backup;
use story_time_core::chart;
use story_time_core::compare;
use story_time_core::compile::{self, Format};
use story_time_core::contents::{self, ChapterSpot, Contents, Moved, Place, Spot};
use story_time_core::copies;
use story_time_core::delete;
use story_time_core::git;
use story_time_core::history::History;
use story_time_core::ideas;
use story_time_core::ignored::{self, Kind, Suggestion};
use story_time_core::import::{self, NewImport, Plan, Role};
use story_time_core::links::LinkIndex;
use story_time_core::note::{self, Note, PropertyValue, Saved};
use story_time_core::project::{BOOK_STATUSES, SCENE_STATUSES};
use story_time_core::rename;
use story_time_core::scaffold::{self, NewBook, NewProject, NewResearch};
use story_time_core::scratchpad::{self, Scratchpad};
use story_time_core::search;
use story_time_core::start;
use story_time_core::structures::{self, STRUCTURES};
use story_time_core::sync;
use story_time_core::text::thousands;
use story_time_core::timeline;
use story_time_core::undo::Undo;
use story_time_core::upgrade;
use story_time_core::vault::{Measured, canonical};
use story_time_core::versions;
use story_time_core::{Book, Form, NoteKind, Project, Scene, Vault, check, config, words};
use tauri::{State, WebviewWindow};

type CmdResult<T> = Result<T, String>;

/// Turns errors into the messages the interface shows.
trait OrMessage<T> {
    fn or_message(self) -> CmdResult<T>;
}

impl<T> OrMessage<T> for anyhow::Result<T> {
    fn or_message(self) -> CmdResult<T> {
        self.map_err(|e| format!("{e:#}"))
    }
}

impl<T> OrMessage<T> for io::Result<T> {
    fn or_message(self) -> CmdResult<T> {
        self.map_err(|e| e.to_string())
    }
}

/// The stories folder in use. Only its path is kept; the vault is reopened per command.
#[derive(Default)]
pub struct AppState {
    root: Mutex<Option<PathBuf>>,
}

impl AppState {
    pub fn remember(&self, root: PathBuf) {
        *self.root.lock().expect("state lock") = Some(root);
    }

    fn is_open(&self) -> bool {
        self.root.lock().expect("state lock").is_some()
    }

    /// The open vault, in whatever format it is in.
    fn any_vault(&self) -> CmdResult<Vault> {
        let root = self.root.lock().expect("state lock").clone();
        let root = root.ok_or_else(|| "No bookshelf is open.".to_string())?;
        Vault::open(root).or_message()
    }

    /// The open vault, refused while it needs upgrading, so nothing misreads or edits it.
    fn vault(&self) -> CmdResult<Vault> {
        let vault = self.any_vault()?;
        vault.config.ensure_current().or_message()?;
        Ok(vault)
    }

    fn project(&self, slug: &str) -> CmdResult<(Vault, Project)> {
        let vault = self.vault()?;
        let project = vault.find_project(Some(slug), &vault.root).or_message()?;
        Ok((vault, project))
    }

    /// A project and one of its books: the one named, else the first.
    fn book(&self, slug: &str, book: Option<&str>) -> CmdResult<(Vault, Project, Book)> {
        let (vault, project) = self.project(slug)?;
        let books = project.books().or_message()?;
        let found = match book {
            Some(book) => books.into_iter().find(|b| b.slug == book),
            None => books.into_iter().next(),
        };
        let book = found.ok_or_else(|| {
            format!(
                "{} has no book \"{}\"",
                project.title(),
                book.unwrap_or_default()
            )
        })?;
        Ok((vault, project, book))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultInfo {
    path: String,
    name: String,
    daily_goal: u64,
    /// The vault is laid out as story-time 0.1 did it, and must be upgraded before it's opened.
    needs_upgrade: bool,
    /// The vault is in a git repository, so its writing log can be filled in from its history.
    in_git: bool,
    /// The vault keeps a history, which the app records a few minutes after writing stops.
    keep_history: bool,
    /// Where the vault syncs with other computers, if it does.
    sync_address: Option<String>,
}

fn vault_info(vault: &Vault) -> VaultInfo {
    VaultInfo {
        path: vault.root.display().to_string(),
        name: vault
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
        daily_goal: vault.config.daily_goal,
        needs_upgrade: vault.config.needs_upgrade(),
        in_git: git::in_repository(&vault.root),
        keep_history: vault.config.keep_history,
        // A repository's remote is synced only once the bookshelf keeps a history.
        sync_address: vault
            .config
            .keep_history
            .then(|| sync::address(vault))
            .flatten(),
    }
}

/// A project: a world and its books.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSummary {
    slug: String,
    title: String,
    genre: Vec<String>,
    books: Vec<BookSummary>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookSummary {
    slug: String,
    title: String,
    status: Option<String>,
    form: Option<String>,
    form_label: Option<String>,
    target: Option<u64>,
    deadline: Option<String>,
    /// Words in all the book's scenes, placed or not.
    words: u64,
    scenes: usize,
    chapters: usize,
    unplaced: usize,
}

fn book_summary(book: &Book, contents: &Contents) -> BookSummary {
    BookSummary {
        slug: book.slug.clone(),
        title: book.title(),
        status: book.status(),
        form: book.form().map(|form| form.key().to_string()),
        form_label: book.form().map(|form| form.label().to_string()),
        target: book.target(),
        deadline: book.deadline().map(|date| date.to_string()),
        words: contents.words(),
        scenes: contents.scenes().count(),
        chapters: contents.chapters().count(),
        unplaced: contents.unplaced.len(),
    }
}

fn project_summary(project: &Project) -> CmdResult<ProjectSummary> {
    let books = project
        .books()
        .or_message()?
        .iter()
        .map(|book| Ok(book_summary(book, &book.contents().or_message()?)))
        .collect::<CmdResult<Vec<_>>>()?;
    Ok(ProjectSummary {
        slug: project.slug.clone(),
        title: project.title(),
        genre: project.genre(),
        books,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteRef {
    path: String,
    name: String,
    title: String,
}

fn note_ref(note: &Note) -> NoteRef {
    NoteRef {
        path: note.path.display().to_string(),
        name: note.name.clone(),
        title: note.title(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRef {
    path: String,
    name: String,
    title: String,
    status: Option<String>,
    pov: Option<String>,
    location: Option<String>,
    when: Option<String>,
    synopsis: Option<String>,
    words: usize,
}

fn scene_ref(scene: &Scene) -> SceneRef {
    SceneRef {
        path: scene.note.path.display().to_string(),
        name: scene.note.name.clone(),
        title: scene.title(),
        status: scene.status(),
        pov: scene.pov(),
        location: scene.location(),
        when: scene.when(),
        synopsis: scene.synopsis(),
        words: scene.words,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PartRef {
    /// `None` for chapters before the first part, or in a book without parts.
    title: Option<String>,
    chapters: Vec<ChapterRef>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ChapterRef {
    /// Its position in the book, counting from 0 across parts: where a new scene can be added.
    index: usize,
    /// What it is called on the page: its title, or "Chapter 3".
    heading: String,
    title: Option<String>,
    scenes: Vec<SceneRef>,
    words: u64,
}

/// A note in a scratchpad.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScrapRef {
    path: String,
    name: String,
    /// Its name, or the first words of its text.
    title: String,
    created: Option<String>,
    words: usize,
}

fn scrap_ref(note: &Note) -> ScrapRef {
    ScrapRef {
        path: note.path.display().to_string(),
        name: note.name.clone(),
        title: scratchpad::label(note),
        created: note.frontmatter.str("created"),
        words: note.words(),
    }
}

/// A project's notes, with one of its books open, and the vault's scratchpad and research.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectTree {
    project: ProjectSummary,
    project_note: NoteRef,
    book: Option<BookTree>,
    characters: Vec<NoteRef>,
    locations: Vec<NoteRef>,
    world: Vec<NoteRef>,
    timeline: Option<NoteRef>,
    research: Vec<NoteRef>,
    scratchpad: Vec<ScrapRef>,
    vault_research: Vec<NoteRef>,
    vault_scratchpad: Vec<ScrapRef>,
}

/// A book's notes, with its scenes as its contents list them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookTree {
    summary: BookSummary,
    note: NoteRef,
    /// The book note's content hash, which moves on the Board send back so they act on the
    /// contents as shown.
    hash: String,
    flow_note: Option<NoteRef>,
    has_parts: bool,
    parts: Vec<PartRef>,
    unplaced: Vec<SceneRef>,
}

fn book_tree(book: &Book) -> CmdResult<BookTree> {
    let contents = book.contents().or_message()?;
    let flow_path = book.flow_path();
    let flow_note = if flow_path.is_file() {
        Some(note_ref(&Note::load(&flow_path).or_message()?))
    } else {
        None
    };
    let mut index = 0;
    let parts = contents
        .parts
        .iter()
        .map(|part| PartRef {
            title: part.title.clone(),
            chapters: part
                .chapters
                .iter()
                .map(|chapter| {
                    index += 1;
                    ChapterRef {
                        index: index - 1,
                        heading: chapter.heading(),
                        title: chapter.title.clone(),
                        scenes: chapter.scenes.iter().map(scene_ref).collect(),
                        words: chapter.words(),
                    }
                })
                .collect(),
        })
        .collect();
    Ok(BookTree {
        summary: book_summary(book, &contents),
        note: note_ref(&book.note),
        hash: book.hash.clone(),
        flow_note,
        has_parts: contents.has_parts(),
        parts,
        unplaced: contents.unplaced.iter().map(scene_ref).collect(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteDoc {
    path: String,
    name: String,
    /// project, book, flow, scene, character, location, world, timeline, research, scrap or note.
    kind: String,
    project: Option<String>,
    book: Option<String>,
    title: String,
    body: String,
    properties: Map<String, Value>,
    /// Identifies the file's content when it was read, to detect changes made elsewhere.
    hash: String,
    words: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveResult {
    /// The file changed on disk since it was read, so nothing was written.
    conflict: bool,
    hash: String,
    words: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choice {
    key: String,
    label: String,
    detail: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Choices {
    forms: Vec<Choice>,
    structures: Vec<Choice>,
    formats: Vec<Choice>,
    scene_statuses: Vec<String>,
    book_statuses: Vec<String>,
}

/// A note path from the interface, accepted only if it is a Markdown file inside the vault.
fn note_path(vault: &Vault, path: &str) -> CmdResult<PathBuf> {
    let note = canonical(Path::new(path)).map_err(|e| format!("{path}: {e}"))?;
    let is_markdown = note
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"));
    if !note.starts_with(&vault.root) || !is_markdown {
        return Err(format!("{path} is not a note on this bookshelf"));
    }
    Ok(note)
}

/// What a note is, from where it sits in the vault, and the project and book it belongs to.
fn classify(vault: &Vault, path: &Path) -> (String, Option<String>, Option<String>) {
    let placed = search::place(vault, path);
    (placed.kind.to_string(), placed.project, placed.book)
}

fn properties_json(note: &Note) -> Map<String, Value> {
    note.frontmatter
        .entries()
        .into_iter()
        .map(|(key, value)| (key, property_json(value)))
        .collect()
}

fn property_json(value: PropertyValue) -> Value {
    match value {
        PropertyValue::Text(text) => Value::String(text),
        PropertyValue::List(items) => Value::Array(items.into_iter().map(Value::String).collect()),
    }
}

fn property_value(value: &Value) -> PropertyValue {
    let text = |value: &Value| match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    match value {
        Value::Array(items) => PropertyValue::List(items.iter().map(text).collect()),
        other => PropertyValue::Text(text(other)),
    }
}

/// The vault's `spelling` setting, else the system language.
fn spelling_languages(vault: &Vault) -> Vec<String> {
    if let Some(languages) = vault.config.spelling.clone().filter(|l| !l.is_empty()) {
        return languages;
    }
    let lang = std::env::var("LANG").unwrap_or_default();
    let code = lang.split(['.', '@']).next().unwrap_or_default();
    match code {
        "" | "C" | "POSIX" => vec!["en_US".to_string()],
        code => vec![code.to_string()],
    }
}

/// WebKitGTK ships with spellchecking off; WebView2 and WKWebView use the system spellchecker.
fn apply_spelling(window: &WebviewWindow, languages: Vec<String>) {
    #[cfg(target_os = "linux")]
    {
        let _ = window.with_webview(move |webview| {
            use webkit2gtk::{WebContextExt, WebViewExt};
            if let Some(context) = webview.inner().context() {
                context.set_spell_checking_enabled(true);
                let languages: Vec<&str> = languages.iter().map(String::as_str).collect();
                context.set_spell_checking_languages(&languages);
            }
        });
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (window, languages);
}

#[tauri::command]
pub async fn vault_status(
    state: State<'_, AppState>,
    window: WebviewWindow,
) -> CmdResult<Option<VaultInfo>> {
    if !state.is_open() {
        return Ok(None);
    }
    let vault = state.any_vault()?;
    apply_spelling(&window, spelling_languages(&vault));
    Ok(Some(vault_info(&vault)))
}

/// A folder the writer picked, before it opens.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderInfo {
    path: String,
    name: String,
    /// "bookshelf", "empty", or "occupied" for a folder holding other things.
    state: &'static str,
    /// What setting up an occupied folder adds to it.
    adds: Vec<String>,
}

/// Looks at a folder before it opens, so the writer can be asked before an occupied one is set up.
#[tauri::command]
pub async fn inspect_folder(path: String) -> CmdResult<FolderInfo> {
    let root = PathBuf::from(&path);
    let (state, adds) = match scaffold::inspect_folder(&root).or_message()? {
        scaffold::Folder::Bookshelf => ("bookshelf", Vec::new()),
        scaffold::Folder::Empty => ("empty", Vec::new()),
        scaffold::Folder::Occupied(adds) => ("occupied", adds),
    };
    Ok(FolderInfo {
        name: root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone()),
        path,
        state,
        adds,
    })
}

/// Somewhere a bookshelf is, or could go.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShelfPlace {
    /// The cloud storage service that keeps it online, such as OneDrive.
    service: Option<String>,
    folder: String,
    /// The folder as the writer would recognise it: `~/Documents/Story-Time`.
    shown: String,
    /// The folder's own name.
    name: String,
}

fn shelf_place(around: &start::Surroundings, service: Option<String>, folder: &Path) -> ShelfPlace {
    ShelfPlace {
        service,
        folder: folder.display().to_string(),
        shown: around.shown(folder),
        name: folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default(),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartingPlaces {
    /// Where a new bookshelf can go, the suggested place first. The last is only on this computer.
    places: Vec<ShelfPlace>,
    /// The bookshelves already on this computer, other than the one that's open.
    bookshelves: Vec<ShelfPlace>,
}

/// Where a writer can start a bookshelf, and the ones they could open instead.
#[tauri::command]
pub async fn starting_places(state: State<'_, AppState>) -> CmdResult<StartingPlaces> {
    let around = start::Surroundings::of_this_computer().or_message()?;
    let open = match state.is_open() {
        true => Some(state.any_vault()?.root),
        false => None,
    };
    Ok(StartingPlaces {
        places: around
            .places()
            .into_iter()
            .map(|place| shelf_place(&around, place.service, &place.folder))
            .collect(),
        bookshelves: around
            .bookshelves()
            .into_iter()
            .filter(|found| canonical(&found.folder).ok() != open)
            .map(|found| shelf_place(&around, found.service, &found.folder))
            .collect(),
    })
}

/// The folder a new bookshelf gets when the writer picks `picked` for it.
#[tauri::command]
pub async fn folder_for_bookshelf(picked: String) -> CmdResult<ShelfPlace> {
    let folder = start::folder_in(Path::new(&picked)).or_message()?;
    let around = start::Surroundings::of_this_computer().or_message()?;
    Ok(shelf_place(&around, around.service(&folder), &folder))
}

/// How starting a bookshelf went.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StartedInfo {
    vault: VaultInfo,
    /// The first book, if the writer said what they're writing.
    book: Option<CreatedBook>,
    /// The git repository already held a bookshelf, which was copied here.
    copied: bool,
    /// What couldn't be done, in sentences.
    problems: Vec<String>,
}

/// Makes a new bookshelf in `folder` and opens it: with a first book called `title` and the
/// example world, if asked, and syncing with the git repository at `address`, if there is one.
#[tauri::command]
pub async fn start_bookshelf(
    folder: String,
    title: String,
    example: bool,
    address: Option<String>,
    state: State<'_, AppState>,
    window: WebviewWindow,
) -> CmdResult<StartedInfo> {
    let how = start::Start {
        folder: Path::new(&folder),
        title: &title,
        example,
        address: address.as_deref(),
    };
    let started = start::start(&how, Local::now().naive_local()).or_message()?;
    Ok(StartedInfo {
        vault: enter(&started.root, &state, &window)?,
        book: started
            .book
            .map(|(project, book, scene)| created_book(&project, &book, &scene)),
        copied: started.copied,
        problems: started.problems,
    })
}

/// Opens a bookshelf, setting it up if it is new, and remembers it for next time. A folder in
/// story-time 0.1's layout is left as it is until the writer chooses to upgrade it.
#[tauri::command]
pub async fn open_vault(
    path: String,
    state: State<'_, AppState>,
    window: WebviewWindow,
) -> CmdResult<VaultInfo> {
    let root = PathBuf::from(&path);
    if !config::Config::load(&root).or_message()?.needs_upgrade() {
        scaffold::init_vault(&root, false).or_message()?;
    }
    enter(&root, &state, &window)
}

/// Makes `root` the open bookshelf, here and the next time the app starts.
fn enter(root: &Path, state: &AppState, window: &WebviewWindow) -> CmdResult<VaultInfo> {
    let vault = Vault::open(root).or_message()?;
    config::set_user_default_vault(&vault.root).or_message()?;
    state.remember(vault.root.clone());
    apply_spelling(window, spelling_languages(&vault));
    Ok(vault_info(&vault))
}

/// What the Settings screen shows: the bookshelf's own settings, and this computer's for backups.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsInfo {
    daily_goal: u64,
    author: String,
    /// Lines under the author's name on a Word manuscript's first page.
    contact: Vec<String>,
    /// "a4", "letter", or empty to follow the language.
    paper: String,
    spelling: Vec<String>,
    backup: bool,
    /// Where this bookshelf's copies go.
    backup_folder: String,
    /// Whether that is a folder the writer chose, rather than Story Time's data folder.
    chosen_backup_folder: bool,
    /// The newest copy, if there is one.
    last_backup: Option<String>,
    keep_history: bool,
    /// The last change recorded in the bookshelf's history, if it has one.
    last_recorded: Option<Recorded>,
    /// The cloud storage service whose folder holds the bookshelf, such as OneDrive.
    synced_folder: Option<String>,
    /// Where the bookshelf syncs with other computers, if it does.
    sync_address: Option<String>,
    /// False when the bookshelf is part of a larger git repository, which the writer syncs.
    can_sync: bool,
}

/// A change recorded in the bookshelf's history.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recorded {
    /// When, as `YYYY-MM-DDTHH:MM:SS`.
    at: String,
    /// What changed: "Arrival, The Landing and 2 other notes".
    message: String,
}

fn recorded(commit: git::Commit) -> Recorded {
    Recorded {
        at: commit.at.format("%Y-%m-%dT%H:%M:%S").to_string(),
        message: commit.message,
    }
}

#[tauri::command]
pub async fn settings(state: State<'_, AppState>) -> CmdResult<SettingsInfo> {
    let vault = state.vault()?;
    let user = config::UserConfig::load().or_message()?;
    let chosen = user.backup_folder();
    let folder = backup::folder(&vault, chosen.as_deref()).or_message()?;
    let last_backup = backup::copies(&folder).or_message()?.into_iter().next();
    Ok(SettingsInfo {
        daily_goal: vault.config.daily_goal,
        author: vault.config.author.clone().unwrap_or_default(),
        contact: vault.config.contact.clone(),
        paper: vault.config.paper.clone().unwrap_or_default(),
        spelling: vault.config.spelling.clone().unwrap_or_default(),
        backup: user.backs_up(),
        backup_folder: folder.display().to_string(),
        chosen_backup_folder: chosen.is_some(),
        last_backup: last_backup.map(|path| path.display().to_string()),
        keep_history: vault.config.keep_history,
        // A history that can't be read, such as when git is missing, shows as none.
        last_recorded: git::last_commit(&vault).ok().flatten().map(recorded),
        synced_folder: git::synced_folder(&vault.root).map(String::from),
        sync_address: sync::address(&vault),
        can_sync: vault.root.join(".git").exists() || !git::in_repository(&vault.root),
    })
}

/// Starts or stops keeping a history of the open bookshelf. Starting makes its repository if it
/// has none, and records the bookshelf as it is.
#[tauri::command]
pub async fn set_keep_history(on: bool, state: State<'_, AppState>) -> CmdResult<SettingsInfo> {
    let vault = state.vault()?;
    if on {
        git::start(&vault).or_message()?;
    } else {
        git::stop(&vault).or_message()?;
    }
    settings(state).await
}

/// What a sync brought in.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncedInfo {
    /// Files another computer's changes rewrote, added or removed.
    changed: Vec<String>,
    /// Notes changed here and on another computer: this computer's version was kept.
    kept: Vec<String>,
}

fn synced_info(synced: sync::Synced) -> SyncedInfo {
    let shown = |paths: Vec<PathBuf>| paths.iter().map(|p| p.display().to_string()).collect();
    SyncedInfo {
        changed: shown(synced.changed),
        kept: shown(synced.kept),
    }
}

/// Starts syncing the open bookshelf with the repository at `address`, and syncs.
#[tauri::command]
pub async fn connect_sync(address: String, state: State<'_, AppState>) -> CmdResult<SyncedInfo> {
    let vault = state.vault()?;
    Ok(synced_info(sync::connect(&vault, &address).or_message()?))
}

/// Stops syncing the open bookshelf.
#[tauri::command]
pub async fn disconnect_sync(state: State<'_, AppState>) -> CmdResult<SettingsInfo> {
    sync::disconnect(&state.vault()?).or_message()?;
    settings(state).await
}

/// Records this computer's changes and fetches the other computers'. Changes no files.
#[tauri::command]
pub async fn sync_fetch(state: State<'_, AppState>) -> CmdResult<()> {
    sync::fetch(&state.vault()?).or_message()
}

/// Merges the fetched changes into the bookshelf. The app holds its saves while this runs.
#[tauri::command]
pub async fn sync_merge(state: State<'_, AppState>) -> CmdResult<SyncedInfo> {
    Ok(synced_info(sync::merge(&state.vault()?).or_message()?))
}

/// Shares this computer's history; false if another computer shared something first.
#[tauri::command]
pub async fn sync_push(state: State<'_, AppState>) -> CmdResult<bool> {
    sync::push(&state.vault()?).or_message()
}

/// Starts sharing this computer's history as the app closes, without waiting for it.
#[tauri::command]
pub async fn push_in_background(state: State<'_, AppState>) -> CmdResult<()> {
    sync::push_in_background(&state.vault()?).or_message()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingNote {
    path: String,
    title: String,
    /// Where the other version is, if cloud storage kept it in a second copy of the note. A
    /// bookshelf synced through git has it in its history instead.
    copy: Option<String>,
    /// The cloud storage service, if its folder's name says which it is.
    service: Option<String>,
}

/// Notes changed here and on another computer, waiting for the writer to choose a version. A
/// note with several copies is there once for each.
#[tauri::command]
pub async fn waiting_notes(state: State<'_, AppState>) -> CmdResult<Vec<WaitingNote>> {
    let vault = state.vault()?;
    let service = git::synced_folder(&vault.root).map(String::from);
    let title = |path: &Path| {
        Note::load(path)
            .map(|note| note.title())
            .unwrap_or_default()
    };
    let copies = copies::waiting(&vault).or_message()?.into_iter();
    let copies = copies.map(|copy| WaitingNote {
        title: title(&copy.note),
        path: copy.note.display().to_string(),
        copy: Some(copy.path.display().to_string()),
        service: service.clone(),
    });
    let mut waiting = Vec::new();
    if vault.config.keep_history {
        let synced = sync::waiting(&vault).or_message()?.into_iter();
        waiting.extend(synced.map(|waiting| WaitingNote {
            title: title(&waiting.path),
            path: waiting.path.display().to_string(),
            copy: None,
            service: None,
        }));
    }
    waiting.extend(copies);
    Ok(waiting)
}

/// Which version of a note one is: the backup that has it, and where the note was then.
#[derive(Deserialize)]
pub struct Earlier {
    day: NaiveDate,
    place: String,
}

/// The version a note is compared with. For a waiting note, it's in its second copy, or in the
/// bookshelf's history; an earlier version is in a daily backup.
enum OtherVersion {
    Copy(copies::Copy),
    Synced,
    Earlier { folder: PathBuf, version: Earlier },
}

impl OtherVersion {
    fn of(
        vault: &Vault,
        note: &Path,
        copy: Option<&str>,
        earlier: Option<Earlier>,
    ) -> CmdResult<OtherVersion> {
        Ok(match (earlier, copy) {
            (Some(version), _) => OtherVersion::Earlier {
                folder: backups(vault)?,
                version,
            },
            (None, Some(copy)) => {
                let copy = note_path(vault, copy)?;
                OtherVersion::Copy(copies::find(note, &copy).or_message()?)
            }
            (None, None) => OtherVersion::Synced,
        })
    }

    fn text(&self, vault: &Vault, note: &Path) -> CmdResult<String> {
        match self {
            OtherVersion::Copy(copy) => fs::read_to_string(&copy.path).or_message(),
            OtherVersion::Synced => sync::other_version(vault, note).or_message(),
            OtherVersion::Earlier { folder, version } => {
                versions::text(folder, version.day, &version.place, note).or_message()
            }
        }
    }

    /// Saves the note as put together from its two versions, which settles a waiting note.
    fn combine(&self, vault: &Vault, note: &Path, text: String) -> CmdResult<()> {
        match self {
            OtherVersion::Copy(copy) => {
                copies::decide(copy, sync::Choice::Combined(text), to_trash).or_message()
            }
            OtherVersion::Synced => {
                sync::decide(vault, note, sync::Choice::Combined(text)).or_message()
            }
            OtherVersion::Earlier { .. } => versions::restore(note, &text, to_trash).or_message(),
        }
    }
}

/// Where this computer keeps the bookshelf's daily backups.
fn backups(vault: &Vault) -> CmdResult<PathBuf> {
    let user = config::UserConfig::load().or_message()?;
    backup::folder(vault, user.backup_folder().as_deref()).or_message()
}

/// A note as one of the daily backups has it.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteVersion {
    /// The day of the backup, as YYYY-MM-DD, and where the note was then: together, which version.
    day: String,
    place: String,
    /// When the note had last been changed, as YYYY-MM-DDTHH:MM:SS.
    changed: String,
    words: usize,
}

impl From<versions::Version> for NoteVersion {
    fn from(version: versions::Version) -> NoteVersion {
        NoteVersion {
            day: version.day.to_string(),
            place: version.place,
            changed: version.changed.format("%Y-%m-%dT%H:%M:%S").to_string(),
            words: version.words,
        }
    }
}

/// The earlier versions of a note in the daily backups, newest first.
#[tauri::command]
pub async fn note_versions(
    path: String,
    state: State<'_, AppState>,
) -> CmdResult<Vec<NoteVersion>> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let found = versions::of(&vault, &backups(&vault)?, &path).or_message()?;
    Ok(found.into_iter().map(NoteVersion::from).collect())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingNote {
    title: String,
    version: NoteVersion,
}

/// Notes the daily backups have that aren't on the bookshelf any more.
#[tauri::command]
pub async fn missing_notes(state: State<'_, AppState>) -> CmdResult<Vec<MissingNote>> {
    let vault = state.vault()?;
    let found = versions::missing(&vault, &backups(&vault)?).or_message()?;
    Ok(found
        .into_iter()
        .map(|missing| MissingNote {
            title: missing.title,
            version: missing.version.into(),
        })
        .collect())
}

/// Returns a missing note to its place on the bookshelf. Returns its path.
#[tauri::command]
pub async fn bring_back_note(version: Earlier, state: State<'_, AppState>) -> CmdResult<String> {
    let vault = state.vault()?;
    let folder = backups(&vault)?;
    let path = versions::bring_back(&vault, &folder, version.day, &version.place).or_message()?;
    Ok(path.display().to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compared {
    /// Identifies this computer's version as it was compared.
    hash: String,
    /// Identifies the other version, which cloud storage may still change.
    other_hash: String,
    properties: Vec<PropertyDifference>,
    parts: Vec<ComparedPart>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PropertyDifference {
    key: String,
    /// A string or a list of them, or null where the property isn't set.
    here: Option<Value>,
    other: Option<Value>,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ComparedPart {
    Same {
        text: String,
    },
    Different {
        here: Vec<ComparedPiece>,
        other: Vec<ComparedPiece>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ComparedPiece {
    text: String,
    differs: bool,
}

fn compared_pieces(pieces: Vec<compare::Piece>) -> Vec<ComparedPiece> {
    pieces
        .into_iter()
        .map(|piece| ComparedPiece {
            text: piece.text,
            differs: piece.differs,
        })
        .collect()
}

/// Compares this computer's version of a waiting note with the other computer's, or with the
/// second copy at `copy`; or any note with an `earlier` version of it.
#[tauri::command]
pub async fn compare_versions(
    path: String,
    copy: Option<String>,
    earlier: Option<Earlier>,
    state: State<'_, AppState>,
) -> CmdResult<Compared> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let here = fs::read_to_string(&path).or_message()?;
    let other = OtherVersion::of(&vault, &path, copy.as_deref(), earlier)?.text(&vault, &path)?;
    let comparison = compare::compare(&here, &other);
    Ok(Compared {
        hash: note::content_hash(&here),
        other_hash: note::content_hash(&other),
        properties: comparison
            .properties
            .into_iter()
            .map(|difference| PropertyDifference {
                key: difference.key,
                here: difference.here.map(property_json),
                other: difference.other.map(property_json),
            })
            .collect(),
        parts: comparison
            .parts
            .into_iter()
            .map(|part| match part {
                compare::Part::Same(text) => ComparedPart::Same { text },
                compare::Part::Different(difference) => ComparedPart::Different {
                    here: compared_pieces(difference.here),
                    other: compared_pieces(difference.other),
                },
            })
            .collect(),
    })
}

/// Saves a note put together from the two versions compared, which settles a waiting note: the
/// other's value of each property in `properties`, and at each difference, `here`, `other` or
/// `both`. Nothing is written if either version changed since they were compared (`base_hash` and
/// `other_hash`).
// One argument for each thing the interface sends.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn combine_versions(
    path: String,
    copy: Option<String>,
    earlier: Option<Earlier>,
    base_hash: String,
    other_hash: String,
    properties: Vec<String>,
    picks: Vec<String>,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let here = fs::read_to_string(&path).or_message()?;
    let version = OtherVersion::of(&vault, &path, copy.as_deref(), earlier)?;
    let other = version.text(&vault, &path)?;
    if note::content_hash(&here) != base_hash || note::content_hash(&other) != other_hash {
        return Err(
            "This note changed while you were comparing. Compare the two versions again.".into(),
        );
    }
    let picks = picks
        .iter()
        .map(|pick| match pick.as_str() {
            "here" => Ok(compare::Pick::Here),
            "other" => Ok(compare::Pick::Other),
            "both" => Ok(compare::Pick::Both),
            other => Err(format!("unknown choice {other}")),
        })
        .collect::<CmdResult<Vec<_>>>()?;
    let combined = compare::combine(&here, &other, &properties, &picks).or_message()?;
    version.combine(&vault, &path, combined)
}

/// Settles a waiting note, using the other computer's version or keeping this one.
#[tauri::command]
pub async fn decide_version(
    path: String,
    copy: Option<String>,
    use_other: bool,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let choice = if use_other {
        sync::Choice::TheOther
    } else {
        sync::Choice::ThisOne
    };
    match copy {
        Some(copy) => {
            let copy = copies::find(&path, &note_path(&vault, &copy)?).or_message()?;
            copies::decide(&copy, choice, to_trash).or_message()
        }
        None => sync::decide(&vault, &path, choice).or_message(),
    }
}

/// Copies a bookshelf from the repository at `address` into a new folder in `place`, and opens it.
#[tauri::command]
pub async fn clone_bookshelf(
    address: String,
    place: String,
    state: State<'_, AppState>,
    window: WebviewWindow,
) -> CmdResult<VaultInfo> {
    let root = sync::clone(&address, Path::new(&place)).or_message()?;
    enter(&root, &state, &window)
}

/// Records the open bookshelf's changes in its history, if it keeps one. Returns what was
/// recorded, or nothing if nothing but the writing log changed.
#[tauri::command]
pub async fn record_history(state: State<'_, AppState>) -> CmdResult<Option<Recorded>> {
    let vault = state.vault()?;
    Ok(git::commit(&vault).or_message()?.map(recorded))
}

/// Saves the bookshelf's settings in its config file, keeping the file's comments. An empty author
/// or spelling list is unset, so the defaults apply.
#[tauri::command]
pub async fn save_settings(
    daily_goal: u64,
    author: String,
    contact: Vec<String>,
    paper: String,
    spelling: Vec<String>,
    state: State<'_, AppState>,
    window: WebviewWindow,
) -> CmdResult<VaultInfo> {
    let root = state.vault()?.root;
    let author = Some(author.trim()).filter(|author| !author.is_empty());
    let spelling: Vec<toml::Value> = spelling
        .iter()
        .map(|code| code.trim())
        .filter(|code| !code.is_empty())
        .map(|code| toml::Value::String(code.to_string()))
        .collect();
    let spelling = (!spelling.is_empty()).then_some(toml::Value::Array(spelling));
    let contact: Vec<toml::Value> = contact
        .iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| toml::Value::String(line.to_string()))
        .collect();
    let contact = (!contact.is_empty()).then_some(toml::Value::Array(contact));
    let paper = ["a4", "letter"]
        .contains(&paper.as_str())
        .then(|| toml::Value::String(paper.clone()));
    let goal =
        i64::try_from(daily_goal).map_err(|_| "That daily goal is too large.".to_string())?;
    for (key, value) in [
        ("daily_goal", Some(toml::Value::Integer(goal))),
        (
            "author",
            author.map(|author| toml::Value::String(author.to_string())),
        ),
        ("contact", contact),
        ("paper", paper),
        ("spelling", spelling),
    ] {
        config::set_bookshelf_setting(&root, key, value).or_message()?;
    }
    let vault = state.vault()?;
    apply_spelling(&window, spelling_languages(&vault));
    Ok(vault_info(&vault))
}

/// Saves this computer's backup settings: whether the app backs up by itself, and where copies go
/// (`None` for Story Time's data folder).
#[tauri::command]
pub async fn set_backup(
    on: bool,
    folder: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<SettingsInfo> {
    config::set_user_setting("backup", Some(toml::Value::Boolean(on))).or_message()?;
    config::set_user_setting("backup_folder", folder.map(toml::Value::String)).or_message()?;
    settings(state).await
}

/// Backs up the open bookshelf, if this computer does: with `daily`, only when there is no copy
/// from today yet. Returns the copy made, if one was.
#[tauri::command]
pub async fn back_up(daily: bool, state: State<'_, AppState>) -> CmdResult<Option<String>> {
    let vault = state.vault()?;
    if !config::UserConfig::load().or_message()?.backs_up() {
        return Ok(None);
    }
    let folder = backups(&vault)?;
    let now = Local::now().naive_local();
    if daily && backup::has_copy(&folder, now.date()) {
        return Ok(None);
    }
    let copy = backup::back_up(&vault, &folder, now).or_message()?;
    Ok(copy.map(|path| path.display().to_string()))
}

/// Upgrades the open vault to the current format, after backing it up. Returns where the backup is,
/// relative to the vault.
#[tauri::command]
pub async fn upgrade_vault(state: State<'_, AppState>) -> CmdResult<String> {
    let vault = state.any_vault()?;
    let plan = upgrade::plan(&vault).or_message()?;
    let backup = upgrade::apply(&vault, &plan, Local::now().naive_local()).or_message()?;
    Ok(vault.display(&backup))
}

#[tauri::command]
pub fn choices() -> Choices {
    let strings = |items: &[&str]| items.iter().map(|item| item.to_string()).collect();
    Choices {
        forms: Form::ALL
            .map(|form| Choice {
                key: form.key().into(),
                label: form.label().into(),
                detail: format!(
                    "{} · default target {}",
                    form.range(),
                    thousands(form.default_target() as i64)
                ),
            })
            .into(),
        structures: STRUCTURES
            .map(|structure| Choice {
                key: structure.key.into(),
                label: structure.name.into(),
                detail: structure.summary.into(),
            })
            .into(),
        formats: Format::ALL
            .map(|format| Choice {
                key: format.key().into(),
                label: format.name().into(),
                detail: format.describe().into(),
            })
            .into(),
        scene_statuses: strings(&SCENE_STATUSES),
        book_statuses: strings(&BOOK_STATUSES),
    }
}

#[tauri::command]
pub async fn list_projects(state: State<'_, AppState>) -> CmdResult<Vec<ProjectSummary>> {
    state
        .vault()?
        .projects()
        .or_message()?
        .iter()
        .map(project_summary)
        .collect()
}

#[tauri::command]
pub async fn project_tree(
    slug: String,
    book: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<ProjectTree> {
    let (vault, project) = state.project(&slug)?;
    let books = project.books().or_message()?;
    let open = match book {
        Some(book) => books.iter().find(|b| b.slug == book).or(books.first()),
        None => books.first(),
    };
    let book = open.map(book_tree).transpose()?;
    let refs = |kind| -> CmdResult<Vec<NoteRef>> {
        Ok(project
            .notes(kind)
            .or_message()?
            .iter()
            .map(note_ref)
            .collect())
    };
    let research = |dir: &Path| -> CmdResult<Vec<NoteRef>> {
        Ok(scratchpad::research(dir)
            .or_message()?
            .iter()
            .map(note_ref)
            .collect())
    };
    let scraps = |scratchpad: Scratchpad| scratchpad.notes.iter().map(scrap_ref).collect();
    let timeline = project.timeline_path();
    let timeline = if timeline.is_file() {
        Some(note_ref(&Note::load(&timeline).or_message()?))
    } else {
        None
    };
    Ok(ProjectTree {
        project: project_summary(&project)?,
        project_note: note_ref(&project.note),
        book,
        characters: refs(NoteKind::Character)?,
        locations: refs(NoteKind::Location)?,
        world: refs(NoteKind::World)?,
        timeline,
        research: research(&project.research_dir())?,
        scratchpad: scraps(Scratchpad::of_project(&project).or_message()?),
        vault_research: research(&vault.research_dir())?,
        vault_scratchpad: scraps(Scratchpad::of_vault(&vault).or_message()?),
    })
}

#[tauri::command]
pub async fn read_note(path: String, state: State<'_, AppState>) -> CmdResult<NoteDoc> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let content = fs::read_to_string(&path).or_message()?;
    let note = Note::parse(&path, &content);
    let (kind, project, book) = classify(&vault, &path);
    let title = if kind == "scrap" {
        scratchpad::label(&note)
    } else {
        note.title()
    };
    Ok(NoteDoc {
        path: path.display().to_string(),
        name: note.name.clone(),
        kind,
        project,
        book,
        title,
        properties: properties_json(&note),
        hash: note::content_hash(&content),
        words: note.words(),
        body: note.body,
    })
}

/// Saves a new body and/or property values. Unless `force` is set, nothing is written if the
/// file changed on disk since `base_hash` (in Obsidian, or through a sync service).
#[tauri::command]
pub async fn save_note(
    path: String,
    body: Option<String>,
    properties: Option<Map<String, Value>>,
    base_hash: String,
    force: bool,
    state: State<'_, AppState>,
) -> CmdResult<SaveResult> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let updates: Vec<(&str, PropertyValue)> = properties
        .iter()
        .flatten()
        .map(|(key, value)| (key.as_str(), property_value(value)))
        .collect();
    let saved = note::save(&path, body.as_deref(), &updates, &base_hash, force).or_message()?;
    Ok(match saved {
        Saved::Written { hash, words } => SaveResult {
            conflict: false,
            hash,
            words,
        },
        Saved::Conflict { hash } => SaveResult {
            conflict: true,
            hash,
            words: 0,
        },
    })
}

/// Counts words in note text by the same rules as everywhere else.
#[tauri::command]
pub fn count_words(text: String) -> usize {
    words::count_words(&text)
}

/// Where a new book went: its project and its own slug.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedBook {
    project: String,
    book: String,
    title: String,
    /// The book's first scene, empty and ready to write in.
    scene: String,
}

fn created_book(project: &Project, book: &Book, scene: &Path) -> CreatedBook {
    CreatedBook {
        project: project.slug.clone(),
        title: book.title(),
        book: book.slug.clone(),
        scene: scene.display().to_string(),
    }
}

fn new_book<'a>(
    title: &'a str,
    form: &str,
    target: Option<u64>,
    structure: &str,
) -> CmdResult<NewBook<'a>> {
    Ok(NewBook {
        title,
        form: Form::from_key(form).ok_or_else(|| format!("unknown form \"{form}\""))?,
        target,
        structure: structures::find(structure)
            .ok_or_else(|| format!("unknown structure \"{structure}\""))?,
        premise: None,
    })
}

/// Starts a project: a world, and its first book.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn create_project(
    title: String,
    world: Option<String>,
    form: String,
    target: Option<u64>,
    structure: String,
    from_idea: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<CreatedBook> {
    let vault = state.vault()?;
    let spec = NewProject {
        world: world.as_deref().filter(|world| !world.trim().is_empty()),
        book: new_book(&title, &form, target, &structure)?,
    };
    let idea = from_idea.as_deref().filter(|idea| !idea.trim().is_empty());
    let now = Local::now().naive_local();
    let (project, book) = scaffold::start_project(&vault, &spec, idea, now).or_message()?;
    let scene = start::first_scene(&vault, &project, &book, now).or_message()?;
    Ok(created_book(&project, &book, &scene))
}

/// Adds another book to a project.
#[tauri::command]
pub async fn create_book(
    slug: String,
    title: String,
    form: String,
    target: Option<u64>,
    structure: String,
    state: State<'_, AppState>,
) -> CmdResult<CreatedBook> {
    let (vault, project) = state.project(&slug)?;
    let spec = new_book(&title, &form, target, &structure)?;
    let now = Local::now().naive_local();
    let book = scaffold::start_book(&vault, &project, &spec, now).or_message()?;
    let scene = start::first_scene(&vault, &project, &book, now).or_message()?;
    Ok(created_book(&project, &book, &scene))
}

/// What the writer has changed about how a Word document splits (`import::Choices`). Lines and
/// scenes go by their place in the document.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChoices {
    /// Roles, by kind of line and by single line.
    kinds: HashMap<String, String>,
    lines: HashMap<usize, String>,
    titles: HashMap<usize, String>,
    names: HashMap<usize, String>,
    leave: HashSet<usize>,
    no_title_page: bool,
}

impl ImportChoices {
    fn read(self) -> CmdResult<import::Choices> {
        let role = |key: &str| Role::from_key(key).ok_or_else(|| format!("unknown role \"{key}\""));
        let kind = |key: &str| {
            import::Kind::from_key(key).ok_or_else(|| format!("unknown kind \"{key}\""))
        };
        let mut choices = import::Choices {
            titles: self.titles,
            names: self.names,
            leave: self.leave,
            no_title_page: self.no_title_page,
            ..import::Choices::default()
        };
        for (key, chosen) in &self.kinds {
            choices.kinds.insert(kind(key)?, role(chosen)?);
        }
        for (at, chosen) in &self.lines {
            choices.lines.insert(*at, role(chosen)?);
        }
        Ok(choices)
    }
}

/// How a Word document would split into a book.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
    file: String,
    title: String,
    form: &'static str,
    words: usize,
    scenes: usize,
    kinds: Vec<ImportKind>,
    title_page: Option<ImportScene>,
    parts: Vec<ImportPart>,
    /// What didn't come across as it was, a sentence for each.
    notes: Vec<String>,
    hash: String,
}

/// A kind of line that divides the document, or could.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportKind {
    key: String,
    label: String,
    role: &'static str,
    roles: Vec<&'static str>,
    count: usize,
    examples: Vec<String>,
}

/// The line a chapter or scene starts at.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportLine {
    at: usize,
    roles: Vec<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportPart {
    start: Option<ImportLine>,
    title: Option<String>,
    chapters: Vec<ImportChapter>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportChapter {
    start: Option<ImportLine>,
    title: Option<String>,
    number: Option<usize>,
    scenes: Vec<ImportScene>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportScene {
    at: usize,
    start: Option<ImportLine>,
    name: String,
    opening: String,
    words: usize,
    wanted: bool,
}

fn role_keys(kind: import::Kind) -> Vec<&'static str> {
    kind.roles().iter().map(|role| role.key()).collect()
}

fn import_line(at: usize, kind: import::Kind) -> ImportLine {
    ImportLine {
        at,
        roles: role_keys(kind),
    }
}

fn import_scene(scene: &import::Scene) -> ImportScene {
    ImportScene {
        at: scene.at,
        start: scene.start.map(|(at, kind)| import_line(at, kind)),
        name: scene.name.clone(),
        opening: scene.opening.clone(),
        words: scene.words,
        wanted: scene.wanted,
    }
}

/// Reads a Word document and works out how it would split, without making anything.
#[tauri::command]
pub async fn read_word(path: PathBuf, choices: ImportChoices) -> CmdResult<ImportPlan> {
    let plan = Plan::of(&path, &choices.read()?).or_message()?;
    let name = path.file_name().unwrap_or_default();
    let chapter = |chapter: &import::Chapter| ImportChapter {
        start: chapter.start.map(|(at, kind)| import_line(at, kind)),
        title: chapter.title.clone(),
        number: chapter.number,
        scenes: chapter.scenes.iter().map(import_scene).collect(),
    };
    let part = |part: &import::Part| ImportPart {
        start: part.start.map(|(at, kind)| import_line(at, kind)),
        title: part.title.clone(),
        chapters: part.chapters.iter().map(chapter).collect(),
    };
    let kind = |divider: &import::Divider| ImportKind {
        key: divider.kind.key(),
        label: divider.kind.label(),
        role: divider.role.key(),
        roles: role_keys(divider.kind),
        count: divider.count,
        examples: divider.examples.clone(),
    };
    Ok(ImportPlan {
        file: name.to_string_lossy().into_owned(),
        form: plan.form().key(),
        words: plan.words,
        scenes: plan.scenes().filter(|scene| scene.wanted).count(),
        kinds: plan.kinds.iter().map(kind).collect(),
        title_page: plan.title_page.as_ref().map(import_scene),
        parts: plan.parts.iter().map(part).collect(),
        notes: plan.notes(),
        title: plan.title,
        hash: plan.hash,
    })
}

/// Makes a book from a Word document, split as `read_word` last showed: in the project `slug`, or
/// in a new one for `world`.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn import_word(
    path: PathBuf,
    hash: String,
    choices: ImportChoices,
    title: String,
    slug: Option<String>,
    world: Option<String>,
    form: String,
    target: Option<u64>,
    state: State<'_, AppState>,
) -> CmdResult<CreatedBook> {
    let vault = state.vault()?;
    let project = slug.map(|slug| state.project(&slug)).transpose()?;
    let new = NewImport {
        title: title.trim(),
        project: project.as_ref().map(|(_, project)| project),
        world: world.as_deref().filter(|world| !world.trim().is_empty()),
        form: Form::from_key(&form).ok_or_else(|| format!("unknown form \"{form}\""))?,
        target,
        structure: &structures::THREE_ACT,
    };
    let now = Local::now().naive_local();
    let made = import::import(&vault, &path, &hash, &choices.read()?, &new, now).or_message()?;
    Ok(created_book(&made.project, &made.book, &made.scene))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddedNote {
    #[serde(flatten)]
    note: NoteRef,
    /// Another note with the same name elsewhere in the vault, which makes links ambiguous.
    same_name: Option<String>,
}

fn added_note(vault: &Vault, added: scaffold::NewNote) -> CmdResult<AddedNote> {
    Ok(AddedNote {
        note: note_ref(&Note::load(&added.path).or_message()?),
        same_name: added.same_name.map(|path| vault.display(&path)),
    })
}

/// Adds a character, location or world note to the project's world bible.
#[tauri::command]
pub async fn add_note(
    slug: String,
    kind: String,
    name: String,
    state: State<'_, AppState>,
) -> CmdResult<AddedNote> {
    let kind = NoteKind::from_key(&kind).ok_or_else(|| format!("unknown note kind \"{kind}\""))?;
    let (vault, project) = state.project(&slug)?;
    let added = scaffold::add_note(&vault, &project, kind, &name, Local::now().date_naive())
        .or_message()?;
    added_note(&vault, added)
}

/// Adds a scene to a book: at the end of chapter `chapter` (counting from 0), else at the end of
/// the contents as a chapter of its own, or with `unplaced`, outside the contents.
#[tauri::command]
pub async fn add_scene(
    slug: String,
    book: Option<String>,
    name: String,
    chapter: Option<usize>,
    unplaced: bool,
    state: State<'_, AppState>,
) -> CmdResult<AddedNote> {
    let (vault, project, book) = state.book(&slug, book.as_deref())?;
    let place = match (unplaced, chapter) {
        (true, _) => Place::Unplaced,
        (false, Some(n)) => Place::Chapter(n),
        (false, None) => Place::End,
    };
    let added = scaffold::add_scene(
        &vault,
        &project,
        &book,
        &name,
        place,
        Local::now().date_naive(),
    )
    .or_message()?;
    added_note(&vault, added)
}

/// Where the Board moves a scene: `{"before": path}`, `{"chapter": n}`, `"end"` or `"unplaced"`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SceneSpot {
    Before(String),
    Chapter(usize),
    End,
    Unplaced,
}

/// Where the Board moves a chapter: `{"before": n}`, `{"after": n}` or `{"part": n}`.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChapterPlace {
    Before(usize),
    After(usize),
    Part(usize),
}

/// Keeps a move to undo later, on this computer. The move itself is done either way.
fn keep_for_undo(
    vault: &Vault,
    book: &Book,
    base_hash: &str,
    moved: Option<Moved>,
) -> CmdResult<bool> {
    let Some(moved) = moved else {
        return Ok(false);
    };
    Undo::for_vault(vault)
        .and_then(|undo| undo.record(book, base_hash, &moved))
        .map_err(|e| format!("Moved {}, but the move can't be undone: {e:#}", moved.what))?;
    Ok(true)
}

/// Moves a scene in a book's contents, unless the book note has changed since `base_hash`, and
/// keeps the move to undo. Returns whether anything moved.
#[tauri::command]
pub async fn move_scene(
    slug: String,
    book: Option<String>,
    base_hash: String,
    scene: String,
    to: SceneSpot,
    state: State<'_, AppState>,
) -> CmdResult<bool> {
    let (vault, _, book) = state.book(&slug, book.as_deref())?;
    let scene = note_path(&vault, &scene)?;
    let to = match to {
        SceneSpot::Before(other) => Spot::Before(note_path(&vault, &other)?),
        SceneSpot::Chapter(n) => Spot::Chapter(n),
        SceneSpot::End => Spot::End,
        SceneSpot::Unplaced => Spot::Unplaced,
    };
    let moved = contents::move_scene(&vault, &book, &base_hash, &scene, &to).or_message()?;
    keep_for_undo(&vault, &book, &base_hash, moved)
}

/// Moves a chapter, counting from 0 across parts, with its scenes, unless the book note has
/// changed since `base_hash`, and keeps the move to undo. Returns whether anything moved.
#[tauri::command]
pub async fn move_chapter(
    slug: String,
    book: Option<String>,
    base_hash: String,
    chapter: usize,
    to: ChapterPlace,
    state: State<'_, AppState>,
) -> CmdResult<bool> {
    let (vault, _, book) = state.book(&slug, book.as_deref())?;
    let to = match to {
        ChapterPlace::Before(n) => ChapterSpot::Before(n),
        ChapterPlace::After(n) => ChapterSpot::After(n),
        ChapterPlace::Part(n) => ChapterSpot::Part(n),
    };
    let moved = contents::move_chapter(&book, &base_hash, chapter, to).or_message()?;
    keep_for_undo(&vault, &book, &base_hash, moved)
}

/// What deleting a chapter did: its heading, the scenes that went to the trash with it (none
/// when they stayed in the book, unplaced), and whether it can be undone.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedChapter {
    heading: String,
    trashed: Vec<String>,
    undoable: bool,
}

/// Deletes a chapter, counting from 0 across parts, from a book's contents, unless the book note
/// has changed since `base_hash`. Its scenes stay in the book, unplaced, and the deletion can be
/// undone like a move; with `with_scenes`, they go to the system trash as well, which can't be.
#[tauri::command]
pub async fn delete_chapter(
    slug: String,
    book: Option<String>,
    base_hash: String,
    chapter: usize,
    with_scenes: bool,
    state: State<'_, AppState>,
) -> CmdResult<DeletedChapter> {
    let (vault, _, book) = state.book(&slug, book.as_deref())?;
    if with_scenes {
        let (heading, trashed) =
            delete::delete_chapter_and_scenes(&vault, &book, &base_hash, chapter, to_trash)
                .or_message()?;
        return Ok(DeletedChapter {
            heading,
            trashed,
            undoable: false,
        });
    }
    let deleted = contents::delete_chapter(&book, &base_hash, chapter).or_message()?;
    let heading = deleted.what.clone();
    keep_for_undo(&vault, &book, &base_hash, Some(deleted))?;
    Ok(DeletedChapter {
        heading,
        trashed: Vec::new(),
        undoable: true,
    })
}

/// Undoes the book's latest move on the Board, kept on this computer, unless the book note has
/// changed since. Returns what moved back: a scene's name or a chapter's heading, or `None` if
/// there's no move to undo.
#[tauri::command]
pub async fn undo_move(
    slug: String,
    book: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<Option<String>> {
    let (vault, _, book) = state.book(&slug, book.as_deref())?;
    Undo::for_vault(&vault)
        .and_then(|undo| undo.undo(&book))
        .or_message()
}

/// What a rename did: where the note is now, its name, and how many links changed in how many
/// notes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RenamedNote {
    path: String,
    name: String,
    links: usize,
    notes: usize,
    /// Another note with the same file name, which makes bare links to it ambiguous in Obsidian.
    same_name: Option<String>,
    /// What the note is ("project" and "book" move a folder), and the project and book it
    /// belonged to before and belongs to now.
    kind: String,
    old_project: Option<String>,
    old_book: Option<String>,
    project: Option<String>,
    book: Option<String>,
    /// Where the open note is now, if it moved with the rename.
    open_now: Option<String>,
}

/// Renames a note: a scene, world-bible note or research note, or a book or world through its own
/// note, which renames its folder too. Its name, its file name and every link to it change
/// together. With no name, it keeps its name and its file is renamed to match. `open` is the note
/// open in the editor, so the interface can follow it if it moved.
#[tauri::command]
pub async fn rename_note(
    path: String,
    name: Option<String>,
    open: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<RenamedNote> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let open = open.and_then(|open| canonical(Path::new(&open)).ok());
    let renamed = rename::rename(&vault, &path, name.as_deref()).or_message()?;
    let (_, old_project, old_book) = classify(&vault, &path);
    let (kind, project, book) = classify(&vault, &renamed.path);
    let open_now = open.and_then(|open| {
        renamed
            .moved
            .iter()
            .find(|(from, _)| *from == open)
            .map(|(_, to)| to.display().to_string())
    });
    Ok(RenamedNote {
        path: renamed.path.display().to_string(),
        name: renamed.name,
        links: renamed.links,
        notes: renamed.notes,
        same_name: renamed.same_name.map(|path| vault.display(&path)),
        kind,
        old_project,
        old_book,
        project,
        book,
        open_now,
    })
}

/// Moves a file or folder to the system trash, where it can be restored.
fn to_trash(path: &Path) -> anyhow::Result<()> {
    trash::delete(path).map_err(|e| anyhow::anyhow!("couldn't move it to the trash: {e}"))
}

/// What deleting a book did: its title, and how many of its scenes moved to its world's
/// scratchpad.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeletedBook {
    title: String,
    kept: usize,
}

/// Deletes a book. Its scenes move to its world's scratchpad, unless `with_scenes`, and the rest
/// of its folder goes to the system trash; it comes out of the world's list of books. Its undo
/// history on this computer is forgotten.
#[tauri::command]
pub async fn delete_book(
    slug: String,
    book: String,
    with_scenes: bool,
    state: State<'_, AppState>,
) -> CmdResult<DeletedBook> {
    let (vault, project, book) = state.book(&slug, Some(&book))?;
    let deleted =
        delete::delete_book(&vault, &project, &book, with_scenes, to_trash).or_message()?;
    if let Ok(undo) = Undo::for_vault(&vault) {
        undo.forget(&book).ok();
    }
    Ok(DeletedBook {
        title: deleted.title,
        kept: deleted.kept,
    })
}

/// Deletes a world, sending its whole folder to the system trash in one piece. Its books' undo
/// histories on this computer are forgotten. Returns its title.
#[tauri::command]
pub async fn delete_project(slug: String, state: State<'_, AppState>) -> CmdResult<String> {
    let (vault, project) = state.project(&slug)?;
    let books = project.books().or_message()?;
    let title = delete::delete_project(&vault, &project, to_trash).or_message()?;
    if let Ok(undo) = Undo::for_vault(&vault) {
        for book in &books {
            undo.forget(book).ok();
        }
    }
    Ok(title)
}

/// Links to a note from other notes, which deleting it would leave leading nowhere.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NoteLinks {
    links: usize,
    notes: usize,
}

#[tauri::command]
pub async fn links_to_note(path: String, state: State<'_, AppState>) -> CmdResult<NoteLinks> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    let (links, notes) = delete::links_to(&vault, &path).or_message()?;
    Ok(NoteLinks { links, notes })
}

/// Deletes a scene, world-bible note, research or scrap by moving it to the system trash, where
/// it can be restored; a scene comes out of its book's contents first. Returns its name.
#[tauri::command]
pub async fn delete_note(path: String, state: State<'_, AppState>) -> CmdResult<String> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    delete::delete(&vault, &path, to_trash).or_message()
}

/// Where a cut or put-back scene is now, and how many links were rewritten in how many notes.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelocatedNote {
    path: String,
    name: String,
    links: usize,
    notes: usize,
}

fn relocated(moved: delete::Relocated) -> RelocatedNote {
    RelocatedNote {
        path: moved.path.display().to_string(),
        name: moved.name,
        links: moved.links,
        notes: moved.notes,
    }
}

/// Cuts a scene from its book to its world's scratchpad, out of the book's contents.
#[tauri::command]
pub async fn cut_scene(path: String, state: State<'_, AppState>) -> CmdResult<RelocatedNote> {
    let vault = state.vault()?;
    let path = note_path(&vault, &path)?;
    Ok(relocated(delete::cut(&vault, &path).or_message()?))
}

/// Uses a scrap in a book, as an unplaced scene: a cut scene goes back as it was, and any other
/// scrap becomes a scene called `name` (or its own name), keeping its text exactly.
#[tauri::command]
pub async fn use_scrap(
    path: String,
    slug: String,
    book: Option<String>,
    name: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<RelocatedNote> {
    let (vault, _, book) = state.book(&slug, book.as_deref())?;
    let path = note_path(&vault, &path)?;
    let used = delete::use_scrap(&vault, &path, &book, name.as_deref()).or_message()?;
    Ok(relocated(used))
}

/// The project with this slug, or `None` for the vault itself.
fn owner(state: &AppState, slug: Option<&str>) -> CmdResult<(Vault, Option<Project>)> {
    match slug {
        Some(slug) => {
            let (vault, project) = state.project(slug)?;
            Ok((vault, Some(project)))
        }
        None => Ok((state.vault()?, None)),
    }
}

/// Adds an empty scrap to a project's scratchpad, or with no project, the vault's.
#[tauri::command]
pub async fn add_scrap(slug: Option<String>, state: State<'_, AppState>) -> CmdResult<AddedNote> {
    let (vault, project) = owner(&state, slug.as_deref())?;
    let added = scaffold::add_scrap(
        &vault,
        project.as_ref(),
        "",
        None,
        Local::now().naive_local(),
    )
    .or_message()?;
    added_note(&vault, added)
}

/// Adds a research note to a project, or with no project, to the vault.
#[tauri::command]
pub async fn add_research(
    slug: Option<String>,
    name: String,
    state: State<'_, AppState>,
) -> CmdResult<AddedNote> {
    let (vault, project) = owner(&state, slug.as_deref())?;
    let research = NewResearch {
        name: &name,
        source: None,
        text: None,
        by_agent: false,
    };
    let added = scaffold::add_research(
        &vault,
        project.as_ref(),
        &research,
        Local::now().date_naive(),
    )
    .or_message()?;
    added_note(&vault, added)
}

/// A link from one note to another that both Story Time and Obsidian follow.
#[tauri::command]
pub async fn link_for(from: String, to: String, state: State<'_, AppState>) -> CmdResult<String> {
    let vault = state.vault()?;
    let (from, to) = (note_path(&vault, &from)?, note_path(&vault, &to)?);
    let note = Note::load(&to).or_message()?;
    Ok(LinkIndex::build(&vault)
        .or_message()?
        .link(&from, &to, &note.title()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TodayInfo {
    words: i64,
    goal: u64,
    streak: u32,
}

/// Words written today, counted live from the files without adding to the writing log.
#[tauri::command]
pub async fn writing_today(state: State<'_, AppState>) -> CmdResult<TodayInfo> {
    let vault = state.vault()?;
    let now = Local::now().naive_local();
    let measured = vault.measure().or_message()?;
    let history = History::load(&vault.history_path())
        .or_message()?
        .preview(now, &vault.counts(&measured).or_message()?);
    Ok(TodayInfo {
        words: history.written_on(now.date(), None),
        goal: vault.config.daily_goal,
        streak: history.streak(now.date()),
    })
}

/// Adds current word counts to the writing log.
#[tauri::command]
pub async fn record_snapshot(state: State<'_, AppState>) -> CmdResult<()> {
    state
        .vault()?
        .snapshot(Local::now().naive_local())
        .or_message()
        .map(drop)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackfillInfo {
    /// Days of git history read.
    days: usize,
    /// Days whose words written changed.
    changed: usize,
}

/// Fills in the writing log from the bookshelf's git history, so days written while Story Time
/// was closed count on the day they were written.
#[tauri::command]
pub async fn fill_in_from_git(state: State<'_, AppState>) -> CmdResult<BackfillInfo> {
    let vault = state.vault()?;
    let filled = git::backfill(&vault, Local::now().naive_local(), true).or_message()?;
    Ok(BackfillInfo {
        days: filled.days.len(),
        changed: filled.changed.len(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusCount {
    status: String,
    scenes: usize,
    words: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayWords {
    date: String,
    words: i64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BookProgress {
    book: BookSummary,
    /// Words in the placed scenes: the manuscript.
    placed_words: u64,
    /// The project's title: the world the book is set in.
    world_title: String,
    genre: Vec<String>,
    length_label: Option<String>,
    length_range: Option<String>,
    pages: u64,
    reading_minutes: u64,
    days_left: Option<i64>,
    words_per_day: Option<u64>,
    today: i64,
    goal: u64,
    statuses: Vec<StatusCount>,
    characters: usize,
    locations: usize,
    world: usize,
    history: Vec<DayWords>,
}

#[tauri::command]
pub async fn book_progress(
    slug: String,
    book: Option<String>,
    days: u32,
    state: State<'_, AppState>,
) -> CmdResult<BookProgress> {
    let (vault, _, wanted) = state.book(&slug, book.as_deref())?;
    let now = Local::now().naive_local();
    let today = now.date();
    let measured = vault.measure().or_message()?;
    let history = History::load(&vault.history_path())
        .or_message()?
        .preview(now, &vault.counts(&measured).or_message()?);
    let Measured {
        project,
        book,
        contents,
        words,
    } = measured
        .into_iter()
        .find(|m| m.book.dir == wanted.dir)
        .ok_or_else(|| format!("no book \"{}\"", wanted.slug))?;

    let remaining = book.target().map(|target| target.saturating_sub(words));
    let days_left = book
        .deadline()
        .map(|deadline| (deadline - today).num_days());
    let words_per_day = match (remaining, days_left) {
        (Some(remaining), Some(days)) if remaining > 0 && days > 0 => {
            Some(remaining.div_ceil(days as u64))
        }
        _ => None,
    };
    let placed = contents.placed_words();
    let length = (placed > 0).then(|| Form::for_length(placed));

    let mut statuses: Vec<StatusCount> = Vec::new();
    for scene in contents.scenes() {
        let status = scene.status().unwrap_or_else(|| "no status".to_string());
        match statuses.iter_mut().find(|count| count.status == status) {
            Some(count) => {
                count.scenes += 1;
                count.words += scene.words as u64;
            }
            None => statuses.push(StatusCount {
                status,
                scenes: 1,
                words: scene.words as u64,
            }),
        }
    }

    let daily = history.daily(Some(&book.log_key()));
    let history_days = (0..u64::from(days))
        .rev()
        .filter_map(|back| today.checked_sub_days(Days::new(back)))
        .map(|day| DayWords {
            date: day.to_string(),
            words: daily.get(&day).copied().unwrap_or(0),
        })
        .collect();
    let count = |kind| project.notes(kind).map(|notes| notes.len()).or_message();

    Ok(BookProgress {
        book: book_summary(&book, &contents),
        placed_words: placed,
        world_title: project.title(),
        genre: project.genre(),
        length_label: length.map(|form| form.label().to_string()),
        length_range: length.map(|form| form.range().to_string()),
        pages: placed.div_ceil(vault.config.words_per_page.max(1)),
        reading_minutes: placed.div_ceil(vault.config.reading_wpm.max(1)),
        days_left,
        words_per_day,
        today: history.written_on(today, Some(&book.log_key())),
        goal: vault.config.daily_goal,
        statuses,
        characters: count(NoteKind::Character)?,
        locations: count(NoteKind::Location)?,
        world: count(NoteKind::World)?,
        history: history_days,
    })
}

/// One of Check's suggestions, by what it's about, for `ignore_suggestions`.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionRef {
    kind: String,
    about: Vec<String>,
}

impl From<Suggestion> for SuggestionRef {
    fn from(suggestion: Suggestion) -> SuggestionRef {
        SuggestionRef {
            kind: suggestion.kind.key().to_string(),
            about: suggestion.about,
        }
    }
}

/// A scene Check points at: its full path and its name.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckedScene {
    path: String,
    title: String,
    ignore: SuggestionRef,
}

/// Scenes whose times seem to disagree.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimeConflict {
    /// `two-places`, `before-birth` or `after-death`.
    kind: String,
    /// The character's name, and their note's full path.
    character: String,
    note: String,
    /// The two scenes, or the one.
    scenes: Vec<ConflictScene>,
    /// When the character is born or dies.
    turn: Option<String>,
    ignore: SuggestionRef,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConflictScene {
    path: String,
    title: String,
    at: String,
    location: Option<String>,
}

/// Something the writer has said to ignore: what it was about, in words.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IgnoredSuggestion {
    what: String,
    ignore: SuggestionRef,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Mention {
    name: String,
    sources: Vec<String>,
    ignore: SuggestionRef,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BibleNote {
    kind: String,
    name: String,
    ignore: SuggestionRef,
}

/// A word in the scenes a typo or a capital away from a world-bible name.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NearMissRef {
    word: String,
    /// The word of the name it is close to, the note's full path and its name.
    term: String,
    note: String,
    name: String,
    case_only: bool,
    /// The scenes it appears in, by file name.
    scenes: Vec<String>,
    ignore: SuggestionRef,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Unreadable {
    path: String,
    error: String,
}

/// A file to rename: its path within the vault, and the name it should have.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rename {
    path: String,
    to: String,
    /// The note's full path, if Story Time can rename it: a scene, world-bible note or research.
    note: Option<String>,
    ignore: SuggestionRef,
}

/// A note with a second copy that cloud storage kept.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondCopy {
    /// The note's full path, and its name.
    note: String,
    title: String,
    /// The copy's path on the bookshelf.
    copy: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckReport {
    copies: Vec<SecondCopy>,
    undocumented: Vec<Mention>,
    ambiguous_links: Vec<Mention>,
    alias_links: Vec<Mention>,
    broken_entries: Vec<Mention>,
    repeated: Vec<CheckedScene>,
    not_on_page: Vec<BibleNote>,
    near_misses: Vec<NearMissRef>,
    misnamed: Vec<Rename>,
    drifted: Vec<Rename>,
    without_status: Vec<CheckedScene>,
    without_synopsis: Vec<CheckedScene>,
    empty_scenes: Vec<CheckedScene>,
    conflicts: Vec<TimeConflict>,
    unreadable: Vec<Unreadable>,
    /// What the other lists leave out, because the writer said to ignore it.
    ignored: Vec<IgnoredSuggestion>,
}

/// The Timeline view: a book's scenes and the world's events in the order they happen, and what
/// can't be placed yet.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineView {
    /// The timeline note, which holds the events.
    note: String,
    placed: Vec<TimelineItem>,
    undated: Vec<TimelineItem>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineItem {
    /// `event` (a line of the timeline note) or `scene`.
    kind: &'static str,
    /// The scene's name, or what happened, as plain text.
    name: String,
    /// The scene, or the timeline note.
    path: String,
    /// The scene's book, by folder and title, its point of view and its location.
    book: Option<String>,
    book_title: Option<String>,
    pov: Option<String>,
    location: Option<String>,
    /// Its place in the book's reading order, from 1, and its chapter's heading.
    told: Option<usize>,
    chapter: Option<String>,
    /// When it happens, as written, and as Story Time reads it.
    when: Option<String>,
    at: Option<String>,
    approximate: bool,
    /// Whether the scene happens before the one told just before it.
    back: bool,
    /// Why it isn't on the timeline.
    reason: Option<String>,
}

fn timeline_item(note: &Path, entry: &timeline::Entry) -> TimelineItem {
    let mut item = TimelineItem {
        kind: "event",
        name: String::new(),
        path: note.display().to_string(),
        book: None,
        book_title: None,
        pov: None,
        location: None,
        told: None,
        chapter: None,
        when: entry.when.clone(),
        at: None,
        approximate: false,
        back: false,
        reason: None,
    };
    match &entry.what {
        timeline::What::Event { text } => item.name = words::plain_text(text),
        timeline::What::Scene(scene) => {
            item.kind = "scene";
            item.name = scene.name.clone();
            item.path = scene.path.display().to_string();
            item.book = Some(scene.book.clone());
            item.book_title = Some(scene.book_title.clone());
            item.pov = scene.pov.clone();
            item.location = scene.location.clone();
            item.told = scene.told.as_ref().map(|told| told.position);
            item.chapter = scene.told.as_ref().map(|told| told.chapter.clone());
        }
    }
    item
}

#[tauri::command]
pub async fn book_timeline(
    slug: String,
    book: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<TimelineView> {
    let (_vault, project, book) = state.book(&slug, book.as_deref())?;
    let mut world = timeline::timeline(&project).or_message()?;
    world.keep_book(&book.slug);
    Ok(timeline_view(&project, &world))
}

fn timeline_view(project: &Project, world: &timeline::Timeline) -> TimelineView {
    let note = project.timeline_path();
    TimelineView {
        placed: world
            .placed
            .iter()
            .map(|placed| TimelineItem {
                at: Some(placed.at.clone()),
                approximate: placed.time.approximate,
                back: placed.back,
                ..timeline_item(&note, &placed.entry)
            })
            .collect(),
        undated: world
            .undated
            .iter()
            .map(|undated| TimelineItem {
                reason: Some(undated.reason.clone()),
                ..timeline_item(&note, &undated.entry)
            })
            .collect(),
        note: note.display().to_string(),
    }
}

/// The whole world's timeline, with every book's scenes, laid out at each zoom level.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldTimeline {
    #[serde(flatten)]
    view: TimelineView,
    levels: Vec<TimelineLevel>,
    bands: Vec<TimelineBand>,
    lives: Vec<TimelineLife>,
}

/// One zoom level: a column for each time in one of the units the world's times are written in.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineLevel {
    /// The unit, as the writer names it: "Year", "Ship-year".
    unit: String,
    columns: Vec<TimelineColumn>,
    /// The column each of `placed` is in.
    at: Vec<usize>,
    /// For each of `lives`, their age in each column they're alive in.
    ages: Vec<Vec<Option<String>>>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineColumn {
    group: Option<String>,
    label: Option<String>,
}

/// The stretch a book's telling covers, as indexes into `placed`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineBand {
    book: String,
    title: String,
    first: usize,
    last: usize,
}

/// A character whose birth is on the timeline. `born` and `died` are indexes into `placed`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TimelineLife {
    name: String,
    path: String,
    born: usize,
    died: Option<usize>,
}

#[tauri::command]
pub async fn world_timeline(slug: String, state: State<'_, AppState>) -> CmdResult<WorldTimeline> {
    let (_vault, project) = state.project(&slug)?;
    let world = timeline::timeline(&project).or_message()?;
    let chart = chart::chart(&project, &world).or_message()?;
    Ok(WorldTimeline {
        view: timeline_view(&project, &world),
        levels: chart
            .levels
            .into_iter()
            .map(|level| TimelineLevel {
                unit: level.unit.label,
                columns: level
                    .columns
                    .into_iter()
                    .map(|column| TimelineColumn {
                        group: column.group,
                        label: column.label,
                    })
                    .collect(),
                at: level.at,
                ages: level
                    .ages
                    .into_iter()
                    .map(|ages| {
                        ages.into_iter()
                            .map(|age| age.map(chart::Age::describe))
                            .collect()
                    })
                    .collect(),
            })
            .collect(),
        bands: chart
            .bands
            .into_iter()
            .map(|band| TimelineBand {
                book: band.book,
                title: band.title,
                first: band.first,
                last: band.last,
            })
            .collect(),
        lives: chart
            .lives
            .into_iter()
            .map(|life| TimelineLife {
                name: life.character.title(),
                path: life.character.path.display().to_string(),
                born: life.born,
                died: life.died,
            })
            .collect(),
    })
}

#[tauri::command]
pub async fn check_project(slug: String, state: State<'_, AppState>) -> CmdResult<CheckReport> {
    let (vault, project) = state.project(&slug)?;
    let report = check::check(&vault, &project).or_message()?;
    let mentions = |kind: Kind, links: check::LinkSources| {
        links
            .into_iter()
            .map(|(name, sources)| Mention {
                ignore: Suggestion::new(kind, [&name]).into(),
                name,
                sources: sources.into_iter().collect(),
            })
            .collect()
    };
    let renames = |kind: Kind, renames: Vec<(PathBuf, String)>| {
        renames
            .into_iter()
            .map(|(path, to)| Rename {
                path: vault.display(&path),
                to,
                note: rename::can_rename(&vault, &path).then(|| path.display().to_string()),
                ignore: check::file_name(&vault, kind, &path).into(),
            })
            .collect()
    };
    let scenes = |kind: Kind, scenes: Vec<check::SceneRef>| {
        scenes
            .into_iter()
            .map(|scene| CheckedScene {
                ignore: Suggestion::notes(&vault, kind, [scene.path.as_path()]).into(),
                path: scene.path.display().to_string(),
                title: scene.title,
            })
            .collect()
    };
    Ok(CheckReport {
        copies: report
            .copies
            .into_iter()
            .map(|copy| SecondCopy {
                title: Note::load(&copy.note)
                    .map(|note| note.title())
                    .unwrap_or_default(),
                note: copy.note.display().to_string(),
                copy: vault.display(&copy.path),
            })
            .collect(),
        undocumented: mentions(Kind::NoNote, report.undocumented),
        ambiguous_links: mentions(Kind::AmbiguousLink, report.ambiguous_links),
        alias_links: mentions(Kind::AliasLink, report.alias_links),
        broken_entries: mentions(Kind::BrokenEntry, report.broken_entries),
        repeated: scenes(Kind::Repeated, report.repeated),
        misnamed: renames(Kind::FileName, report.misnamed),
        drifted: renames(Kind::Drifted, report.drifted),
        not_on_page: report
            .not_on_page
            .into_iter()
            .map(|(kind, name)| BibleNote {
                ignore: Suggestion::new(Kind::NotOnPage, [&name]).into(),
                kind: kind.key().to_string(),
                name,
            })
            .collect(),
        near_misses: report
            .near_misses
            .into_iter()
            .map(|miss| NearMissRef {
                ignore: miss.suggestion().into(),
                word: miss.word,
                term: miss.term,
                note: miss.note.display().to_string(),
                name: miss.name,
                case_only: miss.case_only,
                scenes: miss.scenes.into_iter().collect(),
            })
            .collect(),
        without_status: scenes(Kind::NoStatus, report.without_status),
        without_synopsis: scenes(Kind::NoSynopsis, report.without_synopsis),
        empty_scenes: scenes(Kind::Empty, report.empty_scenes),
        unreadable: report
            .unreadable_frontmatter
            .into_iter()
            .map(|(path, error)| Unreadable {
                path: vault.display(&path),
                error,
            })
            .collect(),
        conflicts: report
            .conflicts
            .into_iter()
            .map(|conflict| TimeConflict {
                ignore: conflict.suggestion(&vault).into(),
                kind: conflict.kind.key().to_string(),
                character: conflict.character.title,
                note: conflict.character.path.display().to_string(),
                scenes: conflict
                    .scenes
                    .into_iter()
                    .map(|scene| ConflictScene {
                        path: scene.path.display().to_string(),
                        title: scene.title,
                        at: scene.at,
                        location: scene.location,
                    })
                    .collect(),
                turn: conflict.turn,
            })
            .collect(),
        ignored: report
            .ignored
            .into_iter()
            .map(|ignored| IgnoredSuggestion {
                what: ignored.what,
                ignore: ignored.suggestion.into(),
            })
            .collect(),
    })
}

/// Ignores suggestions Check made about a world, so it doesn't make them again, or with `ignore`
/// false, lets it.
#[tauri::command]
pub async fn ignore_suggestions(
    slug: String,
    suggestions: Vec<SuggestionRef>,
    ignore: bool,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let (vault, project) = state.project(&slug)?;
    let suggestions = suggestions
        .into_iter()
        .map(|suggestion| Suggestion::from_key(&suggestion.kind, suggestion.about))
        .collect::<anyhow::Result<Vec<_>>>()
        .or_message()?;
    ignored::ignore(&vault, &project.slug, &suggestions, ignore).or_message()
}

/// The notes that have every word searched for, best first.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResults {
    /// How many there are. Only the first `SEARCH_SHOWN` are given.
    total: usize,
    notes: Vec<SearchResult>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    path: String,
    name: String,
    /// As in `NoteDoc`, or `ideas` for the ideas file, which has a screen of its own.
    kind: String,
    /// The titles of the world and book it belongs to.
    project: Option<String>,
    book: Option<String>,
    matches: usize,
    excerpts: Vec<SearchExcerpt>,
}

/// A line with the words in it, in pieces.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchExcerpt {
    pieces: Vec<SearchPiece>,
    /// Where in the note's text the first of them is; `None` in a property.
    spot: Option<SearchSpot>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPiece {
    text: String,
    /// One of the words searched for, rather than what's around them.
    found: bool,
}

/// Lines count from 0, and columns in UTF-16 units, as JavaScript counts them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSpot {
    line: usize,
    column: usize,
    length: usize,
}

/// More than anyone reads through; a longer search needs another word.
const SEARCH_SHOWN: usize = 100;

fn search_excerpt(excerpt: search::Excerpt) -> SearchExcerpt {
    let mut pieces = Vec::new();
    let mut add = |text: &str, found: bool| {
        if !text.is_empty() {
            let text = text.to_string();
            pieces.push(SearchPiece { text, found });
        }
    };
    let mut from = 0;
    for at in excerpt.found {
        add(&excerpt.text[from..at.start], false);
        add(&excerpt.text[at.clone()], true);
        from = at.end;
    }
    add(&excerpt.text[from..], false);
    SearchExcerpt {
        pieces,
        spot: excerpt.spot.map(|spot| SearchSpot {
            line: spot.line,
            column: spot.column,
            length: spot.length,
        }),
    }
}

/// Searches every note on the bookshelf, or in the project `slug`.
#[tauri::command]
pub async fn search_notes(
    query: String,
    slug: Option<String>,
    state: State<'_, AppState>,
) -> CmdResult<SearchResults> {
    let vault = state.vault()?;
    let projects = vault.projects().or_message()?;
    let within = slug
        .map(|slug| state.project(&slug))
        .transpose()?
        .map(|(_, project)| project);
    let found = search::search(&vault, &query, within.as_ref()).or_message()?;
    let mut titles: HashMap<(String, String), String> = HashMap::new();
    let mut book_title = |project: &Project, slug: &str| -> String {
        let key = (project.slug.clone(), slug.to_string());
        let title = titles.entry(key).or_insert_with(|| {
            let book = Book::load(&project.books_dir().join(slug), &project.slug);
            let book = book.ok().flatten();
            book.map_or_else(|| slug.to_string(), |book| book.title())
        });
        title.clone()
    };
    Ok(SearchResults {
        total: found.len(),
        notes: found
            .into_iter()
            .take(SEARCH_SHOWN)
            .map(|found| {
                let placed = found.note.placed;
                let project = placed.project.as_deref();
                let project = projects.iter().find(|p| Some(p.slug.as_str()) == project);
                let kind = match found.note.path == vault.ideas_path() {
                    true => "ideas",
                    false => placed.kind,
                };
                SearchResult {
                    path: found.note.path.display().to_string(),
                    name: found.note.name,
                    kind: kind.to_string(),
                    book: project.zip(placed.book).map(|(p, b)| book_title(p, &b)),
                    project: project.map(Project::title),
                    matches: found.matches,
                    excerpts: found.excerpts.into_iter().map(search_excerpt).collect(),
                }
            })
            .collect(),
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompileResult {
    path: String,
    chapters: usize,
    scenes: usize,
    words: usize,
    skipped: Vec<String>,
}

#[tauri::command]
pub async fn compile_book(
    slug: String,
    book: Option<String>,
    format: String,
    state: State<'_, AppState>,
) -> CmdResult<CompileResult> {
    let (vault, project, book) = state.book(&slug, book.as_deref())?;
    let format = Format::from_key(&format).ok_or_else(|| format!("unknown format \"{format}\""))?;
    let out = vault
        .build_dir()
        .join(&project.slug)
        .join(format!("{}.{}", book.slug, format.key()));
    let manuscript = compile::write(&book, &vault.config, format, &out).or_message()?;
    Ok(CompileResult {
        path: out.display().to_string(),
        chapters: manuscript.chapters,
        scenes: manuscript.scenes,
        words: manuscript.words,
        skipped: manuscript.skipped,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Idea {
    section: String,
    name: String,
    text: String,
    project: Option<String>,
}

#[tauri::command]
pub async fn list_ideas(state: State<'_, AppState>) -> CmdResult<Vec<Idea>> {
    let content = ideas::read(&state.vault()?).or_message()?;
    Ok(ideas::list_ideas(&content)
        .into_iter()
        .map(|idea| Idea {
            section: idea.section,
            name: idea.name,
            text: idea.text,
            project: idea.project,
        })
        .collect())
}

#[tauri::command]
pub async fn capture_idea(
    text: String,
    non_fiction: bool,
    state: State<'_, AppState>,
) -> CmdResult<()> {
    let section = if non_fiction {
        "Non-Fiction"
    } else {
        "Fiction"
    };
    ideas::capture(&state.vault()?, section, &text).or_message()
}

/// Development builds on Linux and Windows only: saves a PNG of the window's own contents, made by
/// the webview itself, so screens can be checked without capturing anything else on the desktop.
/// The file appears shortly after this returns.
#[tauri::command]
pub fn dev_snapshot(path: String, window: WebviewWindow) -> CmdResult<()> {
    #[cfg(all(debug_assertions, target_os = "linux"))]
    {
        window
            .with_webview(move |webview| {
                use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};
                let cancellable: Option<&webkit2gtk::gio::Cancellable> = None;
                webview.inner().snapshot(
                    SnapshotRegion::Visible,
                    SnapshotOptions::NONE,
                    cancellable,
                    move |result| {
                        let saved = result.map_err(|e| e.to_string()).and_then(|surface| {
                            let mut file = fs::File::create(&path).map_err(|e| e.to_string())?;
                            surface.write_to_png(&mut file).map_err(|e| e.to_string())
                        });
                        if let Err(error) = saved {
                            eprintln!("snapshot to {path} failed: {error}");
                        }
                    },
                );
            })
            .map_err(|e| e.to_string())
    }
    #[cfg(all(debug_assertions, windows))]
    {
        window
            .with_webview(move |webview| {
                if let Err(error) = capture_preview(&webview, &path) {
                    eprintln!("snapshot to {path} failed: {error}");
                }
            })
            .map_err(|e| e.to_string())
    }
    #[cfg(not(all(debug_assertions, any(target_os = "linux", windows))))]
    {
        let _ = (path, window);
        Err("Snapshots are only available in Linux and Windows development builds.".to_string())
    }
}

/// Saves what the window's WebView2 shows to `path` as a PNG, through WebView2's CapturePreview.
/// The file is written when the capture completes, and closed when the handler lets go of it.
#[cfg(all(debug_assertions, windows))]
fn capture_preview(
    webview: &tauri::webview::PlatformWebview,
    path: &str,
) -> windows::core::Result<()> {
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_NORMAL;
    use windows::Win32::System::Com::{STGM_CREATE, STGM_WRITE};
    use windows::Win32::UI::Shell::SHCreateStreamOnFileEx;
    use windows::core::HSTRING;

    // SAFETY: Tauri runs this on the window's own thread, as WebView2 requires, and the stream
    // stays alive, held by the handler, until the capture has finished with it.
    unsafe {
        let core = webview.controller().CoreWebView2()?;
        let stream = SHCreateStreamOnFileEx(
            &HSTRING::from(path),
            (STGM_CREATE | STGM_WRITE).0,
            FILE_ATTRIBUTE_NORMAL.0,
            true,
            None,
        )?;
        let file = stream.clone();
        let shown = path.to_string();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            drop(file);
            if let Err(error) = result {
                eprintln!("snapshot to {shown} failed: {error}");
            }
            Ok(())
        }));
        core.CapturePreview(
            COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
            &stream,
            &handler,
        )
    }
}
