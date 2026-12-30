// Shapes returned by the Rust commands in src-tauri/src/commands.rs.

export interface VaultInfo {
  path: string;
  name: string;
  dailyGoal: number;
  /** Laid out as story-time 0.1 did it: it must be upgraded before it opens. */
  needsUpgrade: boolean;
  /** In a git repository, so its writing log can be filled in from its history. */
  inGit: boolean;
  /** Keeps a history, which the app records a few minutes after writing stops. */
  keepHistory: boolean;
  /** Where it syncs with other computers, if it does. */
  syncAddress: string | null;
}

/** What filling in the writing log from git history did. */
export interface BackfillInfo {
  /** Days of git history read. */
  days: number;
  /** Days whose words written changed. */
  changed: number;
}

/** What the Settings screen shows: the bookshelf's own settings, and this computer's for backups. */
export interface SettingsInfo {
  dailyGoal: number;
  author: string;
  /** Lines under the author's name on a Word manuscript's first page. */
  contact: string[];
  /** "a4", "letter", or "" to follow the language. */
  paper: string;
  spelling: string[];
  backup: boolean;
  /** Where this bookshelf's copies go. */
  backupFolder: string;
  /** The writer chose that folder, rather than Story Time's data folder. */
  chosenBackupFolder: boolean;
  /** The newest copy, if there is one. */
  lastBackup: string | null;
  keepHistory: boolean;
  /** The last change recorded in the bookshelf's history, if it has one. */
  lastRecorded: Recorded | null;
  /** The cloud storage service whose folder holds the bookshelf, such as OneDrive. */
  syncedFolder: string | null;
  /** Where the bookshelf syncs with other computers, if it does. */
  syncAddress: string | null;
  /** False when the bookshelf is part of a larger git repository, which the writer syncs. */
  canSync: boolean;
}

/** What a sync brought in. */
export interface SyncedInfo {
  /** Files another computer's changes rewrote, added or removed. */
  changed: string[];
  /** Notes changed here and on another computer: this computer's version was kept. */
  kept: string[];
}

/** A note changed here and on another computer, waiting for the writer to choose a version. */
/** A note with two versions. One with several copies is listed once for each. */
export interface WaitingNote {
  path: string;
  title: string;
  /** Where the other version is, if cloud storage kept it in a second copy; else it's in the history. */
  copy: string | null;
  /** The cloud storage service, if its folder's name says which it is. */
  service: string | null;
}

/** Which version of a note one is: the backup that has it, and where the note was then. */
export interface Earlier {
  /** As YYYY-MM-DD. */
  day: string;
  place: string;
}

/** A note as one of the daily backups has it. */
export interface NoteVersion extends Earlier {
  /** When the note had last been changed, as YYYY-MM-DDTHH:MM:SS. */
  changed: string;
  words: number;
}

/** A note the daily backups have that isn't on the bookshelf any more. */
export interface MissingNote {
  title: string;
  version: NoteVersion;
}

/** Two versions of a note compared: this one ("here") and another computer's, or an earlier one. */
export interface Compared {
  /** Identifies this computer's version as it was compared. */
  hash: string;
  /** Identifies the other version, which cloud storage or a new backup may still change. */
  otherHash: string;
  properties: PropertyDifference[];
  parts: ComparedPart[];
}

export interface PropertyDifference {
  key: string;
  /** `null` where the property isn't set. */
  here: PropertyValue | null;
  other: PropertyValue | null;
}

/** A stretch of the body that reads the same in both versions, or sentences that differ. */
export type ComparedPart =
  | { kind: "same"; text: string }
  | { kind: "different"; here: ComparedPiece[]; other: ComparedPiece[] };

export interface ComparedPiece {
  text: string;
  /** These words differ from the other version's. */
  differs: boolean;
}

/** What to keep at a difference: this computer's sentences, the other's, or both, this one's first. */
export type Pick = "here" | "other" | "both";

export interface Recorded {
  /** When, as YYYY-MM-DDTHH:MM:SS. */
  at: string;
  /** What changed: "Arrival, The Landing and 2 other notes". */
  message: string;
}

/** A folder the writer picked, before it opens. */
export interface FolderInfo {
  path: string;
  name: string;
  /** "occupied" when it holds other things, so the writer is asked before it's set up. */
  state: "bookshelf" | "empty" | "occupied";
  /** What setting up an occupied folder adds to it. */
  adds: string[];
}

