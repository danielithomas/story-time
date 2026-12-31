// App state and the actions that change it.
//
// The open note's text lives in the editor and in `body` below rather than in reactive state, so
// typing doesn't re-render the interface. Saves happen a moment after typing stops, run one at a
// time, and never overwrite a file that changed on disk since it was read: that becomes a
// conflict for the writer to resolve.

import { getCurrentWindow } from "@tauri-apps/api/window";
import { open } from "@tauri-apps/plugin-dialog";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import { api } from "./api";
import { formatNumber, plural } from "./format";
import type {
  BibleKind,
  ChapterRef,
  ChapterSpot,
  Choices,
  Compared,
  FolderInfo,
  ImportChoices,
  ImportPlan,
  MissingNote,
  NoteDoc,
  NoteRef,
  NoteVersion,
  Pick,
  ProjectSummary,
  ProjectTree,
  PropertyValue,
  RelocatedNote,
  ScenePlace,
  SceneRef,
  SceneSpot,
  SearchResult,
  SearchSpot,
  SettingsInfo,
  Suggestion,
  TodayInfo,
  VaultInfo,
  WaitingNote,
} from "./types";

/** The views; Settings isn't one of the tabs, and opens from the bookshelf's name or Ctrl+,. */
export type View = "write" | "board" | "timeline" | "progress" | "check" | "ideas" | "settings";

/** The app's colours: the system's, or always light or dark. Kept for this computer only. */
export type Theme = "system" | "light" | "dark";
const THEME_KEY = "story-time:theme";

/** When the line being written stays in the middle of the window. Kept for this computer only. */
export type Typewriter = "focus" | "always" | "off";
const TYPEWRITER_KEY = "story-time:typewriter";

export const VIEWS: { key: View; label: string; needsProject: boolean }[] = [
  { key: "write", label: "Write", needsProject: true },
  { key: "board", label: "Board", needsProject: true },
  { key: "timeline", label: "Timeline", needsProject: true },
  { key: "progress", label: "Progress", needsProject: true },
  { key: "check", label: "Check", needsProject: true },
  { key: "ideas", label: "Ideas", needsProject: false },
];

export type SaveState = "saved" | "unsaved" | "saving" | "conflict" | "error";

interface Toast {
  id: number;
  message: string;
  tone: "info" | "error";
  action?: { label: string; run: () => void };
}

export const app = $state({
  ready: false,
  theme: (localStorage.getItem(THEME_KEY) ?? "system") as Theme,
  typewriter: (localStorage.getItem(TYPEWRITER_KEY) ?? "focus") as Typewriter,
  vault: null as VaultInfo | null,
  /** The welcome screen's form for starting a bookshelf is showing. */
  starting: false,
  /** The welcome screen's list of bookshelves to open is showing. */
  opening: false,
  /** A folder holding other things, waiting for the writer to say it may be set up. */
  pendingFolder: null as FolderInfo | null,
  choices: null as Choices | null,
  projects: [] as ProjectSummary[],
  /** The open project, and the book open in it. */
  slug: null as string | null,
  book: null as string | null,
  tree: null as ProjectTree | null,
  doc: null as NoteDoc | null,
  /** Bumped whenever the editor should load `doc.body` afresh. */
  docVersion: 0,
  docWords: 0,
  saveState: "saved" as SaveState,
  view: "write" as View,
  /** The Timeline view shows the whole world, not just the open book. */
  wholeWorld: false,
  focus: false,
  today: null as TodayInfo | null,
  /** Set while the new-project dialog is open: for a new project, or a new book in the open one. */
  newProject: null as { title: string; idea: string | null; mode: "project" | "book" } | null,
  /** The Word document being brought in, and how it would split as first read. */
  importing: null as { path: string; title: string; plan: ImportPlan } | null,
  toasts: [] as Toast[],
  /** Syncing with other computers: where it stands, and notes waiting for a choice of version. */
  sync: {
    state: "idle" as "idle" | "syncing" | "synced" | "failed",
    /** When the last sync finished, as an ISO time. */
    at: null as string | null,
    error: "",
    waiting: [] as WaitingNote[],
  },
  /** The open note's two versions, compared, with what to keep from each. */
  compare: null as Comparing | null,
  /** The search window: what was last searched for, and whether only in the open world. */
  search: { open: false, query: "", world: false },
  /** Where in the open note the editor should go, for words just searched for. */
  goTo: null as SearchSpot | null,
});

export interface Comparing {
  path: string;
  /** The second copy it is compared with, if cloud storage kept one. */
  copy: string | null;
  /** The earlier version it is compared with, from a daily backup, rather than another computer's. */
  earlier: NoteVersion | null;
  compared: Compared;
  /** What to keep at each difference in the body, in order. */
  picks: Pick[];
  /** The properties to take the other version's value of. */
  takeOther: string[];
  saving: boolean;
}

const SAVE_DELAY = 800;
const PROPERTY_DELAY = 500;
const COUNT_DELAY = 300;
const REFRESH_DELAY = 1500;
const SNAPSHOT_EVERY = 10 * 60 * 1000;
/** How long after the last change a bookshelf that keeps a history records it. */
const HISTORY_DELAY = 5 * 60 * 1000;
/** How long since the last sync before coming back to the window syncs again. */
const SYNC_STALE = 10 * 60 * 1000;

let body = "";
let bodyDirty = false;
let pendingProperties: Record<string, PropertyValue> = {};
let saveQueue: Promise<void> = Promise.resolve();
let saveTimer: ReturnType<typeof setTimeout> | undefined;
let countTimer: ReturnType<typeof setTimeout> | undefined;
let refreshTimer: ReturnType<typeof setTimeout> | undefined;
let historyTimer: ReturnType<typeof setTimeout> | undefined;

const hasPending = () => bodyDirty || Object.keys(pendingProperties).length > 0;

// ---- Starting up and choosing a folder ----

