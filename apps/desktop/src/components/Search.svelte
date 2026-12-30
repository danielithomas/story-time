<script lang="ts">
  import { api } from "../lib/api";
  import { plural } from "../lib/format";
  import { app, openFound, save } from "../lib/store.svelte";
  import type { SearchExcerpt, SearchResult, SearchResults } from "../lib/types";

  /** How long after the last key a search starts. */
  const DELAY = 150;

  const KINDS: Record<string, string> = {
    project: "World",
    book: "Book",
    flow: "Story flow",
    scene: "Scene",
    character: "Character",
    location: "Location",
    world: "World note",
    timeline: "Timeline",
    research: "Research",
    scrap: "Scratchpad",
    ideas: "Ideas",
    note: "Note",
  };

  /** Details the inspector gives another name. The rest go by their own. */
  const DETAILS: Record<string, string> = { pov: "Point of view", aliases: "Other names", target: "Target words" };

  let dialog: HTMLDivElement;
  let input: HTMLInputElement;
  let results = $state<SearchResults | null>(null);
  let error = $state("");
  let searches = 0;

  const severalWorlds = $derived(app.projects.length > 1);
  const world = $derived(app.search.world && severalWorlds && app.slug ? app.slug : null);
  const worldTitle = $derived(app.projects.find((project) => project.slug === app.slug)?.title ?? "this world");

  const severalWords = $derived(app.search.query.trim().includes(" "));

  const close = () => (app.search.open = false);

  function start(node: HTMLInputElement) {
    input = node;
    node.focus();
    node.select();
  }

  async function find(query: string, slug: string | null) {
    const search = ++searches;
    // Nothing but quotation marks and spaces is nothing to look for yet.
    if (!query.replace(/["“”\s]/g, "")) {
      results = null;
      error = "";
      return;
    }
    try {
      // The files are searched, so what was just typed has to be in them.
      await save();
      const found = await api.searchNotes(query, slug);
      if (search !== searches) return;
      results = found;
      error = "";
    } catch (e) {
      if (search !== searches) return;
      results = null;
      error = String(e);
    }
  }

  $effect(() => {
    const [query, slug] = [app.search.query, world];
    const timer = setTimeout(() => void find(query, slug), DELAY);
    return () => clearTimeout(timer);
  });

  /** What a note is, and where: "Scene · The Long Voyage". */
  function where(note: SearchResult) {
    const parts = [KINDS[note.kind] ?? "Note"];
    if (note.book && note.kind !== "book") parts.push(note.book);
    if (note.project && note.kind !== "project" && severalWorlds) parts.push(note.project);
    return parts.join(" · ");
  }

  /** An excerpt's pieces, with a detail named as the inspector names it. */
  function pieces({ pieces: [first, ...rest], spot }: SearchExcerpt) {
    if (spot || !first) return first ? [first, ...rest] : rest;
    const text = first.text.replace(/^[^:]+/, (key) => DETAILS[key] ?? key.charAt(0).toUpperCase() + key.slice(1));
    return [{ ...first, text }, ...rest];
  }

  const open = (note: SearchResult, excerpt?: SearchExcerpt) => {
    close();
    void openFound(note, excerpt?.spot ?? null);
  };

  /** The arrow keys go from the box through the results and back; Enter in the box opens the first. */
  function onKey(event: KeyboardEvent) {
    const hits = [...dialog.querySelectorAll<HTMLElement>(".hit")];
    if (event.key === "Enter" && event.target === input) {
      event.preventDefault();
      hits[0]?.click();
    } else if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const at = hits.indexOf(document.activeElement as HTMLElement);
      if (at < 0 && event.target !== input) return;
      event.preventDefault();
      const next = at + (event.key === "ArrowDown" ? 1 : -1);
      if (next < 0) input.focus();
      else hits[Math.min(next, hits.length - 1)]?.focus();
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && close()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="backdrop" onclick={(e) => e.target === e.currentTarget && close()}>
  <div class="dialog" role="dialog" aria-modal="true" aria-label="Search" tabindex="-1" bind:this={dialog} onkeydown={onKey}>
    <div class="box">
      <input
        type="search"
        placeholder="Search {world ? worldTitle : 'every note on the bookshelf'}"
        aria-label="Words to search for"
        spellcheck="false"
        autocomplete="off"
        bind:value={app.search.query}
        use:start
      />
      {#if severalWorlds && app.slug}
        <div class="scope" role="group" aria-label="Where to search">
          <button aria-pressed={!world} onclick={() => (app.search.world = false)}>Everything</button>
          <button aria-pressed={!!world} onclick={() => (app.search.world = true)}>This world</button>
        </div>
      {/if}
    </div>

    <p class="status" aria-live="polite">
      {#if error}
        <span class="error">{error}</span>
      {:else if !results}
        Finds notes with every word in their name, text or details. “Quotation marks” keep words together.
      {:else if !results.total}
        No note {world ? `in ${worldTitle}` : "on the bookshelf"} has {severalWords ? "all of those words" : "that"}.
      {:else}
        {plural(results.total, "note")}{results.total > results.notes.length
          ? `. These are the closest ${results.notes.length}; add a word to narrow it down.`
          : ""}
      {/if}
    </p>

    {#if results?.notes.length}
      <ul>
        {#each results.notes as note (note.path)}
          <li>
            <button class="hit name" onclick={() => open(note, note.excerpts.find((excerpt) => excerpt.spot))}>
              <strong>{note.name}</strong>
              <span class="where">{where(note)}</span>
              {#if note.matches > 1 && !severalWords}<span class="count">{note.matches} times</span>{/if}
            </button>
            {#each note.excerpts as excerpt, i (i)}
              <button class="hit line" class:property={!excerpt.spot} onclick={() => open(note, excerpt)}>
                {#each pieces(excerpt) as piece, p (p)}{#if piece.found}<mark>{piece.text}</mark>{:else}{piece.text}{/if}{/each}
              </button>
            {/each}
          </li>
        {/each}
      </ul>
    {/if}
  </div>
</div>

<style>
  /* Near the top, so the box stays put as results come and go. */
  .backdrop {
    place-items: start center;
    padding-top: 9vh;
  }

  .dialog {
    width: min(44rem, 92vw);
    max-height: 78vh;
    padding: 0;
    display: flex;
    flex-direction: column;
    overflow: hidden;
  }

  .dialog:focus {
    outline: none;
  }

  .box {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 0.9rem 1rem 0.4rem;
  }

  input {
    flex: 1;
    min-width: 0;
    font-size: 16px;
    padding: 8px 10px;
  }

  .scope {
    display: flex;
    gap: 2px;
    padding: 3px;
    border-radius: 8px;
    background: var(--panel);
  }

  .scope button {
    border: none;
    background: none;
    padding: 4px 10px;
    border-radius: 6px;
    color: var(--text-soft);
    white-space: nowrap;
  }

  .scope button[aria-pressed="true"] {
    background: var(--paper);
    color: var(--text);
    box-shadow: 0 1px 2px rgb(0 0 0 / 0.08);
  }

  .status {
    margin: 0;
    padding: 0 1.1rem 0.7rem;
    font-size: 12px;
    color: var(--muted);
  }

  .error {
    color: var(--danger);
  }

  ul {
    list-style: none;
    margin: 0;
    padding: 0.4rem 0.5rem 0.7rem;
    overflow-y: auto;
    border-top: 1px solid var(--line);
  }

  li + li {
    margin-top: 0.35rem;
  }

  .hit {
    display: block;
    width: 100%;
    border: none;
    background: none;
    border-radius: 6px;
    padding: 4px 10px;
    text-align: left;
  }

  .hit:hover,
  .hit:focus {
    background: var(--panel);
  }

  .hit:focus {
    outline: 1px solid var(--accent);
    outline-offset: -1px;
  }

  .name {
    display: flex;
    align-items: baseline;
    gap: 0.6rem;
  }

  .where,
  .count {
    font-size: 12px;
    color: var(--muted);
  }

  .count {
    margin-left: auto;
    white-space: nowrap;
  }

  .line {
    padding-left: 1.4rem;
    font-family: var(--serif);
    color: var(--text-soft);
    line-height: 1.45;
    overflow-wrap: anywhere;
  }

  .property {
    font-family: var(--sans);
    font-size: 12px;
  }

  mark {
    background: var(--selection);
    color: inherit;
    border-radius: 2px;
  }
</style>