/** Somewhere a bookshelf is, or could go. */
export interface ShelfPlace {
  /** The cloud storage service that keeps it online, such as OneDrive. */
  service: string | null;
  folder: string;
  /** The folder as the writer would recognise it: `~/Documents/Story-Time`. */
  shown: string;
  /** The folder's own name. */
  name: string;
}

export interface StartingPlaces {
  /** Where a new bookshelf can go, the suggested place first. The last is only on this computer. */
  places: ShelfPlace[];
  /** The bookshelves already on this computer, other than the one that's open. */
  bookshelves: ShelfPlace[];
}

/** How starting a bookshelf went. */
export interface StartedInfo {
  vault: VaultInfo;
  /** The first book, if the writer said what they're writing. */
  book: CreatedBook | null;
  /** The git repository already held a bookshelf, which was copied here. */
  copied: boolean;
  /** What couldn't be done, in sentences. */
  problems: string[];
}

export interface Choice {
  key: string;
  label: string;
  detail: string;
}

export interface Choices {
  forms: Choice[];
  structures: Choice[];
  formats: Choice[];
  sceneStatuses: string[];
  bookStatuses: string[];
}

/** A project: a world and the books set in it. */
export interface ProjectSummary {
  slug: string;
  title: string;
  genre: string[];
  books: BookSummary[];
}

export interface BookSummary {
  slug: string;
  title: string;
  status: string | null;
  form: string | null;
  formLabel: string | null;
  target: number | null;
  deadline: string | null;
  /** Words in all the book's scenes, placed or not. */
  words: number;
  scenes: number;
  chapters: number;
  unplaced: number;
}

export interface CreatedBook {
  project: string;
  book: string;
  title: string;
  /** The book's first scene: empty and ready to write in, unless it was brought in. */
  scene: string;
}

/** What the writer has changed about how a Word document splits. Lines go by their place in it. */
export interface ImportChoices {
  /** Roles, by kind of line and by single line. */
  kinds: Record<string, ImportRole>;
  lines: Record<number, ImportRole>;
  titles: Record<number, string>;
  names: Record<number, string>;
  /** Scenes to leave out. */
  leave: number[];
  noTitlePage: boolean;
}

/** What a dividing line does. `text` is nothing: it stays in the scene it's in. */
export type ImportRole = "part" | "chapter" | "scene" | "text";

/** How a Word document would split into a book. */
export interface ImportPlan {
  file: string;
  title: string;
  form: string;
  words: number;
  scenes: number;
  kinds: ImportKind[];
  /** What stands before the first chapter, which becomes a scene outside the contents. */
  titlePage: ImportScene | null;
  parts: ImportPart[];
  /** What didn't come across as it was, a sentence for each. */
  notes: string[];
  /** The document as it was when read. */
  hash: string;
}

/** A kind of line that divides the document, or could. */
export interface ImportKind {
  key: string;
  label: string;
  role: ImportRole;
  roles: ImportRole[];
  count: number;
  examples: string[];
}

/** The line a part, chapter or scene starts at. */
export interface ImportLine {
  at: number;
  roles: ImportRole[];
}

export interface ImportPart {
  start: ImportLine | null;
  title: string | null;
  chapters: ImportChapter[];
}

export interface ImportChapter {
  start: ImportLine | null;
  /** `null` for one that goes by its number. */
  title: string | null;
  number: number | null;
  scenes: ImportScene[];
}

export interface ImportScene {
  /** Where its text starts, which is what it goes by. */
  at: number;
  /** The line that divides it from the scene before. */
  start: ImportLine | null;
  name: string;
  opening: string;
  words: number;
  wanted: boolean;
}

export interface NoteRef {
  path: string;
  name: string;
  title: string;
}

export interface AddedNote extends NoteRef {
  sameName: string | null;
}

/** What deleting a book did: its title, and how many of its scenes moved to its world's scratchpad. */
export interface DeletedBook {
  title: string;
  kept: number;
}

/** What deleting a chapter did: its heading, the scenes that went to the trash with it, and whether it can be undone. */
export interface DeletedChapter {
  heading: string;
  trashed: string[];
  undoable: boolean;
}

/** Links to a note from other notes, which deleting it would leave leading nowhere. */
export interface NoteLinks {
  links: number;
  notes: number;
}

/** Where a cut or put-back scene is now, and how many links were rewritten in how many notes. */
export interface RelocatedNote {
  path: string;
  name: string;
  links: number;
  notes: number;
}