export async function init() {
  applyTheme();
  try {
    app.choices = await api.choices();
    app.vault = await api.vaultStatus();
    if (app.vault && !app.vault.needsUpgrade) await enterVault();
  } catch (error) {
    toastError(error);
  }
  app.ready = true;
  if (import.meta.env.DEV) void import("./dev").then((dev) => dev.run());

  setInterval(() => {
    if (app.vault && !app.vault.needsUpgrade) api.recordSnapshot().catch(() => {});
    void backUp(true);
  }, SNAPSHOT_EVERY);
  window.addEventListener("focus", () => {
    void reloadIfChangedElsewhere();
    if (app.vault && !app.vault.needsUpgrade) void loadWaiting();
    // Back at this computer after a while: bring in what was written on another.
    const last = app.sync.at ? Date.parse(app.sync.at) : 0;
    if (app.vault?.syncAddress && Date.now() - last > SYNC_STALE) void syncNow();
  });
  window.addEventListener("keydown", onKey);
  await getCurrentWindow().onCloseRequested(async (event) => {
    await save();
    if (app.saveState === "conflict" || app.saveState === "error") {
      event.preventDefault();
      toast("This note hasn't been saved yet. Resolve the problem above, then close again.", undefined, "error");
      return;
    }
    if (app.vault && !app.vault.needsUpgrade) await api.recordSnapshot().catch(() => {});
    await recordHistory(false);
    if (app.vault?.syncAddress) await api.pushInBackground().catch(() => {});
    await backUp(false);
  });
}

let historyError = "";

/**
 * Records the bookshelf's changes in its history, if it keeps one, and with `share`, syncs them
 * when the bookshelf syncs with other computers. A failure is shown once.
 */
async function recordHistory(share = true): Promise<void> {
  clearTimeout(historyTimer);
  if (!app.vault?.keepHistory || app.vault.needsUpgrade) return;
  if (share && app.vault.syncAddress) return syncNow();
  try {
    await api.recordHistory();
    historyError = "";
  } catch (error) {
    const message = `Couldn't record this bookshelf's history: ${error}`;
    if (message !== historyError) toast(message, undefined, "error");
    historyError = message;
  }
}

/** Runs `task` in turn with saves, so files aren't written while it changes them. */
function withSavesHeld<T>(task: () => Promise<T>): Promise<T> {
  const run = saveQueue.then(task);
  saveQueue = run.then(
    () => {},
    () => {},
  );
  return run;
}

/**
 * Syncs with the other computers: records and fetches while the writer carries on, merges with
 * saves held, then shares. A note open here that another computer changed is reloaded if it has
 * no unsaved changes; otherwise saving it asks which version to keep, as for any outside change.
 */
export async function syncNow(): Promise<void> {
  if (!app.vault?.keepHistory || app.sync.state === "syncing") return;
  if (!app.vault.syncAddress) return recordHistory(false);
  clearTimeout(historyTimer);
  app.sync.state = "syncing";
  try {
    await save();
    let shared = false;
    for (let attempt = 0; attempt < 2 && !shared; attempt++) {
      await api.syncFetch();
      const merged = await withSavesHeld(() => api.syncMerge());
      if (merged.changed.length) await broughtIn(merged.changed);
      shared = await api.syncPush();
    }
    if (!shared) throw new Error("another computer kept sharing changes at the same moment; sync again in a minute");
    app.sync.state = "synced";
    app.sync.at = new Date().toISOString();
    app.sync.error = "";
    historyError = "";
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    app.sync.state = "failed";
    if (`Not synced: ${message}` !== historyError) toast(`Not synced: ${message}`, undefined, "error");
    historyError = `Not synced: ${message}`;
    app.sync.error = message;
  }
  await loadWaiting();
}

/** After a sync rewrote `changed`, shows the bookshelf as it now is. */
async function broughtIn(changed: string[]) {
  const doc = app.doc;
  if (doc && changed.includes(doc.path) && !hasPending() && app.saveState === "saved") {
    try {
      setDoc(await api.readNote(doc.path));
      toast("Brought in changes to this note from another computer.");
    } catch {
      clearDoc();
    }
  }
  await loadProjects().catch(() => {});
  if (app.slug) app.tree = await api.projectTree(app.slug, app.book).catch(() => app.tree);
  await refreshToday().catch(() => {});
}

/** Looks for notes with two versions: after a sync, and for copies cloud storage made, on coming back to the window. */
async function loadWaiting() {
  try {
    app.sync.waiting = await api.waitingNotes();
    const compare = app.compare;
    const still = (waiting: WaitingNote) => waiting.path === compare?.path && waiting.copy === compare.copy;
    if (compare && !compare.earlier && !app.sync.waiting.some(still)) app.compare = null;
  } catch {
    // Unknown until the next look.
  }
}

/** The open note's other version, if it has two. */
export const otherVersion = () => app.sync.waiting.find((waiting) => waiting.path === app.doc?.path);

/** Opens a note in its project, whichever is open now. */
export async function openInProject(path: string) {
  try {
    const doc = await api.readNote(path);
    app.view = "write";
    const elsewhere = doc.project !== app.slug || (doc.book && doc.book !== app.book);
    if (doc.project && elsewhere) await selectProject(doc.project, doc.book, path);
    else await openNote(path);
  } catch (error) {
    toastError(error);
  }
}

/** Opens a note that was searched for, at the words found in it. The ideas file has a screen of its own. */
export async function openFound(note: SearchResult, spot: SearchSpot | null) {
  if (note.kind === "ideas") {
    app.view = "ideas";
    return;
  }
  await openInProject(note.path);
  if (app.doc?.path !== note.path || !spot) return;
  closeCompare();
  app.goTo = spot;
}

/** Opens the search window, looking for the words selected in the note, if there are any. */
export function openSearch() {
  if (!app.vault || app.vault.needsUpgrade || document.querySelector("[aria-modal='true']")) return;
  const selected = window.getSelection()?.toString().trim() ?? "";
  if (selected && selected.length <= 80 && !selected.includes("\n")) app.search.query = selected;
  app.search.open = true;
}

