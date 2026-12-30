<script lang="ts">
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import { app, openNote, toastError } from "../lib/store.svelte";
  import type { TimelineItem, TimelineView } from "../lib/types";

  let view = $state<TimelineView | null>(null);
  let columns = $state<HTMLElement>();
  let links = $state<{ path: string; from: number; to: number; back: boolean }[]>([]);
  let height = $state(0);
  /** The scene under the pointer, lit up on both sides. */
  let hovered = $state<string | null>(null);

  const GUTTER = 72;

  async function load() {
    if (!app.slug) return;
    try {
      view = await api.bookTimeline(app.slug, app.book);
    } catch (error) {
      toastError(error);
    }
  }

  $effect(() => {
    void app.slug;
    void app.book;
    void load();
  });

  /** The book's scenes in reading order, with a time or not. */
  const told = $derived(
    [...(view?.placed ?? []), ...(view?.undated ?? [])]
      .filter((item) => item.kind === "scene" && item.told !== null)
      .sort((a, b) => (a.told ?? 0) - (b.told ?? 0)),
  );

  /** The told scenes, chapter by chapter. */
  const chapters = $derived.by(() => {
    const groups: { heading: string; scenes: TimelineItem[] }[] = [];
    for (const scene of told) {
      const last = groups[groups.length - 1];
      if (last && last.heading === scene.chapter) last.scenes.push(scene);
      else groups.push({ heading: scene.chapter ?? "", scenes: [scene] });
    }
    return groups;
  });

  const happens = $derived(view?.placed ?? []);
  const undated = $derived(view?.undated ?? []);
  const datedScenes = $derived(happens.filter((item) => item.kind === "scene").length);
  const goesBack = $derived(happens.filter((item) => item.back).length);
  const title = $derived(app.tree?.book?.summary.title ?? "This book");

  /** Where each scene sits on either side, for the lines between them. */
  function measure() {
    if (!columns) return;
    const box = columns.getBoundingClientRect();
    const middle = (element: HTMLElement) => {
      const rect = element.getBoundingClientRect();
      return rect.top - box.top + rect.height / 2;
    };
    const left = new Map<string, number>();
    for (const element of columns.querySelectorAll<HTMLElement>(".told [data-path]")) {
      left.set(element.dataset.path ?? "", middle(element));
    }
    const next: typeof links = [];
    for (const element of columns.querySelectorAll<HTMLElement>(".happens [data-path]")) {
      const path = element.dataset.path ?? "";
      const from = left.get(path);
      if (from !== undefined) next.push({ path, from, to: middle(element), back: element.dataset.back === "true" });
    }
    height = box.height;
    links = next;
  }

  $effect(() => {
    void view;
    void tick().then(measure);
  });

  $effect(() => {
    if (!columns) return;
    const observer = new ResizeObserver(() => measure());
    observer.observe(columns);
    return () => observer.disconnect();
  });

  const curve = (from: number, to: number) =>
    `M 0 ${from} C ${GUTTER / 2} ${from}, ${GUTTER / 2} ${to}, ${GUTTER} ${to}`;
</script>

