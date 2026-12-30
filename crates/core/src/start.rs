//! Starting out: where a new bookshelf can go, the bookshelves this computer already has, and
//! making one that's ready to write in.
//!
//! A writer needn't know about anything but folders. If OneDrive, Dropbox or the like keeps a
//! folder on this computer, a bookshelf in it is kept online and reaches their other computers
//! with nothing to set up, so that's what is suggested first. Syncing through git is for those
//! who ask for it.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;

use crate::config::{self, CONFIG_FILE, META_DIR};
use crate::contents::Place as ScenePlace;
use crate::example;
use crate::git::{self, synced_folder, synced_name};
use crate::project::{Book, Form, Project};
use crate::scaffold::{self, Folder, NewBook, NewProject};
use crate::structures::THREE_ACT;
use crate::sync;
use crate::vault::{Vault, canonical, is_hidden};

/// What a new bookshelf's folder is called unless the writer chooses.
pub const FOLDER: &str = "Story-Time";

/// The name of the scene a book started in the app opens on. The CLI leaves new books empty,
/// since its users name their scenes as they add them.
pub const FIRST_SCENE: &str = "Scene 1";

/// How many folders to look in for bookshelves before giving up, so a crowded one can't hold the
/// app up.
const FOLDERS: usize = 2000;

/// Somewhere a new bookshelf can go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// The cloud storage service that would keep it online: "OneDrive", "Dropbox (Personal)".
    /// `None` for a folder that's only on this computer.
    pub service: Option<String>,
    /// The bookshelf's folder, which doesn't exist yet or is empty.
    pub folder: PathBuf,
}

/// A bookshelf found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub folder: PathBuf,
    /// The cloud storage service whose folder it's in, if any.
    pub service: Option<String>,
}

/// A cloud storage service's folder on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Synced {
    name: String,
    folder: PathBuf,
}

/// The writer's own folders on this computer.
#[derive(Debug, Clone)]
pub struct Surroundings {
    home: PathBuf,
    documents: PathBuf,
    synced: Vec<Synced>,
}

impl Surroundings {
    /// This computer's. A development build looks in `STORY_TIME_HOME_DIR` instead, if that's
    /// set (see [`config::dev_folder`]).
    pub fn of_this_computer() -> Result<Surroundings> {
        if let Some(home) = config::dev_folder("STORY_TIME_HOME_DIR") {
            let documents = home.join("Documents");
            return Ok(Surroundings::new(home, documents, None, &[]));
        }
        let home = dirs::home_dir().context("this system has no home folder")?;
        let documents = dirs::document_dir().unwrap_or_else(|| home.join("Documents"));
        // Windows makes a OneDrive folder whether or not anyone signs in to it. These are set for
        // the accounts that have.
        let onedrive = cfg!(windows).then(|| {
            ["OneDriveConsumer", "OneDriveCommercial"]
                .iter()
                .filter_map(std::env::var_os)
                .map(PathBuf::from)
                .collect()
        });
        let settings: Vec<PathBuf> = [dirs::config_dir(), dirs::data_local_dir()]
            .into_iter()
            .flatten()
            .map(|dir| dir.join("Dropbox"))
            .collect();
        Ok(Surroundings::new(home, documents, onedrive, &settings))
    }