/** Settles the open note's two versions: the other computer's, or this one. */
export async function decideVersion(useOther: boolean) {
  const doc = app.doc;
  const other = otherVersion();
  if (!doc || !other || !(await settle())) return;
  try {
    await withSavesHeld(() => api.decideVersion(doc.path, other.copy, useOther));
    if (useOther) setDoc(await api.readNote(doc.path));
    await loadWaiting();
    if (other.copy) toast(`${useOther ? "Now using the copy" : "Kept this one"}. The other version is in the trash.`);
    else toast(useOther ? "Now using the other computer's version." : "Kept this computer's version.");
    scheduleRefresh();
  } catch (error) {
    toastError(error);
  }
}

/** Compares the open note's two versions, once it is saved. Everything starts as this computer's. */
export async function compareVersions() {
  const other = otherVersion();
  if (other) await compareWith(other.copy, null);
}

/** Compares the open note with an earlier version of it, once it is saved. Everything starts as it is now. */
export const compareEarlier = (earlier: NoteVersion) => compareWith(null, earlier);

async function compareWith(copy: string | null, earlier: NoteVersion | null) {
  const doc = app.doc;
  if (!doc || !(await settle())) return;
  try {
    const compared = await api.compareVersions(doc.path, copy, earlier);
    const differences = compared.parts.filter((part) => part.kind === "different").length;
    const picks = Array(differences).fill("here");
    app.compare = { path: doc.path, copy, earlier, compared, picks, takeOther: [], saving: false };
    app.view = "write";
  } catch (error) {
    toastError(error);
  }
}

export function closeCompare() {
  app.compare = null;
}

/** Saves the open note as put together from the two versions compared, which settles a waiting note. */
export async function saveCompared() {
  const compare = app.compare;
  if (!compare || compare.saving || !(await settle())) return;
  compare.saving = true;
  try {
    const { path, copy, compared } = compare;
    const earlier = $state.snapshot(compare.earlier);
    const properties = $state.snapshot(compare.takeOther);
    const picks = $state.snapshot(compare.picks);
    const { hash: baseHash, otherHash } = compared;
    await withSavesHeld(() => api.combineVersions({ path, copy, earlier, baseHash, otherHash, properties, picks }));
    app.compare = null;
    setDoc(await api.readNote(path));
    await loadWaiting();
    toast(
      earlier
        ? "Saved. The note as it was before this is in the trash."
        : copy
          ? "Saved. The versions you didn't keep whole are in the trash."
          : "Saved. Your other computers will have this version once they sync.",
    );
    scheduleRefresh();
  } catch (error) {
    compare.saving = false;
    toastError(error);
  }
}

/** Returns a missing note to the bookshelf from a daily backup, and opens it. */
export async function bringBack(missing: MissingNote): Promise<boolean> {
  if (!(await settle())) return false;
  try {
    const path = await withSavesHeld(() => api.bringBackNote(missing.version));
    await loadProjects();
    if (app.slug) app.tree = await api.projectTree(app.slug, app.book).catch(() => app.tree);
    await openInProject(path);
    const unplaced = app.tree?.book?.unplaced.some((scene) => scene.path === path);
    toast(`${missing.title} is back${unplaced ? ", as an unplaced scene. Drag it into a chapter on the Board" : ""}.`);
    scheduleRefresh();
    return true;
  } catch (error) {
    toastError(error);
    return false;
  }
}

/** Starts syncing with the repository at `address`. */
export async function connectSync(address: string): Promise<boolean> {
  if (!(await settle())) return false;
  try {
    const synced = await withSavesHeld(() => api.connectSync(address));
    if (app.vault) app.vault.syncAddress = address.trim();
    if (synced.changed.length) await broughtIn(synced.changed);
    app.sync.state = "synced";
    app.sync.at = new Date().toISOString();
    app.sync.error = "";
    await loadWaiting();
    return true;
  } catch (error) {
    toastError(error);
    return false;
  }
}

/** Stops syncing with other computers. */
export async function disconnectSync(): Promise<SettingsInfo | null> {
  try {
    const settings = await api.disconnectSync();
    if (app.vault) app.vault.syncAddress = null;
    app.sync = { state: "idle", at: null, error: "", waiting: app.sync.waiting };
    return settings;
  } catch (error) {
    toastError(error);
    return null;
  }
}

/** Copies a bookshelf from another computer's sync address, and opens it. */
export async function cloneBookshelf(address: string, place: string) {
  if (!(await settle())) return;
  app.vault = await api.cloneBookshelf(address, place);
  app.opening = false;
  app.view = "write";
  await enterVault();
}

/** Records the history a few minutes after the last change, so a pause in writing makes one entry. */
function scheduleHistory() {
  if (!app.vault?.keepHistory) return;
  clearTimeout(historyTimer);
  historyTimer = setTimeout(() => void recordHistory(), HISTORY_DELAY);
}

/** Starts or stops keeping a history of the open bookshelf. */
export async function setKeepHistory(on: boolean): Promise<SettingsInfo | null> {
  try {
    const settings = await api.setKeepHistory(on);
    if (app.vault) {
      app.vault.keepHistory = settings.keepHistory;
      app.vault.syncAddress = settings.keepHistory ? settings.syncAddress : null;
      if (settings.keepHistory) app.vault.inGit = true;
    }
    if (!on) clearTimeout(historyTimer);
    // A bookshelf whose repository already has somewhere to sync with starts syncing at once.
    if (on && settings.syncAddress) void syncNow();
    return settings;
  } catch (error) {
    toastError(error);
    return null;
  }
}

let backupError = "";

/**
 * Backs up the open bookshelf, if this computer does: with `daily`, only when there's no copy from
 * today yet. A failure is shown once, not every time it recurs.
 */
