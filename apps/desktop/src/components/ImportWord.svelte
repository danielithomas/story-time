<!-- Bringing in a Word document: how it would split into parts, chapters and scenes, to put right
     before anything is made. Each change is worked out afresh from the document. -->
<script lang="ts">
  import { api } from "../lib/api";
  import { capitalise, formatNumber, plural } from "../lib/format";
  import { app, makeImport, noImportChoices } from "../lib/store.svelte";
  import type { ImportChoices, ImportKind, ImportLine, ImportPlan, ImportRole } from "../lib/types";

  const importing = app.importing!;

  let plan = $state.raw<ImportPlan>(importing.plan);
  let choices = $state.raw<ImportChoices>(noImportChoices());
  /** The choices before each change, to undo them one by one. */
  let past = $state.raw<ImportChoices[]>([]);
  let title = $state(importing.title || importing.plan.title);
  /** The world to put the book in. Empty for a new one. */
  let world = $state("");
  let chosenForm = $state("");
  let target = $state<number | null>(null);
  let busy = $state(false);
  let error = $state("");

  const form = $derived(chosenForm || plan.form);

  /** The latest split asked for, so an earlier answer that comes late is ignored. */
  let asked = 0;

  async function show(next: ImportChoices, before: ImportChoices[]) {
    const now = ++asked;
    try {
      const split = await api.readWord(importing.path, next);
      if (now !== asked) return;
      plan = split;
      choices = next;
      past = before;
      error = "";
    } catch (e) {
      if (now === asked) error = String(e);
    }
  }

  const change = (next: Partial<ImportChoices>) => show({ ...choices, ...next }, [...past, choices]);
  const undo = () => past.length && show(past[past.length - 1], past.slice(0, -1));

  const setKind = (kind: ImportKind, role: ImportRole) => change({ kinds: { ...choices.kinds, [kind.key]: role } });
  const setLine = (line: ImportLine, role: ImportRole) => change({ lines: { ...choices.lines, [line.at]: role } });
  const setTitle = (line: ImportLine, title: string) => change({ titles: { ...choices.titles, [line.at]: title } });
  const setName = (at: number, name: string) => change({ names: { ...choices.names, [at]: name } });
  const setWanted = (at: number, wanted: boolean) =>
    change({ leave: wanted ? choices.leave.filter((scene) => scene !== at) : [...choices.leave, at] });

  /** What all the lines of a kind do. A mark with no words isn't text, whatever it does. */
  function does(kind: ImportKind, role: ImportRole) {
    if (role !== "text") return `Start ${role}s`;
    if (kind.key === "marks") return "Stay inside a scene";
    return kind.examples.length ? "Stay in the text" : "Mean nothing";
  }

  const ROLES: Record<ImportRole, string> = {
    part: "New part",
    chapter: "New chapter",
    scene: "New scene",
    text: "No break here",
  };

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      await makeImport({
        path: importing.path,
        hash: plan.hash,
        choices,
        title: title.trim(),
        slug: world || null,
        world: null,
        form,
        target: target || null,
      });
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  const close = () => (app.importing = null);

  /** Escape would lose the changes made so far, so with any it takes Cancel. */
  function onKey(event: KeyboardEvent) {
    if (event.key === "Escape" && !past.length && !busy) close();
  }

  /** Enter in a name takes the name, rather than making the book. */
  function onEnter(event: KeyboardEvent & { currentTarget: HTMLInputElement }) {
    if (event.key !== "Enter") return;
    event.preventDefault();
    event.currentTarget.blur();
  }
</script>

<svelte:window onkeydown={onKey} />