    /// `onedrive` holds the signed-in OneDrive folders where the system can say; elsewhere they
    /// go by name. `settings` are folders besides `.dropbox` that may hold Dropbox's `info.json`.
    fn new(
        home: PathBuf,
        documents: PathBuf,
        onedrive: Option<Vec<PathBuf>>,
        settings: &[PathBuf],
    ) -> Surroundings {
        let mut folders: Vec<(&'static str, PathBuf)> = Vec::new();
        for folder in subfolders(&home) {
            let name = folder.file_name().unwrap_or_default().to_string_lossy();
            match synced_name(&name) {
                Some("OneDrive") if onedrive.is_some() => {}
                Some(service) => folders.push((service, folder)),
                None => {}
            }
        }
        for folder in onedrive.unwrap_or_default() {
            folders.push(("OneDrive", folder));
        }
        for settings in settings.iter().chain([&home.join(".dropbox")]) {
            let info = fs::read_to_string(settings.join("info.json")).unwrap_or_default();
            folders.extend(
                dropbox_folders(&info)
                    .into_iter()
                    .map(|folder| ("Dropbox", folder)),
            );
        }
        // OneDrive and Dropbox come before the others.
        let rank = |service: &str| match service {
            "OneDrive" => 0,
            "Dropbox" => 1,
            _ => 2,
        };
        folders.sort_by(|(a, x), (b, y)| (rank(a), a, x).cmp(&(rank(b), b, y)));
        let mut seen = HashSet::new();
        let synced = folders
            .into_iter()
            .filter(|(_, folder)| canonical(folder).is_ok_and(|at| at.is_dir() && seen.insert(at)))
            .map(|(service, folder)| {
                // A second account's folder says whose it is: "OneDrive - Contoso".
                let name = folder.file_name().unwrap_or_default().to_string_lossy();
                Synced {
                    name: if name.starts_with(service) {
                        name.into_owned()
                    } else {
                        service.to_string()
                    },
                    folder,
                }
            })
            .collect();
        Surroundings {
            home,
            documents,
            synced,
        }
    }

    /// Where a new bookshelf can go, the best place first: in each cloud storage folder, then
    /// only on this computer, which is always there and always last.
    pub fn places(&self) -> Vec<Place> {
        let mut places: Vec<Place> = self
            .synced
            .iter()
            .map(|synced| {
                // Windows can keep Documents itself in OneDrive.
                let parent = if self.documents.starts_with(&synced.folder) {
                    &self.documents
                } else {
                    &synced.folder
                };
                Place {
                    service: Some(synced.name.clone()),
                    folder: unused(&parent.join(FOLDER)),
                }
            })
            .collect();
        let shared = self.service(&self.documents).is_some();
        let parent = if shared { &self.home } else { &self.documents };
        places.push(Place {
            service: None,
            folder: unused(&parent.join(FOLDER)),
        });
        places
    }

    /// The bookshelves in the places a writer would put one, those in cloud storage first.
    pub fn bookshelves(&self) -> Vec<Found> {
        let mut found = Vec::new();
        let mut seen = HashSet::new();
        let mut left = FOLDERS;
        let mut look = |folder: &Path, depth: usize| {
            find(folder, depth, &mut left, &mut |shelf| {
                if canonical(shelf).is_ok_and(|at| seen.insert(at)) {
                    found.push(Found {
                        service: self.service(shelf),
                        folder: shelf.to_path_buf(),
                    });
                }
            });
        };
        for synced in &self.synced {
            look(&synced.folder, 2);
        }
        look(&self.documents, 2);
        look(&self.home, 1);
        found
    }

    /// `folder` as a writer would recognise it: `~/Documents/Story-Time`, or in full on Windows,
    /// where nobody writes `~`.
    pub fn shown(&self, folder: &Path) -> String {
        match folder.strip_prefix(&self.home) {
            Ok(inside) if !cfg!(windows) => Path::new("~").join(inside).display().to_string(),
            _ => folder.display().to_string(),
        }
    }

    /// The cloud storage service that keeps `folder` online, if one does.
    pub fn service(&self, folder: &Path) -> Option<String> {
        self.synced
            .iter()
            .find(|synced| folder.starts_with(&synced.folder))
            .map(|synced| synced.name.clone())
            .or_else(|| synced_folder(folder).map(String::from))
    }
}

/// The folders in `dir` that aren't hidden, by name. One that can't be read has none.
fn subfolders(dir: &Path) -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| !is_hidden(path) && path.is_dir())
        .collect();
    folders.sort();
    folders
}

/// The Dropbox folders its `info.json` names: one for a personal account, one for a business.
fn dropbox_folders(info: &str) -> Vec<PathBuf> {
    let Ok(serde_json::Value::Object(accounts)) = serde_json::from_str(info) else {
        return Vec::new();
    };
    accounts
        .values()
        .filter_map(|account| account.get("path")?.as_str())
        .map(PathBuf::from)
        .collect()
}

