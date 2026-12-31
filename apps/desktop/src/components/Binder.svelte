<script lang="ts">
  import { formatNumber } from "../lib/format";
  import type { IconName } from "../lib/icons";
  import { addNote, addResearch, addScene, addScrap, app, openNote } from "../lib/store.svelte";
  import type { BibleKind, NoteRef, ScenePlace, SceneRef, ScrapRef } from "../lib/types";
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
    scratchpad: string;
    scratchpadIcon: IconName;
    hint: string;
  }[] = [
    {
      inProject: true,
      label: "Research",
      icon: "microscope",
      scratchpad: "Scratchpad",
      scratchpadIcon: "notebook-pen",
      hint: "this world",
    },
    {
      inProject: false,
      label: "General research",
      icon: "flask-conical",
      scratchpad: "General scratchpad",
      scratchpadIcon: "notebook",
      hint: "no world in particular",
    },
  ];

  /** What is being added, as a key: a world-bible kind, research, or where a new scene goes. */
  let adding = $state<string | null>(null);
  let name = $state("");

  const sceneKey = (place: ScenePlace) => (typeof place === "object" ? `chapter:${place.chapter}` : place);

  function start(key: string) {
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

<aside class="binder">
  {#if app.tree}
    {@const tree = app.tree}
    {#if tree.book}
      {@const book = tree.book}
      <section class="book">
        <h3>{@render label("book", "Book")}</h3>
        <button class="item" class:active={isOpen(book.note.path)} onclick={() => openNote(book.note.path)}>
          {@render label("house", "Overview")}
        </button>
        {#if book.flowNote}
          {@const flow = book.flowNote}
          <button class="item" class:active={isOpen(flow.path)} onclick={() => openNote(flow.path)}>
            {@render label("route", "Story flow")}
          </button>
        {/if}
      </section>

      <section class="book">
        <h3>
          {@render label("list-ordered", "Contents")}
          <button class="add" title="Add a scene at the end, as a chapter of its own" onclick={() => start(sceneKey("end"))}>+</button>
        </h3>
        {#each book.parts as part, p (p)}
          {#if part.title}
            <h4 class="part">{part.title}</h4>
          {/if}
          {#each part.chapters as chapter (chapter.index)}
            <div class="chapter">
              <span class="icon"><Icon name="bookmark" size={13} /></span>
              <span class="title">{chapter.heading}</span>
              <span class="count">{formatNumber(chapter.words)}</span>
              <button
                class="add small"
                title="Add a scene to {chapter.heading}"
                onclick={() => start(sceneKey({ chapter: chapter.index }))}>+</button
              >
            </div>
            {#each chapter.scenes as s (s.path)}
              {@render scene(s)}
            {:else}
              <p class="empty nested">No scenes yet</p>
            {/each}
            {@render addForm(sceneKey({ chapter: chapter.index }), "Scene title")}
          {/each}
        {/each}
        {@render addForm("end", "Scene title")}
        {#if !book.parts.some((part) => part.chapters.length)}
          <p class="empty">No scenes yet</p>
        {/if}
      </section>

      <section class="book">
        <h3>
          {@render label("inbox", "Unplaced")}
          <button class="add" title="Add a scene outside the contents, to place later" onclick={() => start("unplaced")}>+</button>
        </h3>
        {@render addForm("unplaced", "Scene title")}
        {#each book.unplaced as s (s.path)}
          {@render scene(s)}
        {:else}
          <p class="empty">Scenes not in the contents yet</p>
        {/each}
      </section>
    {/if}

    <section class="world">
      <h3>{@render label("globe", "World bible")}</h3>
      <button class="item" class:active={isOpen(tree.projectNote.path)} onclick={() => openNote(tree.projectNote.path)}>
        {@render label("house", tree.project.title)}
      </button>
      {#if tree.timeline}
        {@const timeline = tree.timeline}
        <button class="item" class:active={isOpen(timeline.path)} onclick={() => openNote(timeline.path)}>
          {@render label("hourglass", "Timeline")}
        </button>
      {/if}
    </section>

    {#each bible as group (group.kind)}
      <section class="world">
        <h3>
          {@render label(group.icon, group.label)}
          <button class="add" title="Add to {group.label.toLowerCase()}" onclick={() => start(group.kind)}>+</button>
        </h3>
        {@render addForm(group.kind, placeholders[group.kind])}
        {#each group.notes() as note (note.path)}
          <button class="item" class:active={isOpen(note.path)} onclick={() => openNote(note.path)}>
            <span class="title">{note.title}</span>
          </button>
        {:else}
          <p class="empty">None yet</p>
        {/each}
      </section>
    {/each}

    {#each notebooks as notebook (notebook.label)}
      {@const key = `research:${notebook.inProject ? "project" : "vault"}`}
      {@const research = notebook.inProject ? tree.research : tree.vaultResearch}
      {@const scraps = notebook.inProject ? tree.scratchpad : tree.vaultScratchpad}
      <section class="notes">
        <h3 title="What's true in the real world, for {notebook.hint}">
          {@render label(notebook.icon, notebook.label)}
          <button class="add" title="Add a research note" onclick={() => start(key)}>+</button>
        </h3>
        {@render addForm(key, "What it's about")}
        {#each research as note (note.path)}
          <button class="item" class:active={isOpen(note.path)} onclick={() => openNote(note.path)}>
            <span class="title">{note.title}</span>
          </button>
        {:else}
          <p class="empty">None yet</p>
        {/each}
      </section>
      <section class="notes">
        <h3 title="Fragments kept until they're useful, for {notebook.hint}">
          {@render label(notebook.scratchpadIcon, notebook.scratchpad)}
          <button class="add" title="Keep a new fragment" onclick={() => addScrap(notebook.inProject)}>+</button>
        </h3>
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

  h3 {
    display: flex;
    align-items: center;
    gap: 7px;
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
    font: 600 12px/1 var(--sans);
    color: var(--text-soft);
    padding: 0.7rem 0.5rem 0.3rem;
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
  .chapter:focus-within .count {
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
    padding: 5px 0.5rem;
    border-radius: 6px;
  }

  .item.scene {
    padding-left: 1.1rem;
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
    padding: 3px 0.5rem;
    color: var(--muted);
    font-size: 13px;
    font-style: italic;
  }

  .empty.nested {
    padding-left: 1.1rem;
  }

  form {
    padding: 2px 0.25rem 4px;
  }
</style>
