// What's folded in the sidebar, remembered for each book on this computer. It says nothing about the writing, so it's
// never kept on the bookshelf.

import { app, bookScenes, remember, remembered } from "./store.svelte";
import type { ChapterRef, NoteRef, PartRef } from "./types";

/** The keys folded in each book looked at so far, by where they're remembered. */
const books = $state<Record<string, string[]>>({});

const place = () => `folded:${app.slug}/${app.book ?? ""}`;
const folded = $derived(new Set(books[place()] ?? stored(place())));

function stored(key: string): string[] {
  try {
    const keys: unknown = JSON.parse(remembered(key) ?? "[]");
    return Array.isArray(keys) ? keys.filter((k) => typeof k === "string") : [];
  } catch {
    return [];
  }
}

const sceneKey = (scene: NoteRef) => `scene:${scene.path.split(/[\\/]/).at(-1)}`;

export type Area =
  | "book"
  | "contents"
  | "unplaced"
  | "bible"
  | "character"
  | "location"
  | "world"
  | "research"
  | "scratchpad"
  | "general-research"
  | "general-scratchpad";

export const areaKeys = (area: Area) => [`area:${area}`];
export const partKeys = (part: PartRef) => [`part:${part.title}`];

/**
 * A chapter has no name of its own to go by: untitled ones are numbered, and moving one renumbers the rest. So it's
 * folded when every scene in it is. It stays folded wherever it moves, and opens when a scene joins it.
 */
export const chapterKeys = (chapter: ChapterRef) =>
  chapter.scenes.length ? chapter.scenes.map(sceneKey) : [`chapter:${chapter.heading}`];

export const isFolded = (keys: string[]) => keys.every((key) => folded.has(key));

export function setFolded(keys: string[], fold: boolean) {
  const next = new Set(folded);
  for (const key of keys) {
    if (fold) next.add(key);
    else next.delete(key);
  }
  // Scenes that have gone, or been renamed, needn't be remembered.
  const scenes = new Set(bookScenes(app.tree).map(sceneKey));
  const keep = [...next].filter((key) => !key.startsWith("scene:") || scenes.has(key));
  books[place()] = keep;
  remember(place(), JSON.stringify(keep));
}

/** Unfolds whatever a note is folded away in, so opening it from anywhere shows where it is. */
export function reveal(path: string) {
  const tree = app.tree;
  if (!tree) return;
  const has = (notes: (NoteRef | null | undefined)[]) => notes.some((note) => note?.path === path);
  const areas: [Area, (NoteRef | null | undefined)[]][] = [
    ["book", [tree.book?.note, tree.book?.flowNote]],
    ["unplaced", tree.book?.unplaced ?? []],
    ["bible", [tree.projectNote, tree.timeline]],
    ["character", tree.characters],
    ["location", tree.locations],
    ["world", tree.world],
    ["research", tree.research],
    ["scratchpad", tree.scratchpad],
    ["general-research", tree.vaultResearch],
    ["general-scratchpad", tree.vaultScratchpad],
  ];
  const keys = areas.filter(([, notes]) => has(notes)).flatMap(([area]) => areaKeys(area));
  for (const part of tree.book?.parts ?? []) {
    for (const chapter of part.chapters) {
      if (has(chapter.scenes)) keys.push(...areaKeys("contents"), ...partKeys(part), ...chapterKeys(chapter));
    }
  }
  if (keys.some((key) => folded.has(key))) setFolded(keys, false);
}