{#snippet reason(text: string)}{#each text.split("`") as piece, i (i)}{#if i % 2}<code>{piece}</code>{:else}{piece}{/if}{/each}{/snippet}

<div class="view">
  <header>
    <h1>Timeline</h1>
    <p class="muted">
      {title} in the order it's told, beside the order things happen, with the events from the world's timeline note.
      Where lines cross, the telling moves through time out of order.
    </p>
    {#if goesBack}
      <p>
        The telling goes back in time {goesBack === 1 ? "once" : `${goesBack} times`}.
      </p>
    {/if}
    {#if app.tree?.timeline}
      {@const note = app.tree.timeline}
      <button class="btn" onclick={() => openNote(note.path)}>Open the timeline note</button>
    {/if}
  </header>

  {#if view}
    {#if !told.length && !happens.length}
      <p class="empty">This book has no scenes yet, and the timeline note lists no events.</p>
    {:else}
      <div class="columns" bind:this={columns} style:--gutter="{GUTTER}px">
        <section class="told" aria-label="As it's told">
          <h2>As it's told</h2>
          {#each chapters as chapter, c (c)}
            <h3>{chapter.heading}</h3>
            {#each chapter.scenes as scene (scene.path)}
              <button
                class="card"
                class:hot={hovered === scene.path}
                data-path={scene.at ? scene.path : undefined}
                onclick={() => openNote(scene.path)}
                onmouseenter={() => (hovered = scene.path)}
                onmouseleave={() => (hovered = null)}
              >
                <span class="number">{scene.told}</span>
                <span class="name">{scene.name}</span>
                <span class="when" class:none={!scene.when}>{scene.when ?? "No time yet"}</span>
              </button>
            {/each}
          {:else}
            <p class="muted small">No scenes in the contents yet.</p>
          {/each}
        </section>

        <svg class="lines" width={GUTTER} {height} aria-hidden="true">
          {#each links as link (link.path)}
            <path d={curve(link.from, link.to)} class:back={link.back} class:hot={hovered === link.path} />
          {/each}
        </svg>

        <section class="happens" aria-label="As it happens">
          <h2>As it happens</h2>
          {#if !datedScenes}
            <p class="muted small">
              No scene has a time yet. Give one in the inspector's When, such as “Day 1, morning” or “three days later”.
            </p>
          {/if}
          {#each happens as item, i (i)}
            {#if item.kind === "event"}
              <button class="event" title="From the timeline note" onclick={() => openNote(item.path)}>
                <span class="at">{item.approximate ? "~" : ""}{item.at}</span>
                <span class="name">{item.name}</span>
              </button>
            {:else}
              <button
                class="card"
                class:hot={hovered === item.path}
                class:back={item.back}
                data-path={item.path}
                data-back={item.back}
                onclick={() => openNote(item.path)}
                onmouseenter={() => (hovered = item.path)}
                onmouseleave={() => (hovered = null)}
              >
                <span class="at">{item.approximate ? "~" : ""}{item.at}</span>
                <span class="name">{item.name}</span>
                {#if item.back}
                  <span class="tag back">Goes back in time</span>
                {/if}
                {#if item.told === null}
                  <span class="tag">Not in the contents</span>
                {/if}
              </button>
            {/if}
          {/each}
        </section>
      </div>
    {/if}

    {#if undated.length}
      <section class="undated">
        <h2>Not on the timeline yet</h2>
        <p class="muted">
          Give a scene a time in the inspector's When: “Year 3, day 12”, “the next morning”, “three days after the
          landing”. Events go in the timeline note, one a line: “- Year 3, day 12: the landing”.
        </p>
        <ul>
          {#each undated as item, i (i)}
            <li>
              <button class="link" onclick={() => openNote(item.path)}>{item.name}</button
              >{#if item.kind === "event"}{" "}<span class="muted">(timeline note)</span>{/if}{#if item.when}{" "}<span
                  class="quote">“{item.when}”</span
                >{/if}<span class="muted">: {@render reason(item.reason ?? "")}</span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}
  {/if}
</div>

<style>
  .view {
    height: 100%;
    overflow-y: auto;
    padding: 2rem 2.5rem 4rem;
    display: grid;
    gap: 1.8rem;
    align-content: start;
  }

  .view > * {
    max-width: 1000px;
  }

  header {
    display: grid;
    gap: 0.4rem;
    justify-items: start;
  }

  h1 {
    font-size: 26px;
  }

  h2 {
    font-size: 16px;
    margin: 0 0 0.6rem;
  }

  h3 {
    margin: 0.9rem 0 0.35rem;
    font-size: 11px;
    font-weight: 600;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
  }

  h2 + h3 {
    margin-top: 0;
  }

  p {
    margin: 0;
  }

  .small {
    font-size: 13px;
  }

  .empty {
    font-family: var(--serif);
    font-size: 18px;
  }

  .columns {
    position: relative;
    display: grid;
    grid-template-columns: minmax(0, 1fr) var(--gutter) minmax(0, 1fr);
    align-items: start;
  }

  section.told,
  section.happens {
    display: grid;
    gap: 0.35rem;
    min-width: 0;
  }

  .lines {
    align-self: stretch;
    overflow: visible;
  }

  .lines path {
    fill: none;
    stroke: var(--outline);
    stroke-width: 1.5;
    opacity: 0.7;
  }

  .lines path.back {
    stroke: var(--draft);
    opacity: 1;
  }

  .lines path.hot {
    stroke: var(--accent);
    stroke-width: 2.5;
    opacity: 1;
  }

  .card,
  .event {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr);
    align-items: baseline;
    gap: 0.1rem 0.5rem;
    width: 100%;
    padding: 0.45rem 0.7rem;
    text-align: left;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .card {
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--paper);
  }

  .card:hover,
  .card.hot {
    border-color: var(--accent);
  }

  .card.back {
    border-left: 3px solid var(--draft);
  }

  .event {
    border: 1px dashed var(--line);
    border-radius: 8px;
    background: none;
    color: var(--text-soft);
  }

  .event:hover {
    border-color: var(--muted);
  }

  .number {
    font-size: 12px;
    color: var(--muted);
    font-variant-numeric: tabular-nums;
    min-width: 1.4em;
  }

  .name {
    font-family: var(--serif);
    font-size: 15px;
    overflow-wrap: anywhere;
  }

  .event .name {
    font-style: italic;
  }

  .when,
  .tag {
    grid-column: 2;
    font-size: 12px;
    color: var(--text-soft);
  }

  .when.none {
    color: var(--muted);
    font-style: italic;
  }

  .at {
    grid-column: 1 / -1;
    font-size: 12px;
    font-weight: 600;
    color: var(--text-soft);
  }

  .tag {
    grid-column: 1 / -1;
    color: var(--muted);
  }

  .tag.back {
    color: var(--draft);
  }

  .undated ul {
    list-style: none;
    padding: 0;
    margin: 0.7rem 0 0;
    display: grid;
    gap: 0.45rem;
  }


  .quote {
    font-family: var(--serif);
  }

  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
    text-underline-offset: 2px;
    font: inherit;
    cursor: pointer;
  }

  code {
    font-family: var(--mono);
    font-size: 12px;
  }
</style>
