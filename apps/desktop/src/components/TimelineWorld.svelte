<script lang="ts">
  import { tick } from "svelte";
  import { api } from "../lib/api";
  import { app, openNote, toastError } from "../lib/store.svelte";
  import type { TimelineItem, WorldTimeline } from "../lib/types";
  import TimelineUndated from "./TimelineUndated.svelte";

  type LaneKind = "book" | "pov" | "location";
  interface Lane {
    /** The book's folder, or the character's or location's name; "" for scenes that give none. */
    key: string;
    name: string;
    /** The lane's items in each column. */
    cells: TimelineItem[][];
    /** The columns a book's telling covers. */
    band: [number, number] | null;
  }

  const LANES: { key: LaneKind; label: string; none: string }[] = [
    { key: "book", label: "Book", none: "" },
    { key: "pov", label: "Point of view", none: "No point of view" },
    { key: "location", label: "Location", none: "No location" },
  ];
  /** Opens at the closest zoom with no more columns than this. */
  const COLUMNS = 8;

  let world = $state<WorldTimeline | null>(null);
  let zoom = $state(0);
  let lanesBy = $state<LaneKind>("book");
  let scroller = $state<HTMLElement>();

  $effect(() => {
    const slug = app.slug;
    if (!slug) return;
    api
      .worldTimeline(slug)
      .then((loaded) => {
        if (slug !== app.slug) return;
        // Zooming in only ever adds columns.
        zoom = Math.max(0, loaded.levels.filter((level) => level.columns.length <= COLUMNS).length - 1);
        world = loaded;
      })
      .catch(toastError);
  });

  const level = $derived(world?.levels[zoom]);

  /** The larger times above the columns, each over the columns it covers. */
  const groups = $derived.by(() => {
    const groups: { name: string; span: number }[] = [];
    for (const { group } of level?.columns ?? []) {
      const last = groups[groups.length - 1];
      if (last && last.name === (group ?? "")) last.span += 1;
      else groups.push({ name: group ?? "", span: 1 });
    }
    return groups;
  });

  const bands = $derived(
    (world?.bands ?? []).map((band) => ({
      ...band,
      columns: [level?.at[band.first] ?? 0, level?.at[band.last] ?? 0] as [number, number],
    })),
  );

  const events = $derived(lane("", "Events", (item) => item.kind === "event"));

  const lanes = $derived.by(() => {
    const kind = LANES.find((lane) => lane.key === lanesBy) ?? LANES[0];
    const names = new Map<string, string>();
    // Books in the world's order, then any with only scenes set aside.
    if (lanesBy === "book") for (const band of bands) names.set(band.book, band.title);
    for (const item of world?.placed ?? []) {
      if (item.kind !== "scene") continue;
      const key = item[lanesBy] ?? "";
      if (!names.has(key)) names.set(key, lanesBy === "book" ? (item.bookTitle ?? key) : key || kind.none);
    }
    let keys = [...names.keys()];
    if (lanesBy !== "book") keys = keys.sort((a, b) => Number(!a) - Number(!b) || a.localeCompare(b));
    return keys.map((key) => {
      const made = lane(key, names.get(key) ?? key, (item) => item.kind === "scene" && (item[lanesBy] ?? "") === key);
      if (lanesBy === "book") made.band = bands.find((band) => band.book === key)?.columns ?? null;
      return made;
    });
  });

  function lane(key: string, name: string, belongs: (item: TimelineItem) => boolean): Lane {
    const cells: TimelineItem[][] = (level?.columns ?? []).map(() => []);
    world?.placed.forEach((item, i) => {
      if (belongs(item)) cells[level?.at[i] ?? 0].push(item);
    });
    return { key, name, cells, band: null };
  }

  const manyBooks = $derived(new Set(world?.placed.map((item) => item.book).filter(Boolean)).size > 1);

  /** Changes the zoom, keeping what's in the middle of the view there. */
  async function zoomTo(next: number) {
    if (!world || !level || next === zoom || !world.levels[next]) return;
    const headings = () => [...(scroller?.querySelectorAll<HTMLElement>("[data-column]") ?? [])];
    const middle = () => {
      const box = scroller?.getBoundingClientRect();
      return box ? box.left + box.width / 2 : 0;
    };
    const centre = (element: HTMLElement) => {
      const box = element.getBoundingClientRect();
      return box.left + box.width / 2;
    };
    const off = headings().map((heading) => Math.abs(centre(heading) - middle()));
    const item = level.at.indexOf(off.indexOf(Math.min(...off)));
    zoom = next;
    await tick();
    const heading = headings()[world.levels[next].at[item]];
    if (heading && scroller) scroller.scrollLeft += centre(heading) - middle();
  }

  /** Ctrl and the wheel zoom, a step at a time however fine the wheel or trackpad. */
  let wheeled = 0;
  function wheel(event: WheelEvent) {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    wheeled += event.deltaY;
    if (Math.abs(wheeled) < 60) return;
    void zoomTo(zoom - Math.sign(wheeled));
    wheeled = 0;
  }

  $effect(() => {
    const element = scroller;
    element?.addEventListener("wheel", wheel, { passive: false });
    return () => element?.removeEventListener("wheel", wheel);
  });

  const inBand = (band: [number, number] | null, column: number) =>
    band !== null && column >= band[0] && column <= band[1];

  function describe(item: TimelineItem) {
    const time = `${item.approximate ? "About " : ""}${item.at}`;
    if (item.kind === "event") return `${time}: ${item.name} (timeline note)`;
    const told = item.told === null ? "not in the contents" : `scene ${item.told}`;
    const more = [item.bookTitle, told, item.pov, item.location].filter(Boolean).join(", ");
    return `${time}: ${item.name} (${more})`;
  }
