<script lang="ts">
  import { tick, untrack } from "svelte";
  import { type Area, areaKeys, chapterKeys, isFolded, partKeys, reveal, setFolded } from "../lib/folding.svelte";
  import { formatNumber, plural } from "../lib/format";
  import type { IconName } from "../lib/icons";
  import { addNote, addResearch, addScene, addScrap, app, openNote } from "../lib/store.svelte";
  import type { BibleKind, ChapterRef, NoteRef, ScenePlace, SceneRef, ScrapRef } from "../lib/types";
  import Icon from "./Icon.svelte";

  const bible: { kind: BibleKind; label: string; icon: IconName; notes: () => NoteRef[] }[] = [
    { kind: "character", label: "Characters", icon: "user-round", notes: () => app.tree?.characters ?? [] },
    { kind: "location", label: "Locations", icon: "map", notes: () => app.tree?.locations ?? [] },
    { kind: "world", label: "World notes", icon: "scroll-text", notes: () => app.tree?.world ?? [] },
  ];

  const placeholders: Record<BibleKind, string> = {
    character: "Character's name",
    location: "Place name",
    world: "What it is",
  };

  /** Research and scratchpads: the open world's, then those not tied to any world. */
  const notebooks: {
    inProject: boolean;
    label: string;
    icon: IconName;
    area: Area;
    scratchpad: string;
    scratchpadIcon: IconName;
    scratchpadArea: Area;
    hint: string;
  }[] = [
    {
      inProject: true,
      label: "Research",
      icon: "microscope",
      area: "research",
      scratchpad: "Scratchpad",
      scratchpadIcon: "notebook-pen",
      scratchpadArea: "scratchpad",
      hint: "this world",
    },
    {
      inProject: false,
      label: "General research",
      icon: "flask-conical",
      area: "general-research",
      scratchpad: "General scratchpad",
      scratchpadIcon: "notebook",
      scratchpadArea: "general-scratchpad",
      hint: "no world in particular",
    },
  ];

  /** What is being added, as a key: a world-bible kind, research, or where a new scene goes. */
  let adding = $state<string | null>(null);
  let name = $state("");

  const sceneKey = (place: ScenePlace) => (typeof place === "object" ? `chapter:${place.chapter}` : place);

  /** Asks for a name, unfolding where the new note goes. */
  function start(key: string, within: string[]) {
    setFolded(within, false);
    adding = key;
    name = "";
  }

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const key = adding;
    const value = name.trim();
    adding = null;
    if (!key || !value) return;
    if (key === "end" || key === "unplaced") await addScene(value, key);
    else if (key.startsWith("chapter:")) await addScene(value, { chapter: Number(key.slice(8)) });
    else if (key.startsWith("research:")) await addResearch(key === "research:project", value);
    else await addNote(key as BibleKind, value);
  }

  function cancelOnEscape(event: KeyboardEvent) {
    if (event.key === "Escape") adding = null;
  }

  function focus(node: HTMLInputElement) {
    node.focus();
  }

  const isOpen = (path: string) => app.view === "write" && app.doc?.path === path;

  /** A fold's name stands out when the open note is inside it. */
  const holdsOpen = (notes: (NoteRef | null)[]) => notes.some((note) => note && isOpen(note.path));

  const chapters = $derived(app.tree?.book?.parts.flatMap((part) => part.chapters) ?? []);
  const allFolded = $derived(chapters.every((chapter) => isFolded(chapterKeys(chapter))));
  const chapterCount = (chapter: ChapterRef) => plural(chapter.scenes.length, "scene");

  let binder = $state<HTMLElement>();

  // Opening a note, from here or anywhere else, shows where it is. Folding it away again afterwards is the writer's choice.
  $effect(() => {
    const path = app.doc?.path;
    if (!path) return;
    untrack(() => reveal(path));
    void tick().then(showActive);
  });

  /** Scrolls to the open note if it's out of sight. One in sight stays where it is, under the pointer that clicked it. */
  function showActive() {
    const item = binder?.querySelector(".item.active");
    if (!binder || !item) return;
    const [all, one] = [binder.getBoundingClientRect(), item.getBoundingClientRect()];
    if (one.top < all.top || one.bottom > all.bottom) item.scrollIntoView({ block: "center" });
  }
</script>

