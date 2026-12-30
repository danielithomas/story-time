<script lang="ts">
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { api } from "../lib/api";
  import {
    app,
    chooseBookshelfPlace,
    chooseVault,
    chooseWord,
    cloneBookshelf,
    openFolder,
    setUpPendingFolder,
    startBookshelf,
    toastError,
    upgradeVault,
  } from "../lib/store.svelte";
  import type { ShelfPlace } from "../lib/types";

  /** GitHub's page for a new repository, filled in. Any other service's address works as well. */
  const NEW_ON_GITHUB = "https://github.com/new?name=stories&visibility=private";

  let upgrading = $state(false);
  let title = $state("");
  let example = $state(true);
  let inWord = $state(false);
  let busy = $state(false);
  let error = $state("");
  let address = $state("");

  /** Where a new bookshelf can go, and which is chosen. The last is only on this computer. */
  let places = $state<ShelfPlace[]>([]);
  let chosen = $state(0);
  let found = $state<ShelfPlace[] | null>(null);
  const git = $derived(!!address.trim());
  const here = $derived(places.length - 1);

  // Looked for afresh each time, as a cloud folder may have turned up since. An address typed
  // before going back is forgotten: hidden away under Advanced, it would still turn git on.
  $effect(() => {
    void app.starting;
    void app.opening;
    address = "";
    error = "";
    api.startingPlaces().then(
      (looked) => {
        places = looked.places;
        found = looked.bookshelves;
        chosen = 0;
      },
      (e) => {
        found = [];
        toastError(e);
      },
    );
  });

  // Git and a cloud service don't mix, so git's copy stays on this computer.
  $effect(() => {
    if (git && places[chosen]?.service) chosen = here;
  });

  function back() {
    app.starting = false;
    app.opening = false;
  }

  async function changeFolder() {
    const folder = places[here].folder;
    const picked = await chooseBookshelfPlace(folder.slice(0, Math.max(folder.search(/[\\/][^\\/]*$/), 1)));
    if (!picked) return;
    try {
      places[here] = await api.folderForBookshelf(picked);
      chosen = here;
      error = "";
    } catch (e) {
      error = String(e);
    }
  }

  /** Runs a form's action, with its errors shown in the form. */
  async function submit(event: SubmitEvent, action: () => Promise<void>) {
    event.preventDefault();
    busy = true;
    error = "";
    try {
      await action();
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }

  /** A book already begun in Word is made from the document, once there's a bookshelf to put it on. */
  async function start() {
    const begun = title;
    const how = { folder: places[chosen].folder, title: inWord ? "" : title, example, address: address.trim() || null };
    const wantsWord = inWord;
    const started = await startBookshelf(how);
    if (started && wantsWord) await chooseWord(begun);
  }

  /** Copies the bookshelf beside where a new one would go, named after its repository. */
  const copy = () => cloneBookshelf(address, places[here].folder.replace(/[\\/][^\\/]*$/, ""));

  async function upgrade() {
    upgrading = true;
    await upgradeVault();
    upgrading = false;
  }

  /** What goes before item `i` of `n` in a list: nothing, a comma, or "and". */
  const separator = (i: number, n: number) => (i === 0 ? "" : i === n - 1 ? " and " : ", ");

  function focus(node: HTMLInputElement) {
    node.focus();
  }
</script>

{#snippet gitAddress()}
  <label class="field">
    <span>Address</span>
    <input bind:value={address} placeholder="https://github.com/you/stories.git" spellcheck="false" />
  </label>
{/snippet}

<div class="welcome">
  <div class="column">
    {#if app.pendingFolder}
      {@const folder = app.pendingFolder}
      <h1>Set up {folder.name}?</h1>
      <p class="lead">{folder.name} already holds other files.</p>
      <p class="muted">
        To use it as a bookshelf, Story Time adds
        {#if folder.adds.length}
          {#each folder.adds as add, i (add)}{separator(i, folder.adds.length)}<code>{add}</code>{/each}
        {:else}
          its settings
        {/if}
        to it. Everything already there stays as it is. If this isn't the folder you meant, cancel and choose another.
      </p>
      <div class="actions">
        <button class="btn primary" onclick={setUpPendingFolder}>Set it up</button>
        <button class="btn" onclick={() => (app.pendingFolder = null)}>Cancel</button>
      </div>
    {:else if app.starting}
      <form onsubmit={(event) => submit(event, start)}>
        <h1>Start writing</h1>
        <label class="field">
          <span>What are you writing?</span>
          <input class="title" bind:value={title} use:focus placeholder="A working title" />
        </label>
        <p class="hint">You can change it later, or leave it empty if you don't know yet.</p>
        <label class="check">
          <input type="checkbox" bind:checked={inWord} />
          <span>I've already begun it in Word. Bring in the document next.</span>
        </label>

        <fieldset>
          <legend>Where should your writing live?</legend>
          {#each places as place, i (i)}
            {@const clash = git && !!place.service && i !== here}
            <div class="choice" class:chosen={chosen === i} class:off={clash}>
              <label>
                <input type="radio" name="place" value={i} bind:group={chosen} disabled={clash} />
                <span class="what">
                  <strong>{i === here ? "A folder on this computer" : place.service}</strong>
                  <span class="muted">
                    {#if clash}
                      Not with git: {place.service} can damage it while copying.
                    {:else if place.service}
                      {i === here ? `It's in ${place.service}, so it's kept` : "Kept"} online too, and on your other computers
                      that use {place.service}.
                    {:else if git}
                      Synced through your git repository, with a daily backup on this computer.
                    {:else}
                      Only here, with a daily backup on this computer.
                    {/if}
                  </span>
                  <code title={place.folder}>{place.shown}</code>
                </span>
              </label>
              {#if i === here}
                <button type="button" class="btn" onclick={changeFolder}>Change…</button>
              {/if}
            </div>
          {/each}
        </fieldset>

        <details>
          <summary>Advanced: sync with git{git ? ` (${address.trim()})` : ""}</summary>
          <div class="more">
            <p class="muted">
              Git keeps every version of your writing, and syncs it through a private repository on GitHub, GitLab,
              Codeberg or your own server. It must be installed and signed in on this computer. Paste the repository's
              address: if it already holds your bookshelf, Story Time opens that.
            </p>
            {@render gitAddress()}
            <button type="button" class="link" onclick={() => openUrl(NEW_ON_GITHUB).catch(toastError)}>
              Create one on GitHub
            </button>
          </div>
        </details>

        <label class="check">
          <input type="checkbox" bind:checked={example} />
          <span>Add an example book that explains how Story Time works. Delete it when you're done.</span>
        </label>
        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}
        <div class="actions">
          <button class="btn primary" disabled={busy || !places.length}>{busy ? "Setting up…" : "Start writing"}</button>
          <button type="button" class="btn" disabled={busy} onclick={back}>Back</button>
        </div>
      </form>
    {:else if app.opening}
      <form onsubmit={(event) => submit(event, copy)}>
        <h1>Open my bookshelf</h1>
        {#if !found}
          <p class="muted">Looking…</p>
        {:else if found.length}
          <p class="lead">Found on this computer:</p>
          <div class="found">
            {#each found as shelf (shelf.folder)}
              <button type="button" class="choice" disabled={busy} onclick={() => openFolder(shelf.folder)}>
                <span class="what">
                  <strong>{shelf.name}</strong>
                  <span class="muted">{shelf.service ? `In ${shelf.service}` : "On this computer"}</span>
                  <code title={shelf.folder}>{shelf.shown}</code>
                </span>
              </button>
            {/each}
          </div>
        {:else}
          <p class="lead">None found in the usual places.</p>
          <p class="muted">
            If yours is in OneDrive, Dropbox or the like, check that it's signed in here and has finished copying. Or
            choose the folder yourself.
          </p>
        {/if}

        <details>
          <summary>Advanced: copy it with git</summary>
          <div class="more">
            <p class="muted">
              For a bookshelf that syncs through a repository on GitHub, GitLab, Codeberg or your own server. Its
              address is in Settings on your other computer.
            </p>
            {@render gitAddress()}
            <button class="btn" disabled={busy || !git || !places.length}>{busy ? "Copying…" : "Copy it here"}</button>
          </div>
        </details>

        {#if error}
          <p class="error" role="alert">{error}</p>
        {/if}
        <div class="actions">
          <button type="button" class="btn" disabled={busy} onclick={chooseVault}>Choose a folder…</button>
          <button type="button" class="btn" disabled={busy} onclick={back}>Back</button>
        </div>
      </form>
    {:else if app.vault?.needsUpgrade}
      <h1>Upgrade {app.vault.name}</h1>
      <p class="lead">This bookshelf is laid out the way story-time 0.1 did it.</p>
      <p class="muted">
        Story Time can rearrange it for this version: lower-case file names, and in each project, its
        characters, places and world notes in a world bible and its chapters as the scenes of a book. Your
        writing stays as it is. The whole bookshelf is copied into <code>.story-time/backups</code> first.
      </p>
      <div class="actions">
        <button class="btn primary" disabled={upgrading} onclick={upgrade}>
          {upgrading ? "Upgrading…" : "Upgrade"}
        </button>
        <button class="btn" disabled={upgrading} onclick={() => (app.opening = true)}>Open another bookshelf</button>
      </div>
    {:else}
      <h1>Story Time</h1>
      <p class="lead">A quiet place to write.</p>
      <p class="muted">
        Your writing is kept on a bookshelf: a folder of your own, holding ordinary files that other programs can open
        too. Nothing is locked in.
      </p>
      <div class="actions">
        <button class="btn" class:primary={!found?.length} onclick={() => (app.starting = true)}>Start writing</button>
        <button class="btn" class:primary={!!found?.length} onclick={() => (app.opening = true)}>Open my bookshelf</button>
      </div>
    {/if}
  </div>
</div>

<style>
  .welcome {
    height: 100%;
    display: grid;
    place-items: center;
    padding: 2rem;
    overflow-y: auto;
    background: var(--paper);
  }

  .column,
  form {
    display: grid;
    justify-items: start;
    gap: 0.9rem;
    width: min(34rem, 100%);
  }

  form {
    justify-items: stretch;
  }

  h1 {
    font-size: 40px;
  }

  p {
    margin: 0;
    line-height: 1.6;
  }

  .lead {
    font-family: var(--serif);
    font-size: 20px;
    color: var(--text-soft);
  }

  .title {
    font-family: var(--serif);
    font-size: 18px;
  }

  fieldset {
    display: grid;
    gap: 0.4rem;
    min-width: 0;
    margin: 0;
    padding: 0;
    border: none;
  }

  legend {
    padding: 0 0 0.4rem;
    font-size: 12px;
    color: var(--muted);
  }

  .choice {
    display: flex;
    align-items: center;
    gap: 0.6rem;
    width: 100%;
    padding: 0.6rem 0.8rem;
    text-align: left;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: none;
  }

  .choice.chosen,
  button.choice:hover {
    border-color: var(--accent);
  }

  .choice.off {
    opacity: 0.6;
  }

  .choice label {
    display: flex;
    flex: 1;
    align-items: baseline;
    gap: 0.6rem;
    min-width: 0;
  }

  .choice input {
    width: auto;
  }

  .what {
    display: grid;
    flex: 1;
    gap: 0.15rem;
    min-width: 0;
    font-size: 13px;
  }

  .what strong {
    font-size: 14px;
  }

  .what code {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 12px;
    color: var(--text-soft);
  }

  .found {
    display: grid;
    gap: 0.4rem;
  }

  summary {
    width: fit-content;
    font-size: 13px;
    color: var(--text-soft);
    cursor: pointer;
  }

  .more {
    display: grid;
    justify-items: start;
    gap: 0.6rem;
    padding: 0.6rem 0 0.2rem 1rem;
    font-size: 13px;
  }

  .more .field {
    width: 100%;
  }

  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--accent);
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  .hint {
    margin-top: -0.4rem;
    font-size: 12px;
    color: var(--muted);
  }

  .check {
    display: flex;
    align-items: baseline;
    gap: 0.5rem;
    font-size: 14px;
  }

  .error {
    color: var(--danger);
  }

  .actions {
    display: flex;
    gap: 0.6rem;
    margin-top: 0.8rem;
  }

  .actions .btn {
    padding: 8px 16px;
  }
</style>