</script>

{#if world && level}
  <div class="controls">
    <div class="choice" role="group" aria-label="Zoom">
      <span class="muted">Zoom</span>
      {#each world.levels as { unit }, i (unit)}
        <button aria-pressed={i === zoom} onclick={() => zoomTo(i)}>{unit}</button>
      {/each}
    </div>
    <div class="choice" role="group" aria-label="Lanes">
      <span class="muted">Lanes</span>
      {#each LANES as { key, label } (key)}
        <button aria-pressed={key === lanesBy} onclick={() => (lanesBy = key)}>{label}</button>
      {/each}
    </div>
  </div>

  <div class="scroller" bind:this={scroller}>
    <table>
      <thead>
        {#if groups.some((group) => group.name)}
          <tr class="groups">
            <td class="corner"></td>
            {#each groups as group, g (g)}
              <th scope="colgroup" colspan={group.span}><span>{group.name}</span></th>
            {/each}
          </tr>
        {/if}
        <tr class="labels">
          <td class="corner"></td>
          {#each level.columns as column, c (c)}
            <th scope="col" data-column={c} class:none={!column.label}>
              {column.label ?? `No ${level.unit.toLowerCase()} given`}
            </th>
          {/each}
        </tr>
      </thead>

      {#if lanesBy !== "book" && bands.length}
        <tbody class="books">
          {#each bands as band (band.book)}
            <tr>
              <th scope="row"><span class="kind">Book</span>{band.title}</th>
              {#each level.columns as _, c (c)}
                <td>
                  {#if inBand(band.columns, c)}
                    <div class="bar" class:first={c === band.columns[0]} class:last={c === band.columns[1]}></div>
                  {/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      {/if}

      <tbody>
        {#if events.cells.some((cell) => cell.length)}
          {@render row(events)}
        {/if}
        {#each lanes as lane (lane.key)}
          {@render row(lane)}
        {/each}
      </tbody>

      {#if world.lives.length}
        <tbody class="ages">
          {#each world.lives as life, l (life.path)}
            {@const born = level.at[life.born]}
            {@const died = life.died === null ? null : level.at[life.died]}
            <tr>
              <th scope="row">
                <span class="kind">Age</span><button class="name" onclick={() => openNote(life.path)}>{life.name}</button>
              </th>
              {#each level.columns as _, c (c)}
                {@const age = level.ages[l][c]}
                <td class:alive={c >= born && (died === null || c <= died)}>
                  {#if c === born}Born{/if}
                  {#if c === died}{c === born ? "and dies" : age ? `Dies, ${age}` : "Dies"}{:else if c !== born && age}{age}{/if}
                </td>
              {/each}
            </tr>
          {/each}
        </tbody>
      {/if}
    </table>
  </div>
{:else if world}
  <p class="empty">Nothing in this world has a time yet.</p>
{/if}

{#if world}
  <TimelineUndated items={world.undated} books={manyBooks} />
{/if}

{#snippet row(lane: Lane)}
  <tr>
    <th scope="row">{lane.name}</th>
    {#each lane.cells as cell, c (c)}
      <td
        class:band={inBand(lane.band, c)}
        class:first={lane.band?.[0] === c}
        class:last={lane.band?.[1] === c}
      >
        {#each cell as item, i (i)}
          <button
            class="item"
            class:event={item.kind === "event"}
            class:back={item.back}
            title={describe(item)}
            onclick={() => openNote(item.path)}
          >
            <span class="title">{item.name}</span>
            {#if item.kind === "scene"}
              <span class="detail">
                {#if manyBooks && lanesBy !== "book"}{item.bookTitle}:{/if}
                {item.told === null ? "not in the contents" : `scene\u00a0${item.told}`}{#if item.back}, goes back{/if}
              </span>
            {/if}
          </button>
        {/each}
      </td>
    {/each}
  </tr>
{/snippet}

<style>
  .controls {
    display: flex;
    flex-wrap: wrap;
    gap: 0.6rem 1.6rem;
  }

  .choice {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 2px;
    font-size: 13px;
  }

  .choice span {
    margin-right: 0.4rem;
  }

  .choice button {
    border: 1px solid transparent;
    background: none;
    padding: 3px 10px;
    border-radius: 6px;
    color: var(--text-soft);
  }

  .choice button:hover {
    background: var(--panel);
  }

  .choice button[aria-pressed="true"] {
    background: var(--paper);
    border-color: var(--line);
    color: var(--text);
  }

  .scroller {
    overflow: auto;
    max-height: max(22rem, calc(100vh - 17rem));
    border: 1px solid var(--line);
    border-radius: 10px;
    background: var(--paper);
  }

  table {
    border-collapse: separate;
    border-spacing: 0;
  }

  th {
    font-weight: 600;
    text-align: left;
  }

  thead {
    position: sticky;
    top: 0;
    z-index: 2;
    background: var(--paper);
  }

  thead th {
    padding: 0.5rem 0.6rem;
    font-size: 12px;
    white-space: nowrap;
    color: var(--text-soft);
  }

  .labels th,
  .labels td {
    border-bottom: 1px solid var(--line);
  }

  .labels th {
    min-width: 9.5rem;
  }

  .labels th.none {
    font-weight: 400;
    font-style: italic;
    color: var(--muted);
  }

  .groups th {
    padding-bottom: 0;
    font-size: 13px;
    color: var(--text);
  }

  /* A year's name stays in sight while its days scroll by. */
  .groups th span {
    position: sticky;
    left: 11.6rem;
  }

  .groups th + th,
  tbody td + td,
  .labels th + th {
    border-left: 1px solid var(--line);
  }

  tbody th,
  .corner {
    position: sticky;
    left: 0;
    z-index: 1;
    width: 11rem;
    min-width: 11rem;
    max-width: 11rem;
    background: var(--paper);
    border-right: 1px solid var(--line);
  }

  tbody th {
    padding: 0.6rem;
    vertical-align: top;
    font-size: 13px;
    overflow-wrap: anywhere;
  }

  tbody td {
    max-width: 13rem;
    padding: 0.4rem;
    vertical-align: top;
  }

  tbody tr + tr > *,
  tbody + tbody tr:first-child > * {
    border-top: 1px solid var(--line);
  }

  /* A book's band runs unbroken behind its scenes. */
  tbody td.band {
    background: linear-gradient(var(--accent-soft), var(--accent-soft)) center / 100% calc(100% - 8px) no-repeat border-box;
  }

  tbody td.band:not(.first) {
    border-left-color: transparent;
  }

  .kind {
    display: block;
    font-size: 11px;
    font-weight: 400;
    color: var(--muted);
  }

  .books td,
  .books td + td {
    padding: 0;
    vertical-align: middle;
    border-left: none;
  }

  .bar {
    height: 12px;
    background: var(--accent);
    opacity: 0.55;
  }

  .bar.first {
    margin-left: 6px;
    border-radius: 4px 0 0 4px;
  }

  .bar.last {
    margin-right: 6px;
    border-radius: 0 4px 4px 0;
  }

  .bar.first.last {
    border-radius: 4px;
  }

  .item {
    display: grid;
    gap: 0.1rem;
    width: 100%;
    padding: 0.35rem 0.55rem;
    text-align: left;
    border: 1px solid var(--line);
    border-radius: 7px;
    background: var(--paper);
  }

  .item + .item {
    margin-top: 0.3rem;
  }

  .item:hover {
    border-color: var(--accent);
  }

  .item.back {
    border-left: 3px solid var(--draft);
  }

  .item.event {
    border-style: dashed;
    font-style: italic;
    color: var(--text-soft);
  }

  .title {
    font-family: var(--serif);
    font-size: 14px;
    overflow-wrap: anywhere;
  }

  .detail::first-letter {
    text-transform: uppercase;
  }

  .detail {
    display: block;
    font-size: 11px;
    color: var(--muted);
  }

  .ages td {
    padding: 0.6rem;
    font-size: 12px;
    font-variant-numeric: tabular-nums;
    color: var(--text-soft);
  }

  .name {
    border: none;
    background: none;
    padding: 0;
    font-weight: 600;
    text-align: left;
  }

  .name:hover {
    color: var(--accent);
  }

  .empty {
    margin: 0;
    font-family: var(--serif);
    font-size: 18px;
  }
</style>
