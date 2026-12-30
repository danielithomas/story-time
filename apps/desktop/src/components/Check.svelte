<script lang="ts">
  import { api } from "../lib/api";
  import {
    addNote,
    addOtherName,
    allNotes,
    app,
    ignoreSuggestions,
    openInProject,
    openNote,
    renameNote,
    toast,
    toastError,
  } from "../lib/store.svelte";
  import type { BibleKind, CheckedScene, CheckReport, Suggestion, TimeConflict } from "../lib/types";

  /** What an ignored suggestion was, by its kind. */
  const KINDS: Record<string, string> = {
    "two-places": "Time",
    "before-birth": "Time",
    "after-death": "Time",
    "no-note": "No note",
    "ambiguous-link": "Link",
    "alias-link": "Link",
    "broken-entry": "Listed",
    repeated: "Listed twice",
    "not-on-page": "Not on the page",
    spelling: "Spelling",
    "file-name": "File name",
    drifted: "File name",
    "no-status": "No status",
    "no-synopsis": "No synopsis",
    empty: "Empty scene",
  };

  let report = $state<CheckReport | null>(null);

  async function run() {
    if (!app.slug) return;
    try {
      report = await api.checkProject(app.slug);
    } catch (error) {
      toastError(error);
    }
  }

  $effect(() => {
    void app.slug;
    void run();
  });

  /** Opens a note by name, if the project has one. */
  function noteNamed(name: string) {
    return app.tree ? allNotes(app.tree).find((note) => note.name === name) : undefined;
  }

  async function create(kind: BibleKind, name: string) {
    await addNote(kind, name);
    await run();
  }

  /** Makes a flagged spelling one of the note's other names, so it's no longer flagged. */
  async function accept(note: string, word: string) {
    await addOtherName(note, word);
    await run();
  }

  /** Gives a note's file the name it should have, updating every link to it. */
  async function fixName(path: string) {
    if (await renameNote(path, null)) await run();
  }

  /** Stops suggesting these, for good unless the writer changes their mind; or with `ignore` false, starts again. */
  async function setIgnored(suggestions: Suggestion[], ignore: boolean) {
    const slug = app.slug;
    if (!slug || !(await ignoreSuggestions(slug, suggestions, ignore))) return;
    if (app.slug === slug) await run();
    if (!ignore) return;
    const undo = async () => {
      if ((await ignoreSuggestions(slug, suggestions, false)) && app.slug === slug) await run();
    };
    const what = suggestions.length === 1 ? "that" : "those";
    toast(`Story Time won't mention ${what} again.`, { label: "Undo", run: () => void undo() });
  }

  const clean = $derived(
    !!report &&
      !report.conflicts.length &&
      !report.copies.length &&
      !report.undocumented.length &&
      !report.ambiguousLinks.length &&
      !report.aliasLinks.length &&
      !report.brokenEntries.length &&
      !report.repeated.length &&
      !report.notOnPage.length &&
      !report.nearMisses.length &&
      !report.misnamed.length &&
      !report.drifted.length &&
      !report.withoutStatus.length &&
      !report.withoutSynopsis.length &&
      !report.emptyScenes.length &&
      !report.unreadable.length,
  );
</script>

