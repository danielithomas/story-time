// Development-only helpers for checking screens without clicking through them. Loaded by
// init() only when running `npm run tauri dev`; release builds never include this file.
//
//   VITE_START_VIEW=board npm run tauri dev         open straight into a view (or settings, focus, new-project, new-book)
//   VITE_SNAPSHOT_DIR=/tmp/shots npm run tauri dev  save a PNG of every screen, typing a test
//                                                   sentence into the open note along the way, and
//                                                   moving a scene on the Board and back
//   VITE_SNAPSHOT_WORD=/tmp/draft.docx              with it, bring in this Word document on the way
//   VITE_THEME=light npm run tauri dev              use the light palette whatever the system says

import { invoke } from "@tauri-apps/api/core";
import { EditorView } from "@codemirror/view";
import {
  app,
  bookScenes,
  closeCompare,
  compareVersions,
  openNewBook,
  openNewProject,
  openNote,
  openInProject,
  openSearch,
  openWord,
  toggleFocus,
  VIEWS,
  type View,
} from "./store.svelte";

const wait = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms));

export async function run() {
  const env = import.meta.env;
  if (env.VITE_THEME) document.documentElement.dataset.theme = env.VITE_THEME;
  if (env.VITE_SNAPSHOT_DIR && (!app.vault || app.vault.needsUpgrade)) {
    await welcomeTour(env.VITE_SNAPSHOT_DIR);
    return;
  }
  if (!app.vault || app.vault.needsUpgrade) return;
  if (env.VITE_SNAPSHOT_DIR) await snapshotTour(env.VITE_SNAPSHOT_DIR);
  else if (env.VITE_START_VIEW) await startView(env.VITE_START_VIEW);
}

/** The screens before a bookshelf opens: welcome, starting one, and asking before setting one up. */
async function welcomeTour(dir: string) {
  const shot = async (name: string) => {
    await wait(800);
    await invoke("dev_snapshot", { path: `${dir}/${name}.png` });
  };
  await wait(700);
  if (app.vault) return shot("upgrade");
  await shot("welcome");
  app.starting = true;
  await shot("start");
  document.querySelector<HTMLDetailsElement>(".welcome details")?.setAttribute("open", "");
  const address = document.querySelector<HTMLInputElement>(".welcome details input");
  if (address) {
    address.value = "https://github.com/writer/stories.git";
    address.dispatchEvent(new Event("input", { bubbles: true }));
  }
  await shot("start-git");
  app.starting = false;
  app.opening = true;
  await shot("open");
  app.opening = false;
  app.pendingFolder = { path: "/home/writer/Documents", name: "Documents", state: "occupied", adds: [".story-time/", "templates/"] };
  await shot("set-up");
  app.pendingFolder = null;
}

async function startView(start: string) {
  if (start === "focus") await toggleFocus(true);
  else if (start === "new-project") openNewProject();
  else if (start === "new-book") openNewBook();
  else if (start === "settings") app.view = "settings";
  else if (VIEWS.some((view) => view.key === start)) app.view = start as View;
}

/** Types at the end of the open note through CodeMirror, exercising the same path as a keyboard. */
function type(text: string) {
  const dom = document.querySelector<HTMLElement>(".cm-editor");
  const view = dom && EditorView.findFromDOM(dom);
  view?.dispatch({ changes: { from: view.state.doc.length, insert: text } });
}

/** Presses on `from` and drags to `to`'s left half (or top half), leaving the pointer held there, as a mouse would. */
function drag(from: Element | null, to: Element | null) {
  if (!from || !to) return;
  const start = from.getBoundingClientRect();
  const end = to.getBoundingClientRect();
  const [x, y] = [start.left + 30, start.top + 12];
  const [toX, toY] = [end.left + end.width / 4, end.top + Math.min(end.height / 4, 40)];
  from.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0, clientX: x, clientY: y }));
  for (const t of [0.1, 0.5, 1]) {
    window.dispatchEvent(new PointerEvent("pointermove", { clientX: x + (toX - x) * t, clientY: y + (toY - y) * t }));
  }
}

/** Clicks one of a group of buttons, counting from the end if `index` is negative. */
const choose = (group: string, index: number) =>
  [...document.querySelectorAll<HTMLElement>(`[aria-label="${group}"] button`)].at(index)?.click();

/** Clicks as a mouse would, with the press that closes an open menu elsewhere. */
function click(target: HTMLElement | null) {
  target?.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, button: 0 }));
  target?.click();
}

const press = (type: string, init: KeyboardEventInit) => window.dispatchEvent(new KeyboardEvent(type, { bubbles: true, ...init }));