{#snippet breakHere(line: ImportLine | null, role: ImportRole)}
  {#if line}
    <select
      class="break"
      aria-label="What starts here"
      value={role}
      onchange={(e) => setLine(line, e.currentTarget.value as ImportRole)}
    >
      {#each line.roles as choice (choice)}
        <option value={choice}>{ROLES[choice]}</option>
      {/each}
    </select>
  {/if}
{/snippet}

<div class="backdrop">
  <div class="dialog" role="dialog" aria-modal="true" aria-labelledby="import-title">
    <form onsubmit={submit}>
      <header>
        <h2 id="import-title">Bring in {plan.file}</h2>
        <p>
          This is how Story Time would split it. Put right anything that isn't. Nothing is made until you say so, and the
          Word document itself never changes.
        </p>
      </header>

      <div class="body">
        <div class="fields">
          <label class="field">
            <span>Title</span>
            <input bind:value={title} required />
          </label>
          <label class="field">
            <span>World</span>
            <select bind:value={world}>
              <option value="">A new one</option>
              {#each app.projects as project (project.slug)}
                <option value={project.slug}>{project.title}</option>
              {/each}
            </select>
          </label>
          <label class="field">
            <span>Form</span>
            <select value={form} onchange={(e) => (chosenForm = e.currentTarget.value)}>
              {#each app.choices?.forms ?? [] as choice (choice.key)}
                <option value={choice.key}>{capitalise(choice.label)}</option>
              {/each}
            </select>
          </label>
          <label class="field">
            <span>Target words</span>
            <input type="number" min="0" step="1000" bind:value={target} placeholder="Default" />
          </label>
        </div>

        {#if plan.kinds.length}
          <section>
            <h3>What divides it</h3>
            {#each plan.kinds as kind (kind.key)}
              <label class="kind">
                <span class="what">
                  <strong>{kind.label}</strong>
                  <span class="muted">
                    {plural(kind.count, kind.examples.length ? "line" : "place")}{kind.examples.length
                      ? `${kind.count > kind.examples.length ? ", such as" : ":"} ${kind.examples.join(", ")}`
                      : ""}
                  </span>
                </span>
                <select value={kind.role} onchange={(e) => setKind(kind, e.currentTarget.value as ImportRole)}>
                  {#each kind.roles as role (role)}
                    <option value={role}>{does(kind, role)}</option>
                  {/each}
                </select>
              </label>
            {/each}
          </section>
        {:else}
          <p class="muted">
            Nothing in it marks out chapters or scenes, so it comes in as one scene. You can divide it once it's here.
          </p>
        {/if}

        <section>
          <h3>How it splits</h3>
          {#if plan.titlePage}
            {@const page = plan.titlePage}
            <div class="row" class:off={!page.wanted}>
              <input
                type="checkbox"
                aria-label="Bring in {page.name}"
                checked={page.wanted}
                onchange={(e) => setWanted(page.at, e.currentTarget.checked)}
              />
              <input class="name" aria-label="Name" value={page.name} onkeydown={onEnter} onchange={(e) => setName(page.at, e.currentTarget.value)} />
              <span class="opening">Kept with the book, outside its contents: {page.opening}</span>
              <span class="count">{formatNumber(page.words)}</span>
              <button type="button" class="btn small" onclick={() => change({ noTitlePage: true })}>Part of the story</button>
            </div>
          {/if}
          {#each plan.parts as part, p (part.start?.at ?? `part ${p}`)}
            {#if part.start}
              {@const start = part.start}
              <div class="row part">
                <input aria-label="Part title" value={part.title} onkeydown={onEnter} onchange={(e) => setTitle(start, e.currentTarget.value)} />
                {@render breakHere(start, "part")}
              </div>
            {/if}
            {#each part.chapters as chapter, c (chapter.start?.at ?? `chapter ${c}`)}
              {@const start = chapter.start}
              <div class="row chapter">
                {#if start}
                  <input
                    aria-label="Chapter title"
                    value={chapter.title ?? ""}
                    placeholder="Chapter {chapter.number}"
                    onkeydown={onEnter}
                    onchange={(e) => setTitle(start, e.currentTarget.value)}
                  />
                {:else}
                  <strong>{chapter.title ?? `Chapter ${chapter.number}`}</strong>
                {/if}
                {@render breakHere(start, "chapter")}
              </div>
              {#each chapter.scenes as scene (scene.at)}
                <div class="row" class:off={!scene.wanted}>
                  <input
                    type="checkbox"
                    aria-label="Bring in {scene.name}"
                    checked={scene.wanted}
                    onchange={(e) => setWanted(scene.at, e.currentTarget.checked)}
                  />
                  <input class="name" aria-label="Scene name" value={scene.name} onkeydown={onEnter} onchange={(e) => setName(scene.at, e.currentTarget.value)} />
                  <span class="opening" title={scene.opening}>{scene.opening}</span>
                  <span class="count">{formatNumber(scene.words)}</span>
                  {@render breakHere(scene.start, "scene")}
                </div>
              {/each}
            {/each}
          {/each}
        </section>

        <section class="notes">
          <h3>What changes on the way</h3>
          <ul>
            {#each plan.notes as note (note)}
              <li>{note}</li>
            {/each}
            <li>Fonts, spacing and page layout stay behind. Bold, italics and footnotes come across.</li>
          </ul>
        </section>
      </div>

      <footer>
        {#if error}
          <p class="error" role="alert">{error}</p>
        {:else}
          <p class="muted" aria-live="polite">
            {plural(plan.scenes, "scene")}, {plural(plan.words, "word")}. They won't count as written today.
          </p>
        {/if}
        {#if past.length}
          <button type="button" class="btn" disabled={busy} onclick={undo}>Undo change</button>
        {/if}
        <button type="button" class="btn" disabled={busy} onclick={close}>Cancel</button>
        <button class="btn primary" disabled={busy || !title.trim() || !plan.scenes}>
          {busy ? "Making it…" : "Make the book"}
        </button>
      </footer>
    </form>
  </div>
</div>

<style>
  .dialog {
    width: min(56rem, 94vw);
    padding: 0;
    overflow: hidden;
  }

  form {
    display: flex;
    flex-direction: column;
    max-height: 88vh;
  }

  header {
    padding: 1.2rem 1.5rem 0.9rem;
    border-bottom: 1px solid var(--line);
  }

  header h2 {
    margin-bottom: 0.3rem;
    overflow-wrap: anywhere;
  }

  header p {
    margin: 0;
    color: var(--text-soft);
  }

  .body {
    display: grid;
    gap: 1.3rem;
    padding: 1rem 1.5rem 1.3rem;
    overflow-y: auto;
  }

  .fields {
    display: grid;
    grid-template-columns: 2fr 1.4fr 1fr 1fr;
    gap: 0.6rem;
  }

  h3 {
    margin-bottom: 0.4rem;
    font-size: 15px;
  }

  .muted {
    color: var(--muted);
  }

  .kind {
    display: flex;
    align-items: center;
    gap: 1rem;
    padding: 0.2rem 0;
  }

  .what {
    display: flex;
    flex: 1;
    gap: 0.6rem;
    min-width: 0;
  }

  .what strong {
    white-space: nowrap;
  }

  .what .muted,
  .opening {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .kind select {
    width: 12rem;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 0.12rem 0 0.12rem 1.4rem;
  }

  .row.chapter,
  .row.part {
    padding: 0.5rem 0 0.12rem;
  }

  .row.chapter > :first-child,
  .row.part > :first-child {
    flex: 1;
    min-width: 0;
    font-weight: 600;
  }

  .row.part > :first-child {
    font-family: var(--serif);
    font-size: 16px;
  }

  /* Names read as text until they're pointed at or being changed. */
  .row input:not([type="checkbox"]):not(:hover):not(:focus) {
    border-color: transparent;
    background: none;
  }

  .row input::placeholder {
    color: var(--text);
    opacity: 1;
  }

  .name {
    flex: 0 0 34%;
    width: 34%;
    text-overflow: ellipsis;
  }

  .opening {
    flex: 1;
    min-width: 0;
    font-family: var(--serif);
    color: var(--muted);
  }

  .count {
    font-size: 12px;
    color: var(--muted);
  }

  .break,
  .small {
    flex: none;
    width: 8.5rem;
    padding: 3px 8px;
    font-size: 12px;
  }

  .off .name,
  .off .opening {
    opacity: 0.45;
    text-decoration: line-through;
  }

  .notes ul {
    margin: 0;
    padding-left: 1.1rem;
    color: var(--text-soft);
    line-height: 1.6;
  }

  footer {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    padding: 0.8rem 1.5rem;
    border-top: 1px solid var(--line);
  }

  footer p {
    flex: 1;
    margin: 0;
  }

  .error {
    color: var(--danger);
  }
</style>