async function backUp(daily: boolean) {
  if (!app.vault || app.vault.needsUpgrade) return;
  try {
    await api.backUp(daily);
    backupError = "";
  } catch (error) {
    const message = `Couldn't back up this bookshelf: ${error}`;
    if (message !== backupError) toast(message, undefined, "error");
    backupError = message;
  }
}

async function enterVault() {
  await loadProjects();
  const last = remembered("project");
  const slug = app.projects.find((p) => p.slug === last)?.slug ?? app.projects[0]?.slug;
  if (slug) {
    await selectProject(slug);
  } else {
    app.slug = null;
    app.book = null;
    app.tree = null;
    clearDoc();
  }
  await refreshToday();
  void backUp(true);
  app.sync = { state: "idle", at: null, error: "", waiting: [] };
  if (app.vault?.keepHistory) void syncNow();
  void loadWaiting();
}

export function setTheme(theme: Theme) {
  app.theme = theme;
  localStorage.setItem(THEME_KEY, theme);
  applyTheme();
}

export function setTypewriter(typewriter: Typewriter) {
  app.typewriter = typewriter;
  localStorage.setItem(TYPEWRITER_KEY, typewriter);
}

function applyTheme() {
  if (app.theme === "system") delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = app.theme;
}

/** Saves the bookshelf's settings, then shows the new daily goal. */
export async function saveSettings(settings: {
  dailyGoal: number;
  author: string;
  contact: string[];
  paper: string;
  spelling: string[];
}) {
  try {
    app.vault = await api.saveSettings(settings);
    await refreshToday();
  } catch (error) {
    toastError(error);
  }
}

/** Opens a bookshelf the writer picks. A folder holding other things waits for them to agree first. */
export async function chooseVault() {
  const picked = await open({ directory: true, multiple: false, title: "Open a bookshelf" });
  if (typeof picked !== "string") return;
  try {
    const folder = await api.inspectFolder(picked);
    if (folder.state === "occupied") app.pendingFolder = folder;
    else await openFolder(picked);
  } catch (error) {
    toastError(error);
  }
}

/** Sets up and opens the folder the writer agreed to. */
export async function setUpPendingFolder() {
  const folder = app.pendingFolder;
  app.pendingFolder = null;
  if (folder) await openFolder(folder.path);
}

export async function openFolder(path: string) {
  if (!(await settle())) return;
  try {
    app.vault = await api.openVault(path);
    app.starting = false;
    app.opening = false;
    app.view = "write";
    if (!app.vault.needsUpgrade) await enterVault();
  } catch (error) {
    toastError(error);
  }
}

/** Asks where a new bookshelf should go, starting from `current`. */
export async function chooseBookshelfPlace(current: string): Promise<string | null> {
  const picked = await open({
    directory: true,
    multiple: false,
    defaultPath: current || undefined,
    title: "Where should the bookshelf go?",
  });
  return typeof picked === "string" ? picked : null;
}

/**
 * Makes a new bookshelf and opens it, on the first scene of the book the writer named. Returns
 * whether it's new, and not one copied from its repository. Errors are left to the caller, which
 * shows them in its form.
 */
export async function startBookshelf(how: Parameters<typeof api.startBookshelf>[0]) {
  if (!(await settle())) return false;
  const started = await api.startBookshelf(how);
  app.vault = started.vault;
  app.starting = false;
  app.view = "write";
  await enterVault();
  const book = started.book;
  if (book) await selectProject(book.project, book.book, book.scene);
  if (started.copied) toast("That repository already held a bookshelf, so Story Time opened it here.");
  for (const problem of started.problems) toast(problem, undefined, "error");
  return !started.copied;
}

/** Upgrades a folder in story-time 0.1's layout, then opens it. */
export async function upgradeVault() {
  try {
    const backup = await api.upgradeVault();
    app.vault = await api.vaultStatus();
    await enterVault();
    toast(`Upgraded. The bookshelf as it was is kept in ${backup}.`);
  } catch (error) {
    toastError(error);
  }
}

// ---- Projects and notes ----

async function loadProjects() {
  app.projects = await api.listProjects();
}

/**
 * Opens a project, with `book` (else the book last open in it, else its first) open in it, and
 * `note` (else the note last open, else the book note) in the editor.
 */
export async function selectProject(slug: string, book: string | null = null, note: string | null = null) {
  if (!(await settle())) return;
  // The message's Undo is for the book open now.
  dismiss(moveToast);
  try {
    app.slug = slug;
    remember("project", slug);
    app.tree = await api.projectTree(slug, book ?? remembered(`book:${slug}`));
    app.book = app.tree.book?.summary.slug ?? null;
    if (app.book) remember(`book:${slug}`, app.book);
    const last = remembered(`note:${slug}`);
    const known = allNotes(app.tree).some((note) => note.path === last);
    const start = app.tree.book?.note.path ?? app.tree.projectNote.path;
    await openNote(note ?? (known && last && !book ? last : start), false);
  } catch (error) {
    toastError(error);
  }
}

export async function selectBook(book: string) {
  if (app.slug) await selectProject(app.slug, book);
}

export function allNotes(tree: ProjectTree): NoteRef[] {
  const book = tree.book;
  return [
    tree.projectNote,
    ...(book ? [book.note, ...(book.flowNote ? [book.flowNote] : []), ...bookScenes(tree)] : []),
    ...tree.characters,
    ...tree.locations,
    ...tree.world,
    ...(tree.timeline ? [tree.timeline] : []),
    ...tree.research,
    ...tree.scratchpad,
    ...tree.vaultResearch,
    ...tree.vaultScratchpad,
  ];
}

/** Every scene in the open book: those in its contents, in order, then the unplaced. */
export function bookScenes(tree: ProjectTree | null): SceneRef[] {
  const book = tree?.book;
  if (!book) return [];
  return [...book.parts.flatMap((part) => part.chapters.flatMap((chapter) => chapter.scenes)), ...book.unplaced];
}

/** A link to a note, written so that both Story Time and Obsidian follow it. */
export function linkFrom(from: string, to: string): Promise<string> {
  return api.linkFor(from, to);
}