fn is_bookshelf(folder: &Path) -> bool {
    folder.join(META_DIR).join(CONFIG_FILE).is_file()
}

/// Calls `found` with each bookshelf at `folder` or up to `depth` folders inside it, looking in
/// no more than `left` folders. A bookshelf isn't searched for others.
fn find(folder: &Path, depth: usize, left: &mut usize, found: &mut impl FnMut(&Path)) {
    if *left == 0 {
        return;
    }
    *left -= 1;
    if is_bookshelf(folder) {
        found(folder);
    } else if depth > 0 {
        for inside in subfolders(folder) {
            find(&inside, depth - 1, left, found);
        }
    }
}

/// `folder`, or the same name with a number if something's there already.
fn unused(folder: &Path) -> PathBuf {
    let free = |folder: &Path| {
        !folder.exists() || matches!(scaffold::inspect_folder(folder), Ok(Folder::Empty))
    };
    if free(folder) {
        return folder.to_path_buf();
    }
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    (2..)
        .map(|n| folder.with_file_name(format!("{name}-{n}")))
        .find(|folder| free(folder))
        .expect("some number is unused")
}

/// The folder a new bookshelf gets when the writer picks `picked` for it: that folder if it's
/// empty, else a new one inside it, so a bookshelf never mixes with other files.
pub fn folder_in(picked: &Path) -> Result<PathBuf> {
    if !picked.exists() {
        return Ok(picked.to_path_buf());
    }
    match scaffold::inspect_folder(picked)? {
        Folder::Empty => Ok(picked.to_path_buf()),
        Folder::Bookshelf => bail!(
            "{} is a bookshelf already. Go back and open it, or choose another folder",
            picked.display()
        ),
        Folder::Occupied(_) => Ok(unused(&picked.join(FOLDER))),
    }
}

/// How a writer wants to start.
#[derive(Debug, Clone, Copy)]
pub struct Start<'a> {
    /// The bookshelf's folder, which mustn't hold anything yet.
    pub folder: &'a Path,
    /// What they're writing, if they've said: the first book's title.
    pub title: &'a str,
    pub example: bool,
    /// The git repository to sync with, if they've asked for that.
    pub address: Option<&'a str>,
}

#[derive(Debug)]
pub struct Started {
    pub root: PathBuf,
    /// The first book, and the empty scene it opens on.
    pub book: Option<(Project, Book, PathBuf)>,
    /// The repository already held a bookshelf, so it was copied here instead of a new one made.
    pub copied: bool,
    /// What couldn't be done, to tell the writer. The bookshelf is there to write in regardless.
    pub problems: Vec<String>,
}

/// Makes a bookshelf ready to write in. Given a git repository's address, it's checked before
/// anything is made; one that already holds a bookshelf is copied here, as when setting up a
/// second computer.
pub fn start(start: &Start, now: NaiveDateTime) -> Result<Started> {
    let folder = start.folder;
    let (Some(parent), Some(name)) = (folder.parent(), folder.file_name()) else {
        bail!("choose a folder for the bookshelf");
    };
    let address = start.address.map(str::trim).filter(|a| !a.is_empty());
    if let Some(address) = address {
        if let Some(service) = synced_folder(folder) {
            bail!(
                "{service} can damage a git repository while it copies the folder. Choose a \
                 folder outside {service}, or use {service} without git"
            );
        }
        if sync::has_history(address)? {
            // Git copies into a folder it makes itself.
            if folder.exists() && scaffold::inspect_folder(folder)? == Folder::Empty {
                fs::remove_dir(folder).with_context(|| {
                    format!("{} holds hidden files. Choose another", folder.display())
                })?;
            }
            if sync::clone_into(address, folder)? {
                return Ok(Started {
                    root: folder.to_path_buf(),
                    book: None,
                    copied: true,
                    problems: Vec::new(),
                });
            }
        }
    }

    let root = scaffold::create_bookshelf(parent, &name.to_string_lossy())?;
    let vault = Vault::open(&root)?;
    let mut problems = Vec::new();
    let title = start.title.trim();
    let mut book = None;
    if !title.is_empty() {
        match first_book(&vault, title, now) {
            Ok(made) => book = Some(made),
            Err(error) => problems.push(format!("Couldn't start {title}: {error:#}.")),
        }
    }
    if start.example
        && let Err(error) = example::add_example(&vault, now)
    {
        problems.push(format!("Couldn't add the example: {error:#}."));
    }
    if let Some(address) = address
        && let Err(error) = share(&root, address)
    {
        problems.push(format!(
            "The bookshelf is on this computer, but isn't syncing yet: {error:#}. You can connect \
             it in Settings, under Advanced."
        ));
    }
    Ok(Started {
        root,
        book,
        copied: false,
        problems,
    })
}

