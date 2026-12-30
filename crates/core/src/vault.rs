//! Finding the vault and the projects in it.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::NaiveDateTime;

use crate::config::{self, Config, META_DIR};
use crate::contents::Contents;
use crate::copies;
use crate::history::History;
use crate::project::{Book, Project, RESEARCH_DIR};
use crate::scratchpad::Scratchpad;
use crate::text::{natural_cmp, slugify};

#[derive(Debug, Clone)]
pub struct Vault {
    pub root: PathBuf,
    pub config: Config,
}

/// Story Time's data folder on this computer. It holds what belongs to the computer rather than
/// to a bookshelf, such as backups and undo history, outside the bookshelf so a synced folder
/// doesn't carry it elsewhere and git doesn't see it. A development build uses
/// `STORY_TIME_DATA_DIR` instead, if that's set (see [`config::dev_folder`]).
pub fn data_dir() -> Result<PathBuf> {
    if let Some(dir) = config::dev_folder("STORY_TIME_DATA_DIR") {
        return Ok(dir);
    }
    Ok(dirs::data_dir()
        .context("this system has no data folder")?
        .join("story-time"))
}

/// The absolute path to `path`, with links resolved, as [`fs::canonicalize`] makes it but without
/// the `\\?\` that Windows puts in front wherever the path works without it, so people never see
/// it. Use it for every path compared with [`Vault::root`], so the two agree.
pub fn canonical(path: &Path) -> io::Result<PathBuf> {
    dunce::canonicalize(path)
}

/// FNV-1a: a small hash that, unlike std's, stays the same across Rust versions.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