/** Opens a note in the editor, saving the current one first. */
export async function openNote(path: string, show = true) {
  if (app.doc?.path !== path) {
    if (!(await settle())) return;
    try {
      setDoc(await api.readNote(path));
      if (app.slug) remember(`note:${app.slug}`, path);
    } catch (error) {
      toastError(error);
      return;
    }
  }
  if (show) app.view = "write";
}

function setDoc(doc: NoteDoc) {
  // A comparison made from another note, or from this one before it changed, no longer applies.
  if (app.compare && (app.compare.path !== doc.path || app.compare.compared.hash !== doc.hash)) app.compare = null;
  app.doc = doc;
  body = doc.body;
  bodyDirty = false;
  pendingProperties = {};
  app.docWords = doc.words;
  app.saveState = "saved";
  app.docVersion++;
}

function clearDoc() {
  app.compare = null;
  app.doc = null;
  body = "";
  bodyDirty = false;
  pendingProperties = {};
  app.docWords = 0;
  app.saveState = "saved";
  app.docVersion++;
}

export function openNewProject(title = "", idea: string | null = null) {
  app.newProject = { title, idea, mode: "project" };
}

export function openNewBook() {
  if (app.slug) app.newProject = { title: "", idea: null, mode: "book" };
}

export async function createProject(args: {
  title: string;
  world: string | null;
  form: string;
  target: number | null;
  structure: string;
  fromIdea: string | null;
}) {
  if (!(await settle())) return;
  const created = await api.createProject(args);
  app.newProject = null;
  await loadProjects();
  await selectProject(created.project, created.book, created.scene);
  app.view = "write";
  toast(`Started ${created.title}.`);
}

/** Adds a book to the open project. Story Time adds it to the project note's list of books. */
export async function createBook(args: { title: string; form: string; target: number | null; structure: string }) {
  if (!app.slug || !(await settle())) return;
  const created = await api.createBook({ slug: app.slug, ...args });
  app.newProject = null;
  await loadProjects();
  await selectProject(created.project, created.book, created.scene);
  app.view = "write";
  toast(`Added ${created.title}.`);
}

export const noImportChoices = (): ImportChoices => ({
  kinds: {},
  lines: {},
  titles: {},
  names: {},
  leave: [],
  noTitlePage: false,
});

/** Asks for a Word document, then shows how it would split. `title` is the book's, if it's known. */
export async function chooseWord(title = "") {
  const picked = await open({
    multiple: false,
    title: "Choose a Word document",
    // Older ones can't be read, but Story Time can say how to bring them up to date.
    filters: [{ name: "Word documents", extensions: ["docx", "docm", "doc"] }],
  });
  if (typeof picked === "string") await openWord(picked, title);
}

export async function openWord(path: string, title = "") {
  try {
    app.importing = { path, title: title.trim(), plan: await api.readWord(path, noImportChoices()) };
  } catch (error) {
    toastError(error);
  }
}

/** Makes the book, and opens it on its first scene. Errors are left to the caller. */
export async function makeImport(args: Parameters<typeof api.importWord>[0]) {
  if (!(await settle())) return;
  const made = await api.importWord(args);
  app.importing = null;
  await loadProjects();
  await selectProject(made.project, made.book, made.scene);
  app.view = "write";
  toast(`Brought in ${made.title}.`);
}

export async function addNote(kind: BibleKind, name: string) {
  if (!app.slug) return;
  const slug = app.slug;
  await added(() => api.addNote(slug, kind, name));
}

/** Adds a scene to the open book. Story Time lists it in the book's contents unless it is unplaced. */
export async function addScene(name: string, place: ScenePlace) {
  if (!app.slug) return;
  const [slug, book] = [app.slug, app.book];
  await added(() => api.addScene(slug, book, name, place));
}

/** Adds an empty scrap to the open project's scratchpad, or the vault's, and opens it. */
export async function addScrap(inProject: boolean) {
  const slug = inProject ? app.slug : null;
  await added(() => api.addScrap(slug));
}

/** Adds a research note to the open project, or the vault. */
export async function addResearch(inProject: boolean, name: string) {
  const slug = inProject ? app.slug : null;
  await added(() => api.addResearch(slug, name));
}

async function added(add: () => Promise<{ path: string; name: string; sameName: string | null }>) {
  // Adding a scene rewrites the book note's contents, so any edits to it are saved first.
  if (!app.slug || !(await settle())) return;
  try {
    const note = await add();
    app.tree = await api.projectTree(app.slug, app.book);
    await openNote(note.path);
    if (note.sameName) {
      toast(`${note.sameName} has the same name, so links to "${note.name}" may go to either note.`);
    }
  } catch (error) {
    toastError(error);
  }
}

/**
 * Renames a note: its name, its file name and every link to it change together. A book's or world's own note renames
 * the book or world, folder and all, and the app follows it. With no name, its file is renamed to match its name.
 * Returns whether it was renamed.
 */
export async function renameNote(path: string, name: string | null): Promise<boolean> {
  if (!(await settle())) return false;
  try {
    const open = app.doc;
    const renamed = await api.renameNote(path, name, open?.path ?? null);
    if ((renamed.kind === "project" || renamed.kind === "book") && app.slug === renamed.oldProject) {
      // The open world, or its open book, has a new folder.
      await loadProjects();
      app.slug = renamed.project;
      if (renamed.kind === "book" && app.book === renamed.oldBook) app.book = renamed.book;
      if (app.slug) remember("project", app.slug);
      if (app.slug && app.book) remember(`book:${app.slug}`, app.book);
    } else if (renamed.kind === "project" || renamed.kind === "book") {
      await loadProjects();
    }
    if (app.slug) app.tree = await api.projectTree(app.slug, app.book);
    if (open && app.doc?.path === open.path && !hasPending()) {
      // The open note may have moved, or linked to the renamed one and so changed on disk.
      const fresh = await api.readNote(renamed.openNow ?? open.path);
      if (fresh.path !== open.path || fresh.hash !== open.hash) {
        setDoc(fresh);
        if (app.slug) remember(`note:${app.slug}`, fresh.path);
      }
    }
    const file = renamed.path.split(/[\\/]/).pop();
    const done = name === null ? `Renamed the file to ${file}.` : `Renamed to ${renamed.name}.`;
    const links = renamed.links ? ` Updated ${plural(renamed.links, "link")} in ${plural(renamed.notes, "note")}.` : "";
    toast(done + links);
    if (renamed.sameName) {
      toast(`${renamed.sameName} has the same file name, so links to it may open either note in Obsidian.`);
    }
    return true;
  } catch (error) {
    toastError(error);
    return false;
  }
}