/** What a rename did: where the note is now, its name, and how many links changed in how many notes. */
export interface RenamedNote {
  path: string;
  name: string;
  links: number;
  notes: number;
  sameName: string | null;
  /** What the note is ("project" and "book" move a folder), and its world and book before and now. */
  kind: NoteKind;
  oldProject: string | null;
  oldBook: string | null;
  project: string | null;
  book: string | null;
  /** Where the open note is now, if it moved with the rename. */
  openNow: string | null;
}

export interface SceneRef extends NoteRef {
  status: string | null;
  pov: string | null;
  location: string | null;
  when: string | null;
  synopsis: string | null;
  words: number;
}

export interface ChapterRef {
  /** Its position in the book, counting from 0 across parts. */
  index: number;
  /** Its title, or "Chapter 3". */
  heading: string;
  title: string | null;
  scenes: SceneRef[];
  words: number;
}

export interface PartRef {
  title: string | null;
  chapters: ChapterRef[];
}

/** A note in a scratchpad. Its title is its name, or the first words of its text. */
export interface ScrapRef extends NoteRef {
  created: string | null;
  words: number;
}

/** A project's notes, with one of its books open, and the vault's scratchpad and research. */
export interface ProjectTree {
  project: ProjectSummary;
  projectNote: NoteRef;
  book: BookTree | null;
  characters: NoteRef[];
  locations: NoteRef[];
  world: NoteRef[];
  timeline: NoteRef | null;
  research: NoteRef[];
  scratchpad: ScrapRef[];
  vaultResearch: NoteRef[];
  vaultScratchpad: ScrapRef[];
}

/** A book's notes, with its scenes as its contents list them. */
export interface BookTree {
  summary: BookSummary;
  note: NoteRef;
  /** The book note's content hash, sent back with moves so they act on the contents as shown. */
  hash: string;
  flowNote: NoteRef | null;
  hasParts: boolean;
  parts: PartRef[];
  unplaced: SceneRef[];
}

export type PropertyValue = string | string[];

export type NoteKind =
  | "project"
  | "book"
  | "flow"
  | "scene"
  | "character"
  | "location"
  | "world"
  | "timeline"
  | "research"
  | "scrap"
  | "note";

export interface NoteDoc {
  path: string;
  name: string;
  kind: NoteKind;
  project: string | null;
  book: string | null;
  title: string;
  body: string;
  properties: Record<string, PropertyValue>;
  hash: string;
  words: number;
}

export interface SaveResult {
  conflict: boolean;
  hash: string;
  words: number;
}

export interface TodayInfo {
  words: number;
  goal: number;
  streak: number;
}

export interface BookProgress {
  book: BookSummary;
  /** Words in the placed scenes: the manuscript. */
  placedWords: number;
  worldTitle: string;
  genre: string[];
  lengthLabel: string | null;
  lengthRange: string | null;
  pages: number;
  readingMinutes: number;
  daysLeft: number | null;
  wordsPerDay: number | null;
  today: number;
  goal: number;
  statuses: { status: string; scenes: number; words: number }[];
  characters: number;
  locations: number;
  world: number;
  history: { date: string; words: number }[];
}

/** One of Check's suggestions, by what it's about: what `ignoreSuggestions` takes. */
export interface Suggestion {
  kind: string;
  about: string[];
}

/** A scene Check points at, by its full path and name. */
export interface CheckedScene {
  path: string;
  title: string;
  ignore: Suggestion;
}

/** Scenes whose times seem to disagree with each other, or with a character's birth or death. */
export interface TimeConflict {
  kind: "two-places" | "before-birth" | "after-death";
  character: string;
  /** The character's note. */
  note: string;
  /** The two scenes, or the one. */
  scenes: { path: string; title: string; at: string; location: string | null }[];
  /** When the character is born or dies. */
  turn: string | null;
  ignore: Suggestion;
}