{#snippet addForm(key: string, placeholder: string)}
  {#if adding === key}
    <form onsubmit={submit}>
      <input
        bind:value={name}
        {placeholder}
        use:focus
        onkeydown={cancelOnEscape}
        onblur={() => (adding = null)}
      />
    </form>
  {/if}
{/snippet}

{#snippet label(icon: IconName, text: string)}
  <span class="icon"><Icon name={icon} /></span>
  <span class="title">{text}</span>
{/snippet}

{#snippet arrow(folded: boolean)}
  <span class="arrow" class:folded><Icon name="chevron-down" size={12} /></span>
{/snippet}

{#snippet area(id: Area, icon: IconName, text: string, count: string, notes: (NoteRef | null)[])}
  {@const folded = isFolded(areaKeys(id))}
  <button
    class="fold"
    class:here={folded && holdsOpen(notes)}
    aria-expanded={!folded}
    onclick={() => setFolded(areaKeys(id), !folded)}
  >
    {@render arrow(folded)}
    {@render label(icon, text)}
    {#if folded && count}
      <span class="count">{count}</span>
    {/if}
  </button>
{/snippet}

{#snippet scene(scene: SceneRef)}
  <button
    class="item scene"
    class:active={isOpen(scene.path)}
    title={scene.synopsis ?? ""}
    onclick={() => openNote(scene.path)}
  >
    <span class="dot" data-status={scene.status ?? ""}></span>
    <span class="title">{scene.title}</span>
    <span class="count">{formatNumber(scene.words)}</span>
  </button>
{/snippet}

{#snippet scrap(scrap: ScrapRef)}
  <button
    class="item"
    class:active={isOpen(scrap.path)}
    title={scrap.created ? `Kept ${scrap.created}` : ""}
    onclick={() => openNote(scrap.path)}
  >
    <span class="title">{scrap.title}</span>
    <span class="count">{formatNumber(scrap.words)}</span>
  </button>
{/snippet}

<aside class="binder" bind:this={binder}>
  {#if app.tree}
    {@const tree = app.tree}
    {#if tree.book}
      {@const book = tree.book}
      <section class="book">
        <h3>{@render area("book", "book", "Book", "", [book.note, book.flowNote])}</h3>
        {#if !isFolded(areaKeys("book"))}
          <button class="item" class:active={isOpen(book.note.path)} onclick={() => openNote(book.note.path)}>
            {@render label("house", "Overview")}
          </button>
          {#if book.flowNote}
            {@const flow = book.flowNote}
            <button class="item" class:active={isOpen(flow.path)} onclick={() => openNote(flow.path)}>
              {@render label("route", "Story flow")}
            </button>
          {/if}
        {/if}
      </section>

      <section class="book">
        <h3>
          {@render area("contents", "list-ordered", "Contents", plural(chapters.length, "chapter"), chapters.flatMap((c) => c.scenes))}
          {#if chapters.length && !isFolded(areaKeys("contents"))}
            {@const what = allFolded ? "Unfold every chapter" : "Fold every chapter"}
            <button
              class="add all"
              title={what}
              aria-label={what}
              onclick={() => setFolded(chapters.flatMap(chapterKeys), !allFolded)}
            >
              <Icon name={allFolded ? "chevrons-up-down" : "chevrons-down-up"} size={14} />
            </button>
          {/if}
          <button
            class="add"
            title="Add a scene at the end, as a chapter of its own"
            onclick={() => start(sceneKey("end"), areaKeys("contents"))}>+</button
          >
        </h3>
        {#if !isFolded(areaKeys("contents"))}
          {#each book.parts as part, p (p)}
            {@const partFolded = part.title !== null && isFolded(partKeys(part))}
            {#if part.title}
              <h4 class="part">
                <button
                  class="fold"
                  class:here={partFolded && holdsOpen(part.chapters.flatMap((c) => c.scenes))}
                  aria-expanded={!partFolded}
                  onclick={() => setFolded(partKeys(part), !partFolded)}
                >
                  {@render arrow(partFolded)}
                  <span class="title">{part.title}</span>
                  {#if partFolded}
                    <span class="count">{plural(part.chapters.length, "chapter")}</span>
                  {/if}
                </button>
              </h4>
            {/if}
            {#if !partFolded}
              {#each part.chapters as chapter (chapter.index)}
                {@const keys = chapterKeys(chapter)}
                {@const folded = isFolded(keys)}
                <div class="chapter">
                  <button
                    class="fold"
                    class:here={folded && holdsOpen(chapter.scenes)}
                    aria-expanded={!folded}
                    title={chapter.heading}
                    onclick={() => setFolded(keys, !folded)}
                  >
                    {@render arrow(folded)}
                    <span class="icon"><Icon name="bookmark" size={13} /></span>
                    <span class="title">{chapter.heading}</span>
                    <span class="count">{folded ? `${chapterCount(chapter)} · ` : ""}{formatNumber(chapter.words)}</span>
                  </button>
                  <button
                    class="add small"
                    title="Add a scene to {chapter.heading}"
                    onclick={() => start(sceneKey({ chapter: chapter.index }), keys)}>+</button
                  >
                </div>
                {#if !folded}
                  {#each chapter.scenes as s (s.path)}
                    {@render scene(s)}
                  {:else}
                    <p class="empty nested">No scenes yet</p>
                  {/each}
                  {@render addForm(sceneKey({ chapter: chapter.index }), "Scene title")}
                {/if}
              {/each}
            {/if}
          {/each}
          {@render addForm("end", "Scene title")}
          {#if !chapters.length}
            <p class="empty">No scenes yet</p>
          {/if}
        {/if}
      </section>

      <section class="book">
        <h3>
          {@render area("unplaced", "inbox", "Unplaced", formatNumber(book.unplaced.length), book.unplaced)}
          <button class="add" title="Add a scene outside the contents, to place later" onclick={() => start("unplaced", areaKeys("unplaced"))}>+</button>
        </h3>
        {#if !isFolded(areaKeys("unplaced"))}
          {@render addForm("unplaced", "Scene title")}
          {#each book.unplaced as s (s.path)}
            {@render scene(s)}
          {:else}
            <p class="empty">Scenes not in the contents yet</p>
          {/each}
        {/if}
      </section>
    {/if}

    <section class="world">
      <h3>{@render area("bible", "globe", "World bible", "", [tree.projectNote, tree.timeline])}</h3>
      {#if !isFolded(areaKeys("bible"))}
        <button class="item" class:active={isOpen(tree.projectNote.path)} onclick={() => openNote(tree.projectNote.path)}>
          {@render label("house", tree.project.title)}
        </button>
        {#if tree.timeline}
          {@const timeline = tree.timeline}
          <button class="item" class:active={isOpen(timeline.path)} onclick={() => openNote(timeline.path)}>
            {@render label("hourglass", "Timeline")}
          </button>
        {/if}
      {/if}
    </section>

    {#each bible as group (group.kind)}
      <section class="world">
        <h3>
          {@render area(group.kind, group.icon, group.label, formatNumber(group.notes().length), group.notes())}
          <button class="add" title="Add to {group.label.toLowerCase()}" onclick={() => start(group.kind, areaKeys(group.kind))}>+</button>
        </h3>
        {#if !isFolded(areaKeys(group.kind))}
          {@render addForm(group.kind, placeholders[group.kind])}
          {#each group.notes() as note (note.path)}
            <button class="item" class:active={isOpen(note.path)} onclick={() => openNote(note.path)}>
              <span class="title">{note.title}</span>
            </button>
          {:else}
            <p class="empty">None yet</p>
          {/each}
        {/if}
      </section>
    {/each}

    {#each notebooks as notebook (notebook.label)}
      {@const key = `research:${notebook.inProject ? "project" : "vault"}`}
      {@const research = notebook.inProject ? tree.research : tree.vaultResearch}
      {@const scraps = notebook.inProject ? tree.scratchpad : tree.vaultScratchpad}
      <section class="notes">
        <h3 title="What's true in the real world, for {notebook.hint}">
          {@render area(notebook.area, notebook.icon, notebook.label, formatNumber(research.length), research)}
          <button class="add" title="Add a research note" onclick={() => start(key, areaKeys(notebook.area))}>+</button>
        </h3>
        {#if !isFolded(areaKeys(notebook.area))}
          {@render addForm(key, "What it's about")}
          {#each research as note (note.path)}
            <button class="item" class:active={isOpen(note.path)} onclick={() => openNote(note.path)}>
              <span class="title">{note.title}</span>
            </button>
          {:else}
            <p class="empty">None yet</p>
          {/each}
        {/if}
      </section>
      <section class="notes">
        <h3 title="Fragments kept until they're useful, for {notebook.hint}">
          {@render area(notebook.scratchpadArea, notebook.scratchpadIcon, notebook.scratchpad, formatNumber(scraps.length), scraps)}
          <button class="add" title="Keep a new fragment" onclick={() => addScrap(notebook.inProject)}>+</button>
        </h3>
        {#if !isFolded(areaKeys(notebook.scratchpadArea))}
          {#if !notebook.inProject}
            <button class="item" class:active={app.view === "ideas"} onclick={() => (app.view = "ideas")}>
              {@render label("lightbulb", "Ideas")}
            </button>
          {/if}
          {#each scraps as s (s.path)}
            {@render scrap(s)}
          {:else}
            {#if notebook.inProject}
              <p class="empty">None yet</p>
            {/if}
          {/each}
        {/if}
      </section>
    {/each}
  {/if}
</aside>

<style>
  .binder {
    grid-area: binder;
    overflow-y: auto;
    padding: 0.75rem 0.5rem 2rem;
    border-right: 1px solid var(--line);
    background: var(--bg);
  }

  section {
    margin-bottom: 1.1rem;
  }

  /* Folded areas sit together. */
  section:not(:has(> :not(h3))) {
    margin-bottom: 2px;
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 2px;
    font: 600 11px/1 var(--sans);
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--muted);
    padding: 0 0.5rem;
    height: 24px;
  }

  /* An area's icons share its colour: the book's, the world's, or the notes' beside them. */
  .icon {
    display: flex;
    color: var(--group);
  }

  .book {
    --group: var(--accent);
  }

  .world {
    --group: var(--world);
  }

  .notes {
    --group: var(--notes);
  }

  h4.part {
    display: flex;
    margin: 0;
    font: 600 12px/1 var(--sans);
    color: var(--text-soft);
    padding: 0.7rem 0.5rem 0.3rem;
  }

  /* Headings, parts and chapters fold what's under them. */
  .fold {
    display: flex;
    flex: 1;
    align-items: center;
    gap: 6px;
    min-width: 0;
    padding: 0;
    border: none;
    background: none;
    font: inherit;
    letter-spacing: inherit;
    text-align: left;
    text-transform: inherit;
    color: inherit;
  }

  /* Room for descenders: a heading's line is only as tall as its letters. */
  .fold .title {
    line-height: 1.4;
  }

  .fold:hover {
    color: var(--text);
  }

  .fold.here .title {
    font-weight: 700;
    color: var(--text);
  }

  .fold .count {
    flex: none;
    font-weight: 400;
    letter-spacing: normal;
    text-transform: none;
  }

  .arrow {
    display: flex;
    color: var(--muted);
  }

  .arrow.folded {
    transform: rotate(-90deg);
  }

  .add {
    border: none;
    background: none;
    color: var(--muted);
    font-size: 16px;
    line-height: 1;
    padding: 2px 6px;
    border-radius: 4px;
  }

  .add.all {
    display: flex;
    padding: 3px;
  }

  .add:hover {
    background: var(--panel);
    color: var(--text);
  }

  .chapter {
    position: relative;
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 6px 0.5rem 2px;
    font-size: 12px;
    color: var(--muted);
  }

  /* The add button takes the word count's place while the pointer is over the chapter. */
  .chapter .add.small {
    position: absolute;
    right: 2px;
    bottom: 0;
    font-size: 14px;
    padding: 0 6px;
    opacity: 0;
  }

  .chapter:hover .add.small,
  .chapter .add.small:focus-visible {
    opacity: 1;
  }

  .chapter:hover .count,
  .chapter:has(.add:focus-visible) .count {
    visibility: hidden;
  }

  .item {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 100%;
    border: none;
    background: none;
    text-align: left;
    /* In line with the icons of the headings, past their arrows. */
    padding: 5px 0.5rem 5px 26px;
    border-radius: 6px;
  }

  .item.scene {
    padding-left: 32px;
  }

  .item:hover {
    background: var(--panel);
  }

  .item.active {
    background: var(--accent-soft);
  }

  .title {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .count {
    color: var(--muted);
    font-size: 12px;
    font-variant-numeric: tabular-nums;
  }

  .empty {
    margin: 0;
    padding: 3px 0.5rem 3px 26px;
    color: var(--muted);
    font-size: 13px;
    font-style: italic;
  }

  .empty.nested {
    padding-left: 32px;
  }

  form {
    padding: 2px 0.25rem 4px;
  }
</style>