/**
 * Adds `name` to a note's other names (its aliases after the first), as when a spelling Check flagged is meant. Its
 * name stays first. Nothing is written if the note changed on disk since it was read.
 */
export async function addOtherName(path: string, name: string) {
  if (!(await settle())) return;
  try {
    const doc = await api.readNote(path);
    const value = doc.properties.aliases;
    const aliases = Array.isArray(value) ? value : value ? [value] : [];
    const list = aliases.length ? [...aliases, name] : [doc.title, name];
    const saved = await api.saveNote({ path, properties: { aliases: list }, baseHash: doc.hash, force: false });
    if (saved.conflict) throw new Error(`${doc.title} changed on disk just now. Try again.`);
    if (app.doc?.path === path && !hasPending()) setDoc(await api.readNote(path));
    toast(`Added ${name} to ${doc.title}'s other names.`);
  } catch (error) {
    toastError(error);
  }
}

/** Ignores suggestions Check made about a world, or with `ignore` false, lets it make them again. */
export async function ignoreSuggestions(slug: string, suggestions: Suggestion[], ignore: boolean): Promise<boolean> {
  try {
    await withSavesHeld(() => api.ignoreSuggestions(slug, suggestions, ignore));
    scheduleHistory();
    return true;
  } catch (error) {
    toastError(error);
    return false;
  }
}

/**
 * Deletes a scene, world-bible note, research or scrap by moving it to the system trash, where it can be restored. A
 * scene comes out of its book's contents first. If it was open, its book (or world) opens instead.
 */
export async function deleteNote(path: string) {
  if (!app.slug || !(await settle())) return;
  try {
    const name = await api.deleteNote(path);
    app.tree = await api.projectTree(app.slug, app.book);
    if (app.doc?.path === path) await openNote(app.tree.book?.note.path ?? app.tree.projectNote.path, false);
    toast(`Moved ${name} to the system trash. Restore it from there if you need it back.`);
  } catch (error) {
    toastError(error);
  }
}

/**
 * Deletes the open book. Its scenes move to its world's scratchpad, unless `withScenes`, and the rest of it goes to the
 * system trash. The world's next book opens, or the world itself if it has no other.
 */
export async function deleteBook(withScenes: boolean) {
  const [slug, book] = [app.slug, app.book];
  if (!slug || !book || !(await settle())) return;
  const world = app.tree?.project.title ?? "the world";
  try {
    const deleted = await api.deleteBook(slug, book, withScenes);
    await loadProjects();
    const next = app.projects.find((project) => project.slug === slug)?.books[0]?.slug ?? null;
    await selectProject(slug, next);
    const scenes = deleted.kept === 1 ? "Its scene is" : `Its ${plural(deleted.kept, "scene")} are`;
    toast(
      deleted.kept
        ? `Deleted ${deleted.title}. ${scenes} in ${world}'s scratchpad; the rest went to the system trash.`
        : `Moved ${deleted.title} to the system trash.`,
    );
  } catch (error) {
    toastError(error);
  }
}

/** Deletes the open world, sending its whole folder to the system trash in one piece. Another world opens, if any. */
export async function deleteProject() {
  const slug = app.slug;
  if (!slug || !(await settle())) return;
  try {
    const title = await api.deleteProject(slug);
    clearDoc();
    await enterVault();
    toast(`Moved ${title} to the system trash, with everything in it. Restore it from there if you need it back.`);
  } catch (error) {
    toastError(error);
  }
}

/** Cuts a scene from its book to its world's scratchpad, out of the book's contents. It stays open. */
export async function cutScene(path: string) {
  await relocated(path, () => api.cutScene(path), (moved) => {
    const world = app.tree?.project.title ?? "the world";
    return `Cut ${moved.name} to ${world}'s scratchpad. It keeps its properties, so it can go back into a book.`;
  });
}

/**
 * Uses a scrap in the open book, as an unplaced scene: a cut scene goes back as it was, and any other scrap becomes a
 * scene called `name` (or its own name), its text unchanged. It stays open.
 */
export async function useScrap(path: string, name: string | null) {
  if (!app.slug) return;
  const [slug, book] = [app.slug, app.book];
  await relocated(path, () => api.useScrap(path, slug, book, name), (moved) => {
    const title = app.tree?.book?.summary.title ?? "the book";
    return `${moved.name} is a scene in ${title} now, unplaced. Drag it into a chapter on the Board.`;
  });
}

async function relocated(path: string, move: () => Promise<RelocatedNote>, describe: (moved: RelocatedNote) => string) {
  if (!app.slug || !(await settle())) return;
  try {
    const moved = await move();
    app.tree = await api.projectTree(app.slug, app.book);
    if (app.doc?.path === path) {
      setDoc(await api.readNote(moved.path));
      remember(`note:${app.slug}`, moved.path);
    }
    toast(describe(moved));
  } catch (error) {
    toastError(error);
  }
}

// ---- Moving scenes and chapters on the Board ----

/** The message about the latest move, which offers to undo it. */
let moveToast = 0;

/** Saves the open note, then reloads the open project's notes, so the Board shows the contents as they are now. */
export async function refreshTree() {
  await save();
  if (!app.slug) return;
  try {
    app.tree = await api.projectTree(app.slug, app.book);
  } catch (error) {
    toastError(error);
  }
}

