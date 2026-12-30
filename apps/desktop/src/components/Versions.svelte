<script lang="ts">
  import { api } from "../lib/api";
  import { capitalise, formatNumber, plural, when } from "../lib/format";
  import { app, compareEarlier } from "../lib/store.svelte";
  import type { NoteVersion } from "../lib/types";

  let { path }: { path: string } = $props();

  let open = $state(false);
  let versions = $state<NoteVersion[] | null>(null);
  let failed = $state("");
  /** Whether this computer backs up by itself, looked up when there's nothing to show. */
  let backsUp = $state(true);

  // Another note starts closed. The same one looks again when it's saved or reloaded.
  let shown = "";
  $effect(() => {
    void app.doc?.hash;
    if (path !== shown) {
      shown = path;
      open = false;
      versions = null;
    }
    if (open) void look(path);
  });

  async function look(note: string) {
    failed = "";
    try {
      const found = await api.noteVersions(note);
      if (!found.length) backsUp = (await api.settings()).backup;
      if (note === path) versions = found;
    } catch (error) {
      if (note === path) failed = String(error);
    }
  }

  /** "1,204 words, 96 fewer than now" */
  function size(version: NoteVersion) {
    const more = version.words - app.docWords;
    const difference = more === 0 ? "as many as now" : `${formatNumber(Math.abs(more))} ${more > 0 ? "more" : "fewer"} than now`;
    return `${plural(version.words, "word")}, ${difference}`;
  }

  const isCompared = (version: NoteVersion) =>
    app.compare?.earlier?.day === version.day && app.compare.earlier.place === version.place;
</script>

<details bind:open>
  <summary>Earlier versions</summary>
  {#if failed}
    <p class="muted">{failed}</p>
  {:else if !versions}
    <p class="muted">Looking…</p>
  {:else if !versions.length}
    <p class="muted">
      {#if backsUp}
        Nothing earlier yet. Story Time backs up your bookshelf once a day, and when you close it. Once you change this
        note after that, the version from before shows here.
      {:else}
        Nothing here: this computer's automatic backups are off.
        <button class="link" onclick={() => (app.view = "settings")}>Turn them on in Settings</button>
      {/if}
    </p>
  {:else}
    <p class="muted">From your daily backups. Choose one to see what changed and bring any of it back.</p>
    <ul>
      {#each versions as version (version.day)}
        <li>
          <button class:active={isCompared(version)} onclick={() => compareEarlier(version)}>
            <span>{capitalise(when(version.changed))}</span>
            <span class="size">{size(version)}</span>
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</details>

<style>
  details {
    padding-top: 0.8rem;
    border-top: 1px solid var(--line);
  }

  summary {
    cursor: pointer;
    color: var(--text-soft);
  }

  p {
    margin: 0.5rem 0 0;
    font-size: 12px;
  }

  ul {
    margin: 0.4rem -0.5rem 0;
    padding: 0;
    list-style: none;
  }

  li button {
    display: grid;
    width: 100%;
    padding: 5px 0.5rem;
    border: none;
    border-radius: 6px;
    background: none;
    text-align: left;
  }

  li button:hover {
    background: var(--panel);
  }

  li button.active {
    background: var(--accent-soft);
  }

  .link {
    padding: 0;
    border: none;
    background: none;
    color: var(--accent);
    text-align: left;
  }

  .link:hover {
    text-decoration: underline;
  }

  .size {
    font-size: 12px;
    color: var(--muted);
  }
</style>