impl Vault {
    /// This bookshelf's folder in `base`, somewhere outside it: named after the bookshelf, with a
    /// short hash of its path so two bookshelves with the same name stay apart.
    pub fn folder_in(&self, base: &Path) -> PathBuf {
        let name = self
            .root
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "bookshelf".to_string());
        let hash = fnv1a(self.root.to_string_lossy().as_bytes());
        base.join(format!("{name}-{:08x}", hash as u32))
    }

    pub fn open(root: impl AsRef<Path>) -> Result<Vault> {
        let root = root.as_ref();
        let root =
            canonical(root).with_context(|| format!("folder {} not found", root.display()))?;
        if !root.is_dir() {
            bail!("{} is not a folder", root.display());
        }
        let config = Config::load(&root)?;
        config.ensure_supported()?;
        Ok(Vault { root, config })
    }

    /// Finds the vault: an explicit path wins; then the nearest folder at or above `cwd` that
    /// holds `.story-time` or `.obsidian`; then the default in the user config file.
    pub fn discover(explicit: Option<&Path>, cwd: &Path) -> Result<Vault> {
        if let Some(path) = explicit {
            return Vault::open(path);
        }
        if let Some(dir) = cwd
            .ancestors()
            .find(|dir| dir.join(META_DIR).is_dir() || dir.join(".obsidian").is_dir())
        {
            return Vault::open(dir);
        }
        if let Some(path) = config::user_default_vault()? {
            return Vault::open(path);
        }
        let user_config = config::user_config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        bail!(
            "no bookshelf found. Run this inside your bookshelf folder, pass --bookshelf, set \
             STORY_TIME_BOOKSHELF, or put `bookshelf = \"/path/to/stories\"` in {user_config}"
        )
    }

    pub fn meta_dir(&self) -> PathBuf {
        self.root.join(META_DIR)
    }

    pub fn history_path(&self) -> PathBuf {
        self.meta_dir().join("history.csv")
    }

    pub fn build_dir(&self) -> PathBuf {
        self.meta_dir().join("build")
    }

    pub fn ideas_path(&self) -> PathBuf {
        self.root.join(&self.config.ideas_file)
    }

    pub fn templates_dir(&self) -> PathBuf {
        self.root.join(&self.config.templates_dir)
    }

    /// The vault's scratchpad, for fragments not tied to any world.
    pub fn scratchpad_dir(&self) -> PathBuf {
        self.root.join(&self.config.scratchpad)
    }

    /// Research useful to more than one world.
    pub fn research_dir(&self) -> PathBuf {
        self.root.join(RESEARCH_DIR)
    }

    /// A path relative to the vault.
    pub fn relative<'a>(&self, path: &'a Path) -> &'a Path {
        path.strip_prefix(&self.root).unwrap_or(path)
    }

    /// A path in the vault as people and scripts read it: relative to the vault, with `/` between
    /// folders on every system, as Obsidian writes them. A path outside the vault is shown whole.
    pub fn display(&self, path: &Path) -> String {
        match path.strip_prefix(&self.root) {
            Ok(relative) => relative
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/"),
            Err(_) => path.display().to_string(),
        }
    }

    /// The path of a file on the bookshelf from its path relative to it with `/` between folders,
    /// as git and [`Vault::display`] write it, the way this system writes paths. Joining such a
    /// path to the root as it is would mix `\` and `/` on Windows, and front ends that compare
    /// paths as text would then miss a file they have open.
    pub fn path(&self, relative: &str) -> PathBuf {
        relative
            .split('/')
            .filter(|part| !part.is_empty())
            .fold(self.root.clone(), |path, part| path.join(part))
    }

    /// Every folder at the vault root that holds a note of the same name, sorted by title.
    pub fn projects(&self) -> Result<Vec<Project>> {
        let mut projects = Vec::new();
        for entry in
            fs::read_dir(&self.root).with_context(|| format!("reading {}", self.root.display()))?
        {
            let path = entry?.path();
            if path.is_dir() && !is_hidden(&path) {
                projects.extend(Project::load(&path)?);
            }
        }
        projects.sort_by(|a, b| natural_cmp(&a.title(), &b.title()));
        Ok(projects)
    }

    /// Picks a project by slug, title, or an unambiguous part of either. With no query, uses the
    /// project `cwd` is inside, or the only project in the vault.
    pub fn find_project(&self, query: Option<&str>, cwd: &Path) -> Result<Project> {
        let projects = self.projects()?;
        if projects.is_empty() {
            bail!("there are no projects yet; start one with `story-time new \"Title\"`");
        }
        let names = || {
            projects
                .iter()
                .map(|p| p.slug.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        let Some(query) = query else {
            if let Some(project) = projects.iter().find(|p| cwd.starts_with(&p.dir)) {
                return Ok(project.clone());
            }
            if let [only] = projects.as_slice() {
                return Ok(only.clone());
            }
            bail!("which project? Name one of: {}", names());
        };
        let wanted_slug = slugify(query);
        let wanted_title = query.to_lowercase();
        if let Some(project) = projects
            .iter()
            .find(|p| p.slug == wanted_slug || p.title().to_lowercase() == wanted_title)
        {
            return Ok(project.clone());
        }
        let matches: Vec<&Project> = projects
            .iter()
            .filter(|p| {
                p.slug.contains(&wanted_slug) || p.title().to_lowercase().contains(&wanted_title)
            })
            .collect();
        match matches.as_slice() {
            [only] => Ok((*only).clone()),
            [] => bail!("no project matches \"{query}\". Projects: {}", names()),
            several => bail!(
                "\"{query}\" matches several projects: {}",
                several
                    .iter()
                    .map(|p| p.slug.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// Every book in every project, with its contents and word count.
    pub fn measure(&self) -> Result<Vec<Measured>> {
        let mut measured = Vec::new();
        for project in self.projects()? {
            for book in project.books()? {
                let contents = book.contents()?;
                measured.push(Measured {
                    project: project.clone(),
                    words: contents.words(),
                    book,
                    contents,
                });
            }
        }
        Ok(measured)
    }

    /// The vault's scratchpad, then each project's.
    pub fn scratchpads(&self) -> Result<Vec<Scratchpad>> {
        let mut scratchpads = vec![Scratchpad::of_vault(self)?];
        for project in self.projects()? {
            scratchpads.push(Scratchpad::of_project(&project)?);
        }
        Ok(scratchpads)
    }

    /// Word counts as the writing log records them: each book's, then each scratchpad's. Every
    /// scratchpad is included, even an empty one, so moving a scene into one is never counted as
    /// words lost.
    pub fn counts(&self, measured: &[Measured]) -> Result<Vec<(String, u64)>> {
        let mut counts: Vec<(String, u64)> = measured
            .iter()
            .map(|m| (m.book.log_key(), m.words))
            .collect();
        for scratchpad in self.scratchpads()? {
            counts.push((scratchpad.log_key(), scratchpad.words));
        }
        Ok(counts)
    }

    /// Measures every book and scratchpad and records the counts that changed in the writing log.
    pub fn snapshot(&self, now: NaiveDateTime) -> Result<(Vec<Measured>, History)> {
        let measured = self.measure()?;
        let path = self.history_path();
        let mut history = History::load(&path)?;
        history.record(&path, now, &self.counts(&measured)?)?;
        Ok((measured, history))
    }

    /// Every file in the vault outside hidden folders, apart from the second copies of notes that
    /// cloud storage makes.
    pub fn files(&self) -> Result<Vec<PathBuf>> {
        let mut files = Vec::new();
        walk(&self.root, &mut files)?;
        files.retain(|path| !is_copy(path));
        Ok(files)
    }

    /// Another note with this name anywhere in the vault. Obsidian resolves links by name, so
    /// two notes sharing one make links ambiguous.
    pub fn note_named(&self, name: &str, except: &Path) -> Result<Option<PathBuf>> {
        Ok(markdown_files(&self.root)?.into_iter().find(|path| {
            path != except
                && path
                    .file_stem()
                    .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case(name))
        }))
    }
}

/// A book with its contents and total words, as measured at one moment.
#[derive(Debug, Clone)]
pub struct Measured {
    pub project: Project,
    pub book: Book,
    pub contents: Contents,
    /// Words in all the book's scenes, placed or not.
    pub words: u64,
}

/// The notes under `dir`, skipping hidden folders and the second copies cloud storage makes
/// ([`copies`]), which are versions of a note rather than notes. A missing folder has none.
pub(crate) fn markdown_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = every_note(dir)?;
    files.retain(|path| !is_copy(path));
    Ok(files)
}

/// Every Markdown file under `dir` outside hidden folders, second copies included.
pub(crate) fn every_note(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk(dir, &mut files)?;
    files.retain(|path| is_note(path));
    Ok(files)
}

/// Whether `path` is a second copy of the note beside it.
fn is_copy(path: &Path) -> bool {
    is_note(path) && copies::original(path).is_some()
}

/// Every file under `dir` outside hidden folders, second copies included, in natural order of
/// their paths.
pub(crate) fn files_under(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    walk(dir, &mut files)?;
    files.sort_by(|a, b| natural_cmp(&a.to_string_lossy(), &b.to_string_lossy()));
    Ok(files)
}

/// Whether `path` names a Markdown note.
pub(crate) fn is_note(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
}

fn walk(dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", dir.display())),
    };
    for entry in entries {
        let path = entry?.path();
        if is_hidden(&path) {
            continue;
        }
        if path.is_dir() {
            walk(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}

pub(crate) fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn its_root_is_a_path_people_can_read() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        assert!(
            !vault.root.to_string_lossy().starts_with(r"\\?\"),
            "{}",
            vault.root.display()
        );
        assert!(vault.root.is_absolute());
        let note = vault.root.join("note.md");
        fs::write(&note, "Text.\n").unwrap();
        assert!(
            canonical(&dir.path().join("note.md"))
                .unwrap()
                .starts_with(&vault.root)
        );
    }

    #[test]
    fn shows_paths_in_the_vault_with_slashes() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let scene = vault.root.join("world").join("scenes").join("arrival.md");
        assert_eq!(vault.display(&scene), "world/scenes/arrival.md");
        let outside = dir.path().parent().unwrap().join("elsewhere.md");
        assert_eq!(vault.display(&outside), outside.display().to_string());
    }

    #[test]
    fn finds_a_path_written_with_slashes() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join(".obsidian")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        let scene = vault.root.join("world").join("scenes").join("arrival.md");
        // Compared as text, as the desktop app compares them: on Windows every separator is `\`.
        assert_eq!(
            vault.path("world/scenes/arrival.md").to_string_lossy(),
            scene.to_string_lossy()
        );
        assert_eq!(
            vault.display(&vault.path("world/scenes/arrival.md")),
            "world/scenes/arrival.md"
        );
    }
}