/** Moves a scene in the open book's contents: within its chapter, into another, or in or out of the contents. */
export async function moveScene(scene: SceneRef, to: SceneSpot) {
  await moved(
    (slug, book, hash) => api.moveScene(slug, book, hash, scene.path, to),
    () => {
      const chapters = app.tree?.book?.parts.flatMap((part) => part.chapters) ?? [];
      const chapter = chapters.find((c) => c.scenes.some((s) => s.path === scene.path));
      return chapter ? `Moved ${scene.title} to ${chapter.heading}.` : `${scene.title} is unplaced now.`;
    },
  );
}

/** Moves a chapter of the open book, with its scenes. */
export async function moveChapter(chapter: ChapterRef, to: ChapterSpot) {
  await moved(
    (slug, book, hash) => api.moveChapter(slug, book, hash, chapter.index, to),
    () => `Moved ${chapter.heading}.`,
  );
}

/**
 * Runs a move, which rewrites the book note's contents, so edits are saved first. Story Time refuses the move if
 * the book note changed since the Board showed it (through a sync service, say), and the Board then catches up.
 */
async function moved(
  move: (slug: string, book: string | null, hash: string) => Promise<boolean>,
  describe: () => string,
) {
  const tree = app.tree;
  if (!app.slug || !tree?.book || !(await settle())) return;
  const [slug, book] = [app.slug, app.book];
  try {
    const done = await move(slug, book, tree.book.hash);
    await contentsChanged(tree.book.note.path);
    if (done) showMoveToast(describe(), true);
  } catch (error) {
    toastError(error);
    await refreshTree();
  }
}

/**
 * Deletes a chapter of the open book. Its scenes stay in the book, unplaced, and Undo puts the chapter back as it was.
 * With `withScenes` they go to the system trash too, which Story Time can't undo.
 */
export async function deleteChapter(chapter: ChapterRef, withScenes: boolean) {
  const tree = app.tree;
  if (!app.slug || !tree?.book || !(await settle())) return;
  try {
    const deleted = await api.deleteChapter(app.slug, app.book, tree.book.hash, chapter.index, withScenes);
    await contentsChanged(tree.book.note.path);
    const trashed = deleted.trashed.length;
    const message = trashed
      ? `Deleted ${deleted.heading} and moved ${plural(trashed, "scene")} to the system trash.`
      : chapter.scenes.length
        ? `Deleted ${deleted.heading}. Its scenes are unplaced now.`
        : `Deleted ${deleted.heading}.`;
    showMoveToast(message, deleted.undoable);
  } catch (error) {
    toastError(error);
    await refreshTree();
  }
}

/**
 * Undoes the open book's latest move on the Board, putting its contents back as they were before it. Each book's
 * moves are kept on this computer, in Story Time's data folder, so they can be undone after switching books or
 * reopening the app. Story Time refuses if the book note has changed since it last left it, and then forgets them.
 */
export async function undoMove() {
  const tree = app.tree;
  if (!app.slug || !tree?.book || !(await settle())) return;
  try {
    const what = await api.undoMove(app.slug, app.book);
    if (what === null) {
      showMoveToast("There's no move to undo in this book.", false);
      return;
    }
    await contentsChanged(tree.book.note.path);
    showMoveToast(`Put ${what} back.`, false);
  } catch (error) {
    dismiss(moveToast);
    toastError(error);
    await refreshTree();
  }
}

/** After the book note's contents were rewritten: shows them, and reloads the note if it is open. */
async function contentsChanged(bookNote: string) {
  if (!app.slug) return;
  app.tree = await api.projectTree(app.slug, app.book);
  if (app.doc?.path === bookNote && !hasPending()) setDoc(await api.readNote(bookNote));
}

/** One message about moves at a time: each replaces the last, so its Undo is always for the latest move. */
function showMoveToast(message: string, undoable: boolean) {
  dismiss(moveToast);
  moveToast = toast(message, undoable ? { label: "Undo", run: () => void undoMove() } : undefined);
}

// ---- Editing and saving ----

/** Called by the editor on every change. */
export function edited(text: string) {
  body = text;
  bodyDirty = true;
  if (app.saveState !== "conflict") app.saveState = "unsaved";
  scheduleSave(SAVE_DELAY);
  const path = app.doc?.path;
  clearTimeout(countTimer);
  countTimer = setTimeout(async () => {
    const words = await api.countWords(body).catch(() => app.docWords);
    if (app.doc?.path === path) app.docWords = words;
  }, COUNT_DELAY);
}

export function setProperty(key: string, value: PropertyValue) {
  if (!app.doc) return;
  app.doc.properties[key] = value;
  pendingProperties[key] = value;
  if (app.saveState !== "conflict") app.saveState = "unsaved";
  scheduleSave(PROPERTY_DELAY);
}

function scheduleSave(delay: number) {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(() => void save(), delay);
}

/** Saves pending changes now. Saves run one after another, never in parallel. */
export function save(force = false): Promise<void> {
  clearTimeout(saveTimer);
  saveQueue = saveQueue.then(() => saveOnce(force));
  return saveQueue;
}

async function saveOnce(force: boolean) {
  const doc = app.doc;
  if (!doc || !hasPending()) return;
  if (app.saveState === "conflict" && !force) return;
  const sentBody = bodyDirty ? body : undefined;
  const sentProperties = Object.keys(pendingProperties).length ? { ...pendingProperties } : undefined;
  bodyDirty = false;
  pendingProperties = {};
  app.saveState = "saving";
  const restore = () => {
    if (sentBody !== undefined) bodyDirty = true;
    if (sentProperties) pendingProperties = { ...sentProperties, ...pendingProperties };
  };
  try {
    const result = await api.saveNote({
      path: doc.path,
      body: sentBody,
      properties: sentProperties,
      baseHash: doc.hash,
      force,
    });
    if (result.conflict) {
      restore();
      app.saveState = "conflict";
      return;
    }
    doc.hash = result.hash;
    if (sentBody !== undefined) doc.body = sentBody;
    if (!bodyDirty) app.docWords = result.words;
    app.saveState = hasPending() ? "unsaved" : "saved";
    if (hasPending()) scheduleSave(SAVE_DELAY);
    scheduleRefresh();
  } catch (error) {
    restore();
    app.saveState = "error";
    toastError(error);
  }
}