async function snapshotTour(dir: string) {
  const scenes = bookScenes(app.tree);
  const unplaced = app.tree?.book?.unplaced[0];
  const scrap = app.tree?.scratchpad[0] ?? app.tree?.vaultScratchpad[0];
  const research = app.tree?.research[0] ?? app.tree?.vaultResearch[0];
  const shots: [string, () => unknown][] = [
    ["write", () => (app.view = "write")],
    ["scene", () => scenes[0] && openNote(scenes[0].path)],
    ["typed", () => type("\n\nSnapshot tour sentence with eight words in it.\n")],
    // The scene as it was before that sentence, from the backup made as the app opened.
    ["versions", () => document.querySelector<HTMLElement>(".inspector details summary")?.click()],
    ["earlier", () => document.querySelector<HTMLElement>(".inspector details li button")?.click()],
    [
      "unplaced",
      () => {
        closeCompare();
        return unplaced && openNote(unplaced.path);
      },
    ],
    [
      "scrap",
      async () => {
        if (scrap) await openNote(scrap.path);
        document.querySelector(".binder")?.scrollTo(0, 1e6);
      },
    ],
    ["research", () => research && openNote(research.path)],
    ["conflict", () => (app.saveState = "conflict")],
    [
      "board",
      () => {
        app.saveState = "saved";
        app.view = "board";
      },
    ],
    [
      "board-drag",
      () => {
        const cards = document.querySelectorAll("[data-chapter] [data-scene]");
        drag(cards[1], cards[0]);
      },
    ],
    ["board-moved", () => window.dispatchEvent(new PointerEvent("pointerup"))],
    ["board-undone", () => press("keydown", { key: "z", ctrlKey: true })],
    [
      "board-chapter-drag",
      () => {
        const headings = document.querySelectorAll("[data-chapter] h2");
        drag(headings[headings.length - 1], document.querySelector("[data-chapter]"));
      },
    ],
    [
      "timeline",
      () => {
        press("keydown", { key: "Escape" });
        app.view = "timeline";
      },
    ],
    ["timeline-undated", () => document.querySelector(".view")?.scrollTo(0, 1e6)],
    [
      "timeline-world",
      () => {
        document.querySelector(".view")?.scrollTo(0, 0);
        app.wholeWorld = true;
      },
    ],
    ["timeline-zoomed", () => choose("Zoom", -1)],
    ["timeline-lanes", () => choose("Lanes", 1)],
    ["progress", () => (app.view = "progress")],
    ["check", () => (app.view = "check")],
    [
      "check-ignored",
      async () => {
        document.querySelector<HTMLElement>(".view [title*='mention this again']")?.click();
        await wait(800);
        document.querySelector(".ignored")?.setAttribute("open", "");
        document.querySelector(".ignored")?.scrollIntoView();
      },
    ],
    ["ideas", () => (app.view = "ideas")],
    [
      "search",
      () => {
        openSearch();
        app.search.query = "contents";
      },
    ],
    // The first line found in a note, which the editor goes to and marks.
    ["search-found", () => document.querySelector<HTMLElement>("[aria-label='Search'] .line")?.click()],
    ["folded", () => click(document.querySelector(".binder .all"))],
    [
      "new-menu",
      () => {
        click(document.querySelector(".binder .all"));
        click(document.querySelector(".top .left summary"));
      },
    ],
    // Which closes the other menu.
    ["export", () => click(document.querySelector(".top .right summary"))],
    ["exported", () => document.querySelector<HTMLElement>(".top .right .menu-items button")?.click()],
    // Bringing in a Word document, given one: how it splits, then the book made from it.
    ["import", () => import.meta.env.VITE_SNAPSHOT_WORD && openWord(import.meta.env.VITE_SNAPSHOT_WORD)],
    ["imported", () => document.querySelector<HTMLElement>("[aria-labelledby='import-title'] .primary")?.click()],
    ["settings", () => (app.view = "settings")],
    [
      "missing",
      async () => {
        const find = document.querySelector<HTMLElement>("#find-missing");
        find?.click();
        await wait(600);
        find?.scrollIntoView();
      },
    ],
    ["new-project", () => openNewProject()],
    [
      "new-book",
      () => {
        app.newProject = null;
        openNewBook();
      },
    ],
    [
      "focus",
      () => {
        app.newProject = null;
        return toggleFocus(true);
      },
    ],
  ];
  await wait(1500);
  // On a bookshelf with a note that has two versions, how the writer chooses between them.
  const waiting = app.sync.waiting.at(-1);
  if (waiting) shots.unshift(["two-versions", () => openInProject(waiting.path)], ["compare", () => compareVersions()]);
  for (const [name, show] of shots) {
    await show();
    await wait(name === "typed" ? 3500 : 1500);
    await invoke("dev_snapshot", { path: `${dir}/${name}.png` });
    await wait(700);
  }
  await toggleFocus(false);
  await wait(2500);
  await invoke("dev_snapshot", { path: `${dir}/done.png` });
}