/** Everything here but `copies` and `unreadable` is a suggestion the writer can ignore. */
export interface CheckReport {
  /** Notes with a second copy that cloud storage kept: the note's full path, and the copy's on the bookshelf. */
  copies: { note: string; title: string; copy: string }[];
  conflicts: TimeConflict[];
  undocumented: { name: string; sources: string[]; ignore: Suggestion }[];
  ambiguousLinks: { name: string; sources: string[]; ignore: Suggestion }[];
  aliasLinks: { name: string; sources: string[]; ignore: Suggestion }[];
  brokenEntries: { name: string; sources: string[]; ignore: Suggestion }[];
  repeated: CheckedScene[];
  notOnPage: { kind: string; name: string; ignore: Suggestion }[];
  /** Words in the scenes a typo or a capital away from a world-bible name, with the note it belongs to. */
  nearMisses: {
    word: string;
    term: string;
    note: string;
    name: string;
    caseOnly: boolean;
    scenes: string[];
    ignore: Suggestion;
  }[];
  /** Each with the note's full path when Story Time can rename it. */
  misnamed: { path: string; to: string; note: string | null; ignore: Suggestion }[];
  drifted: { path: string; to: string; note: string | null; ignore: Suggestion }[];
  withoutStatus: CheckedScene[];
  withoutSynopsis: CheckedScene[];
  emptyScenes: CheckedScene[];
  unreadable: { path: string; error: string }[];
  /** What the lists above leave out, because the writer said to ignore it. */
  ignored: { what: string; ignore: Suggestion }[];
}

/** The notes that have every word searched for, best first; only the first hundred are given. */
export interface SearchResults {
  total: number;
  notes: SearchResult[];
}

export interface SearchResult {
  path: string;
  name: string;
  /** As a `NoteDoc`'s, or `ideas` for the ideas file. */
  kind: string;
  /** The titles of the world and book it belongs to. */
  project: string | null;
  book: string | null;
  matches: number;
  excerpts: SearchExcerpt[];
}

/** A line with the words in it, in pieces. */
export interface SearchExcerpt {
  pieces: { text: string; found: boolean }[];
  /** Where in the note's text the first of them is; `null` in a property. */
  spot: SearchSpot | null;
}

/** A place in a note's text: the line, from 0, and where along it. */
export interface SearchSpot {
  line: number;
  column: number;
  length: number;
}

export interface CompileResult {
  path: string;
  chapters: number;
  scenes: number;
  words: number;
  skipped: string[];
}

export interface Idea {
  section: string;
  name: string;
  text: string;
  project: string | null;
}

/** Kinds of world-bible note that can be added to a project. */
export type BibleKind = "character" | "location" | "world";

/** Where a new scene goes: at the end of a chapter (by index), at the end of the contents as a chapter of its own, or unplaced. */
export type ScenePlace = { chapter: number } | "end" | "unplaced";

/** Where a moved scene goes: just before another scene (by path), or anywhere a new scene can. */
export type SceneSpot = { before: string } | ScenePlace;

/** Where a moved chapter goes: just before or after another chapter (by index), or first in a part (by index). */
export type ChapterSpot = { before: number } | { after: number } | { part: number };

/** One thing on the Timeline view: a scene, or an event from the world's timeline note. */
export interface TimelineItem {
  kind: "event" | "scene";
  /** The scene's name, or what happened. */
  name: string;
  /** The scene, or the timeline note. */
  path: string;
  /** The scene's book (its folder) and that book's title, its point of view and its location. */
  book: string | null;
  bookTitle: string | null;
  pov: string | null;
  location: string | null;
  /** The scene's place in the book's reading order, from 1, and its chapter's heading. */
  told: number | null;
  chapter: string | null;
  /** When it happens, as written, and as Story Time reads it. */
  when: string | null;
  at: string | null;
  approximate: boolean;
  /** The scene happens before the one told just before it. */
  back: boolean;
  /** Why it isn't on the timeline. */
  reason: string | null;
}

/** A book's scenes and its world's events in the order they happen, and what can't be placed. */
export interface TimelineView {
  note: string;
  placed: TimelineItem[];
  undated: TimelineItem[];
}

/** One zoom level of the world's timeline: a column for each time in one of its units. */
export interface TimelineLevel {
  /** The unit, as the writer names it: "Year", "Ship-year". */
  unit: string;
  /** Each column's own part of the time ("Day 12"), and the larger time it's in ("Year 3"). */
  columns: { group: string | null; label: string | null }[];
  /** The column each of `placed` is in. */
  at: number[];
  /** For each of `lives`, their age in each column they're alive in. */
  ages: (string | null)[][];
}

/** A whole world's timeline. `first`, `last`, `born` and `died` are indexes into `placed`. */
export interface WorldTimeline extends TimelineView {
  levels: TimelineLevel[];
  /** The stretch each book's telling covers. */
  bands: { book: string; title: string; first: number; last: number }[];
  /** The characters whose birth is on the timeline. */
  lives: { name: string; path: string; born: number; died: number | null }[];
}