/** Saves, and reports whether it is safe to move on (no conflict or failed save). */
async function settle(): Promise<boolean> {
  await save();
  if (app.saveState === "conflict") {
    toast("Resolve the conflict on this note first.", undefined, "error");
    return false;
  }
  if (app.saveState === "error") {
    toast("This note couldn't be saved. Try again with Ctrl+S.", undefined, "error");
    return false;
  }
  return true;
}

/** Resolves a conflict by writing this version over the one on disk. */
export async function keepMine() {
  await save(true);
}

/** Resolves a conflict by loading the version on disk, discarding unsaved changes here. */
export async function takeTheirs() {
  if (!app.doc) return;
  try {
    setDoc(await api.readNote(app.doc.path));
    scheduleRefresh();
  } catch (error) {
    toastError(error);
  }
}

/** When the window regains focus, pick up edits made in Obsidian or by a sync service. */
async function reloadIfChangedElsewhere() {
  const doc = app.doc;
  if (doc && !hasPending() && app.saveState === "saved") {
    try {
      const fresh = await api.readNote(doc.path);
      if (fresh.hash !== doc.hash && app.doc?.path === doc.path && !hasPending()) {
        setDoc(fresh);
        toast("Reloaded this note: it changed outside Story Time.");
      }
    } catch {
      // Moved or deleted elsewhere; leave what is on screen.
    }
  }
  scheduleRefresh();
}

function scheduleRefresh() {
  scheduleHistory();
  clearTimeout(refreshTimer);
  refreshTimer = setTimeout(async () => {
    try {
      if (app.slug) app.tree = await api.projectTree(app.slug, app.book);
      await loadProjects();
      await refreshToday();
    } catch {
      // A failed refresh only leaves counts slightly stale.
    }
  }, REFRESH_DELAY);
}

async function refreshToday() {
  app.today = await api.writingToday();
}

/** Fills in the writing log from the bookshelf's git history; the counts shown follow. */
export async function fillInFromGit() {
  try {
    const filled = await api.fillInFromGit();
    await refreshToday();
    if (filled.days === 0) toast("The git history has no commits of this bookshelf to read.");
    else if (filled.changed === 0) toast("The writing log already has everything in the git history.");
    else toast(`Filled in the writing log from git: ${plural(filled.changed, "day")} changed.`);
  } catch (error) {
    toastError(error);
  }
}

// ---- Export, focus, keys, messages ----

export async function compile(format: string) {
  if (!app.slug || !(await settle())) return;
  try {
    const result = await api.compileBook(app.slug, app.book, format);
    const skipped = result.skipped.length ? ` Left out ${plural(result.skipped.length, "empty scene")}.` : "";
    const size = `${plural(result.chapters, "chapter")}, ${plural(result.scenes, "scene")}, ${formatNumber(result.words)} words`;
    toast(`Exported ${size}.${skipped}`, {
      label: "Show file",
      run: () => void revealItemInDir(result.path),
    });
  } catch (error) {
    toastError(error);
  }
}

export async function toggleFocus(on = !app.focus) {
  app.focus = on;
  if (on) app.view = "write";
  try {
    await getCurrentWindow().setFullscreen(on);
  } catch {
    // Full screen is a nicety; focus mode works without it.
  }
}

function onKey(event: KeyboardEvent) {
  const mod = event.ctrlKey || event.metaKey;
  if (mod && event.key.toLowerCase() === "s") {
    event.preventDefault();
    void save();
  } else if (app.importing) {
    // The rest are for what's behind the window.
    return;
  } else if (mod && event.shiftKey && event.key.toLowerCase() === "f") {
    event.preventDefault();
    openSearch();
  } else if (app.search.open) {
    // The rest are for what's behind the search window.
    return;
  } else if (event.key === "F11") {
    event.preventDefault();
    void toggleFocus();
  } else if (event.key === "Escape" && app.focus && !document.querySelector(".cm-panel")) {
    void toggleFocus(false);
  } else if (mod && !event.shiftKey && event.key.toLowerCase() === "z" && app.view === "board" && !isTextField(event.target)) {
    event.preventDefault();
    void undoMove();
  } else if (mod && event.key === ",") {
    event.preventDefault();
    app.view = "settings";
  } else if (mod && !event.shiftKey && /^[1-9]$/.test(event.key) && Number(event.key) <= VIEWS.length) {
    const view = VIEWS[Number(event.key) - 1];
    if (!view.needsProject || app.slug) {
      event.preventDefault();
      app.view = view.key;
    }
  }
}

function isTextField(target: EventTarget | null) {
  return target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement || (target instanceof HTMLElement && target.isContentEditable);
}

let nextToast = 1;

export function toast(message: string, action?: Toast["action"], tone: Toast["tone"] = "info"): number {
  const id = nextToast++;
  app.toasts.push({ id, message, tone, action });
  setTimeout(() => dismiss(id), action || tone === "error" ? 10000 : 5000);
  return id;
}

export function toastError(error: unknown) {
  toast(error instanceof Error ? error.message : String(error), undefined, "error");
}

export function dismiss(id: number) {
  app.toasts = app.toasts.filter((t) => t.id !== id);
}

// Small per-folder memory: the last project, the last note in each project, and what's folded in each book's sidebar.
const storageKey = (key: string) => `story-time:${app.vault?.path}:${key}`;
export const remembered = (key: string) => localStorage.getItem(storageKey(key));
export const remember = (key: string, value: string) => localStorage.setItem(storageKey(key), value);