{#snippet links(names: string[])}
  {#each names as name, i (name)}
    {@const note = noteNamed(name)}
    {#if note}
      <button class="link" onclick={() => openNote(note.path)}>{note.title}</button>{:else}{name}{/if}{#if i < names.length - 1},&nbsp;{/if}
  {/each}
{/snippet}

{#snippet ignoring(suggestions: Suggestion[], label = "Ignore")}
  <button class="btn" title="Don't mention this again" onclick={() => setIgnored(suggestions, true)}>{label}</button>
{/snippet}

{#snippet sceneAt(scene: TimeConflict["scenes"][number])}
  <button class="link" onclick={() => openInProject(scene.path)}>{scene.title}</button>
{/snippet}

<div class="view">
  <header>
    <h1>World bible check</h1>
    <p class="muted">
      Gaps between what this world's scenes mention and what its notes document, and times and contents that don't
      match. These are only suggestions: if you meant it, or it's part of the plot, choose Ignore and it won't come up
      again.
    </p>
    <button class="btn" onclick={run}>Check again</button>
  </header>

  {#if report}
    {#if clean}
      <p class="clean">Nothing to report.</p>
    {/if}

    {#if report.copies.length}
      <section>
        <h2>Notes with two versions</h2>
        <p class="muted">Changed in two places at once, so your cloud storage kept a second copy. It isn't counted or exported.</p>
        <ul>
          {#each report.copies as item (item.copy)}
            <li>
              <strong>{item.title}</strong> <span class="muted">{item.copy}</span>
              <span class="actions"><button class="btn" onclick={() => openInProject(item.note)}>Choose…</button></span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if report.conflicts.length}
      <section>
        <h2>Times that seem to disagree</h2>
        <p class="muted">Going by each scene's point of view, and the births and deaths in the timeline note.</p>
        <ul>
          {#each report.conflicts as item (item.ignore.kind + item.ignore.about.join())}
            <li>
              <span class="said">
                {#if item.kind === "two-places"}
                  <button class="link" onclick={() => openInProject(item.note)}>{item.character}</button> seems to be in two
                  places at once:
                  {#each item.scenes as scene, i (scene.path)}{i ? " and " : ""}{@render sceneAt(scene)}{scene.location
                      ? ` (${scene.location})`
                      : ""}{/each}
                  <span class="muted">· {item.scenes[0].at}</span>
                {:else}
                  {@render sceneAt(item.scenes[0])} seems to be told by
                  <button class="link" onclick={() => openInProject(item.note)}>{item.character}</button>
                  {item.kind === "before-birth" ? "before their birth" : "after their death"}
                  <span class="muted">
                    · {item.scenes[0].at}, {item.kind === "before-birth" ? "born" : "died"}
                    {item.turn}
                  </span>
                {/if}
              </span>
              <span class="actions">{@render ignoring([item.ignore])}</span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if report.undocumented.length}
      <section>
        <h2>Linked, but no note yet</h2>
        <p class="muted">Names in <code>[[links]]</code> with no note by that name. Create one to start its entry.</p>
        <ul>
          {#each report.undocumented as item (item.name)}
            <li>
              <strong>{item.name}</strong>
              <span class="muted">in {@render links(item.sources)}</span>
              <span class="actions">
                <button class="btn" onclick={() => create("character", item.name)}>+ Character</button>
                <button class="btn" onclick={() => create("location", item.name)}>+ Location</button>
                <button class="btn" onclick={() => create("world", item.name)}>+ World</button>
                {@render ignoring([item.ignore])}
              </span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#each [
      {
        title: "Links that could mean more than one note",
        about: "Several notes share the file name, so Obsidian may open the wrong one.",
        items: report.ambiguousLinks,
      },
      {
        title: "Links Obsidian can't follow",
        about: "They name a note by its name rather than its file name. Story Time follows them; Obsidian doesn't.",
        items: report.aliasLinks,
      },
      {
        title: "Listed, but not a book or scene here",
        about: "Entries in a world's list of books or a book's contents that don't link to one of its books or scenes.",
        items: report.brokenEntries,
      },
    ] as group (group.title)}
      {#if group.items.length}
        <section>
          <h2>{group.title}</h2>
          <p class="muted">{group.about}</p>
          <ul>
            {#each group.items as item (item.name)}
              <li>
                <code>[[{item.name}]]</code>
                <span class="muted">in {@render links(item.sources)}</span>
                <span class="actions">{@render ignoring([item.ignore])}</span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/each}

    {#if report.notOnPage.length}
      <section>
        <h2>Documented, but not on the page yet</h2>
        <p class="muted">No scene mentions the name, title or any alias.</p>
        <ul>
          {#each report.notOnPage as item (item.name)}
            <li>
              <span class="kind">{item.kind}</span>
              {@render links([item.name])}
              <span class="actions">{@render ignoring([item.ignore])}</span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if report.nearMisses.length}
      <section>
        <h2>Spellings close to a world-bible name</h2>
        <p class="muted">
          Typos in invented names slip past a spellchecker. Fix them in the scene; if a spelling is meant, such as a
          nickname, add it to the note's other names.
        </p>
        <ul>
          {#each report.nearMisses as item (item.word + item.term)}
            <li>
              <strong>{item.word}</strong>
              <span class="muted">
                {item.caseOnly ? "capitalised unlike" : "close to"}
                <button class="link" onclick={() => openNote(item.note)}>{item.term}</button>{item.term === item.name
                  ? ""
                  : ` (${item.name})`} · in {@render links(item.scenes)}
              </span>
              <span class="actions">
                {#if !item.caseOnly}
                  <button class="btn" onclick={() => accept(item.note, item.word)}>Add to {item.name}'s other names</button>
                {/if}
                {@render ignoring([item.ignore])}
              </span>
            </li>
          {/each}
        </ul>
      </section>
    {/if}

    {#each [
      { title: "Listed more than once in the contents", scenes: report.repeated },
      { title: "Scenes without a status", scenes: report.withoutStatus },
      { title: "Scenes without a synopsis", scenes: report.withoutSynopsis },
      { title: "Empty scenes", scenes: report.emptyScenes },
    ] as { title: string; scenes: CheckedScene[] }[] as group (group.title)}
      {#if group.scenes.length}
        <section>
          <div class="heading">
            <h2>{group.title}</h2>
            {#if group.scenes.length > 1}
              <span class="actions">{@render ignoring(group.scenes.map((scene) => scene.ignore), "Ignore all")}</span>
            {/if}
          </div>
          <ul class="scenes">
            {#each group.scenes as scene, i (scene.path + i)}
              <li>
                <button class="link" onclick={() => openInProject(scene.path)}>{scene.title}</button>
                <span class="actions">{@render ignoring([scene.ignore])}</span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/each}

    {#each [
      { title: "Names that aren't kebab-case", items: report.misnamed },
      { title: "File names that no longer match the note's name", items: report.drifted },
    ] as group (group.title)}
      {#if group.items.length}
        <section>
          <h2>{group.title}</h2>
          <ul>
            {#each group.items as item (item.path)}
              <li>
                <strong>{item.path}</strong> <span class="muted">rename to {item.to}</span>
                <span class="actions">
                  {#if item.note}
                    {@const note = item.note}
                    <button class="btn" onclick={() => fixName(note)}>Rename</button>
                  {/if}
                  {@render ignoring([item.ignore])}
                </span>
              </li>
            {/each}
          </ul>
        </section>
      {/if}
    {/each}

    {#if report.unreadable.length}
      <section>
        <h2>Files that couldn't be read</h2>
        <p class="muted">There's a mistake in them: for a note, in the properties at its top.</p>
        <ul>
          {#each report.unreadable as item (item.path)}
            <li><strong>{item.path}</strong> <span class="muted">{item.error}</span></li>
          {/each}
        </ul>
      </section>
    {/if}

    {#if report.ignored.length}
      <details class="ignored">
        <summary>Ignored ({report.ignored.length})</summary>
        <ul>
          {#each report.ignored as item (item.ignore.kind + item.ignore.about.join())}
            <li>
              <span class="kind">{KINDS[item.ignore.kind] ?? "Other"}</span>
              <span class="said">{item.what}</span>
              <span class="actions">
                <button class="btn" onclick={() => setIgnored([item.ignore], false)}>Stop ignoring</button>
              </span>
            </li>
          {/each}
        </ul>
      </details>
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
    max-width: 900px;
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
    margin-bottom: 0.3rem;
  }

  .heading {
    display: flex;
    align-items: center;
  }

  p {
    margin: 0;
  }

  ul {
    list-style: none;
    padding: 0;
    margin: 0.6rem 0 0;
    display: grid;
    gap: 0.4rem;
  }

  li {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 0.6rem;
  }

  /* Whole sentences wrap inside their own box, so the buttons stay beside them. */
  .said {
    flex: 1;
    min-width: 16rem;
  }

  .scenes {
    grid-template-columns: repeat(auto-fill, minmax(18rem, 1fr));
    column-gap: 2.5rem;
  }

  .ignored summary {
    cursor: pointer;
    color: var(--muted);
  }

  .actions {
    display: flex;
    gap: 0.3rem;
    margin-left: auto;
  }

  .actions .btn {
    font-size: 12px;
    padding: 2px 8px;
  }

  .kind {
    font-size: 11px;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    min-width: 5.5rem;
  }

  .ignored .kind {
    min-width: 8.5rem;
  }

  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .clean {
    font-family: var(--serif);
    font-size: 18px;
  }

  code {
    font-family: var(--mono);
    font-size: 12px;
  }
</style>