fn first_book(vault: &Vault, title: &str, now: NaiveDateTime) -> Result<(Project, Book, PathBuf)> {
    let spec = NewProject {
        world: None,
        book: NewBook {
            title,
            form: Form::Novel,
            target: None,
            structure: &THREE_ACT,
            premise: None,
        },
    };
    let (project, book) = scaffold::start_project(vault, &spec, None, now)?;
    let scene = first_scene(vault, &project, &book, now)?;
    Ok((project, book, scene))
}

/// Gives a new book the empty scene it opens on, and returns its path.
pub fn first_scene(
    vault: &Vault,
    project: &Project,
    book: &Book,
    now: NaiveDateTime,
) -> Result<PathBuf> {
    let place = ScenePlace::End;
    Ok(scaffold::add_scene(vault, project, book, FIRST_SCENE, place, now.date())?.path)
}

/// Keeps a history of the new bookshelf, and syncs it with the repository at `address`.
fn share(root: &Path, address: &str) -> Result<()> {
    git::start(&Vault::open(root)?)?;
    sync::connect(&Vault::open(root)?, address)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::tests::{git_in, has_git};
    use chrono::NaiveDate;
    use tempfile::TempDir;

    fn now() -> NaiveDateTime {
        let day = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        day.and_hms_opt(9, 0, 0).unwrap()
    }

    fn make(home: &Path, folders: &[&str]) {
        for folder in folders {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
    }

    fn around(home: &Path) -> Surroundings {
        Surroundings::new(home.to_path_buf(), home.join("Documents"), None, &[])
    }

    /// Each place's service and its folder, relative to `home`.
    fn places(home: &Path, around: &Surroundings) -> Vec<(String, String)> {
        around
            .places()
            .into_iter()
            .map(|place| {
                let folder = place.folder.strip_prefix(home).unwrap();
                (
                    place.service.unwrap_or_default(),
                    folder.display().to_string().replace('\\', "/"),
                )
            })
            .collect()
    }

    fn pair(service: &str, folder: &str) -> (String, String) {
        (service.to_string(), folder.to_string())
    }

    #[test]
    fn suggests_cloud_storage_before_this_computer() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        // Without any, there's only this computer, even before Documents exists.
        assert_eq!(
            places(home, &around(home)),
            [pair("", "Documents/Story-Time")]
        );
        make(
            home,
            &[
                "Documents",
                "Dropbox",
                "Google Drive",
                "OneDrive - Contoso",
                "OneDrive",
                "Music",
            ],
        );
        assert_eq!(
            places(home, &around(home)),
            [
                pair("OneDrive", "OneDrive/Story-Time"),
                pair("OneDrive - Contoso", "OneDrive - Contoso/Story-Time"),
                pair("Dropbox", "Dropbox/Story-Time"),
                pair("Google Drive", "Google Drive/Story-Time"),
                pair("", "Documents/Story-Time"),
            ]
        );
    }

    #[test]
    fn keeps_this_computer_out_of_a_synced_documents_folder() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        make(home, &["OneDrive/Documents"]);
        let documents = home.join("OneDrive/Documents");
        let around = Surroundings::new(home.to_path_buf(), documents, None, &[]);
        assert_eq!(
            places(home, &around),
            [
                pair("OneDrive", "OneDrive/Documents/Story-Time"),
                pair("", "Story-Time"),
            ]
        );
    }

    #[test]
    fn goes_by_what_the_system_says_of_onedrive() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        // Windows leaves a OneDrive folder that nobody has signed in to.
        make(home, &["Documents", "OneDrive", "Cloud"]);
        let with = |signed_in: Vec<PathBuf>| {
            let documents = home.join("Documents");
            Surroundings::new(home.to_path_buf(), documents, Some(signed_in), &[])
        };
        assert_eq!(
            places(home, &with(vec![])),
            [pair("", "Documents/Story-Time")]
        );
        assert_eq!(
            places(home, &with(vec![home.join("Cloud"), home.join("Gone")]))[0],
            pair("OneDrive", "Cloud/Story-Time")
        );
    }

    #[test]
    fn asks_dropbox_where_its_folder_is() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        make(home, &[".dropbox", "Files/Dropbox (Personal)"]);
        let folder = home.join("Files/Dropbox (Personal)");
        let info = serde_json::json!({ "personal": { "path": folder, "host": 1 } });
        fs::write(home.join(".dropbox/info.json"), info.to_string()).unwrap();
        assert_eq!(
            places(home, &around(home))[0],
            pair("Dropbox (Personal)", "Files/Dropbox (Personal)/Story-Time")
        );
        for broken in ["", "[]", "{", r#"{"personal": 3}"#] {
            assert!(dropbox_folders(broken).is_empty(), "{broken}");
        }
    }

    #[test]
    fn never_suggests_a_folder_in_use() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        make(home, &["Documents/Story-Time", "Documents/Story-Time-2"]);
        // An empty folder will do.
        assert_eq!(
            places(home, &around(home)),
            [pair("", "Documents/Story-Time")]
        );
        for used in ["Story-Time", "Story-Time-2"] {
            fs::write(home.join("Documents").join(used).join("a.txt"), "").unwrap();
        }
        assert_eq!(
            places(home, &around(home)),
            [pair("", "Documents/Story-Time-3")]
        );
    }

    #[test]
    fn finds_the_bookshelves_there_are() {
        let dir = TempDir::new().unwrap();
        let home = dir.path();
        make(
            home,
            &["Documents/Writing", "OneDrive/Documents", "Music/Deep"],
        );
        for (parent, name) in [
            ("Documents/Writing", "Novels"),
            ("OneDrive/Documents", "Story-Time"),
            ("", "Drafts"),
            ("Music/Deep", "Hidden Away"),
            ("Documents/Writing/Novels", "Nested"),
        ] {
            scaffold::create_bookshelf(&home.join(parent), name).unwrap();
        }
        let found: Vec<(String, String)> = around(home)
            .bookshelves()
            .into_iter()
            .map(|found| {
                let folder = found.folder.strip_prefix(home).unwrap();
                (
                    found.service.unwrap_or_default(),
                    folder.display().to_string().replace('\\', "/"),
                )
            })
            .collect();
        assert_eq!(
            found,
            [
                pair("OneDrive", "OneDrive/Documents/Story-Time"),
                pair("", "Documents/Writing/Novels"),
                pair("", "Drafts"),
            ]
        );
    }

    #[test]
    #[cfg(not(windows))]
    fn shows_folders_from_home() {
        let around = around(Path::new("/home/mara"));
        let shown = |folder: &str| around.shown(Path::new(folder));
        assert_eq!(
            shown("/home/mara/Documents/Story-Time"),
            "~/Documents/Story-Time"
        );
        assert_eq!(shown("/media/usb/Story-Time"), "/media/usb/Story-Time");
    }

    #[test]
    fn puts_a_bookshelf_in_a_folder_of_its_own() {
        let dir = TempDir::new().unwrap();
        make(dir.path(), &["Empty", "Full"]);
        fs::write(dir.path().join("Full/notes.txt"), "").unwrap();
        let folder = |name: &str| folder_in(&dir.path().join(name));
        assert_eq!(folder("Empty").unwrap(), dir.path().join("Empty"));
        assert_eq!(folder("Not Yet").unwrap(), dir.path().join("Not Yet"));
        assert_eq!(folder("Full").unwrap(), dir.path().join("Full/Story-Time"));
        scaffold::create_bookshelf(dir.path(), "Shelf").unwrap();
        assert!(folder("Shelf").unwrap_err().to_string().contains("open it"));
    }

    fn plain<'a>(folder: &'a Path, title: &'a str) -> Start<'a> {
        Start {
            folder,
            title,
            example: false,
            address: None,
        }
    }

    #[test]
    fn starts_on_an_empty_scene() {
        let dir = TempDir::new().unwrap();
        let folder = dir.path().join("Documents/Story-Time");
        let with = Start {
            example: true,
            ..plain(&folder, "  Sample Story ")
        };
        let started = start(&with, now()).unwrap();
        assert_eq!(started.root, folder);
        assert!(started.problems.is_empty() && !started.copied);
        let (_, book, scene) = started.book.unwrap();
        assert_eq!(book.title(), "Sample Story");
        assert_eq!(
            crate::note::Note::load(&scene).unwrap().title(),
            FIRST_SCENE
        );
        let vault = Vault::open(&folder).unwrap();
        assert_eq!(vault.projects().unwrap().len(), 2);

        // Starting there again is refused, and leaves it alone.
        assert!(start(&with, now()).is_err());
        assert_eq!(vault.projects().unwrap().len(), 2);
    }

    #[test]
    fn starts_without_a_book_and_says_what_went_wrong() {
        let dir = TempDir::new().unwrap();
        let empty = dir.path().join("Empty");
        let started = start(&plain(&empty, " "), now()).unwrap();
        assert!(started.book.is_none() && started.problems.is_empty());

        let odd = dir.path().join("Odd");
        let started = start(&plain(&odd, "???"), now()).unwrap();
        assert!(started.book.is_none());
        assert_eq!(started.problems.len(), 1, "{:?}", started.problems);
        assert!(is_bookshelf(&odd));
    }

    #[test]
    fn syncs_with_git_from_the_start() {
        if !has_git() {
            return;
        }
        let dir = TempDir::new().unwrap();
        let remote = dir.path().join("stories.git");
        fs::create_dir(&remote).unwrap();
        git_in(
            &remote,
            &["init", "--quiet", "--bare"],
            "2026-03-01T09:00:00+11:00",
        );
        let address = remote.display().to_string();
        let here = dir.path().join("a/Story-Time");
        let with = Start {
            address: Some(&address),
            ..plain(&here, "Sample Story")
        };
        let started = start(&with, now()).unwrap();
        assert!(started.problems.is_empty(), "{:?}", started.problems);
        assert!(!started.copied);
        assert!(sync::address(&Vault::open(&here).unwrap()).is_some());

        // The second computer gives the same address, and gets the same bookshelf, even in a
        // folder that's there and empty.
        let there = dir.path().join("b/Story-Time");
        fs::create_dir_all(&there).unwrap();
        let second = Start {
            folder: &there,
            ..with
        };
        let started = start(&second, now()).unwrap();
        assert!(started.copied && started.book.is_none());
        let vault = Vault::open(&there).unwrap();
        assert_eq!(vault.projects().unwrap()[0].title(), "Sample Story");

        // An address that leads nowhere makes nothing.
        let nowhere = dir.path().join("nowhere.git").display().to_string();
        let third = dir.path().join("c/Story-Time");
        let wrong = Start {
            folder: &third,
            address: Some(&nowhere),
            ..with
        };
        assert!(start(&wrong, now()).is_err());
        assert!(!third.exists());

        // Nor does a folder a cloud service copies.
        let cloud = dir.path().join("OneDrive/Story-Time");
        let shared = Start {
            folder: &cloud,
            ..with
        };
        let error = start(&shared, now()).unwrap_err().to_string();
        assert!(error.contains("OneDrive"), "{error}");
        assert!(!cloud.exists());
    }
}
