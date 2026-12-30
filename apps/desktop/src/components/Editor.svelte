<script lang="ts">
  import { onMount, tick, untrack } from "svelte";
  import { createEditor, type ProseEditor } from "../lib/editor";
  import { app, compareVersions, decideVersion, edited, keepMine, otherVersion, takeTheirs } from "../lib/store.svelte";
  import Compare from "./Compare.svelte";

  let host: HTMLDivElement;
  let editor: ProseEditor | undefined;

  onMount(() => {
    editor = createEditor(host, edited);
    return () => editor?.destroy();
  });

  // Typewriter scrolling, in focus mode or always, as Settings says.
  $effect(() => {
    editor?.setTypewriter(app.typewriter === "always" || (app.typewriter === "focus" && app.focus));
  });

  // Load the note whenever a different one is opened (or reloaded from disk).
  $effect(() => {
    void app.docVersion;
    untrack(() => {
      editor?.load(app.doc?.body ?? "");
      if (app.view === "write") void tick().then(() => editor?.focus());
    });
  });

  // Go to words searched for, once the note is loaded and showing.
  $effect(() => {
    const spot = app.goTo;
    if (!spot) return;
    void tick().then(() => {
      app.goTo = null;
      editor?.goTo(spot);
    });
  });

  // A note changed here and on another computer before they synced.
  const other = $derived(otherVersion());
  // Its two versions compared, or any note with an earlier version of it.
  const comparing = $derived(!!app.compare && app.compare.path === app.doc?.path && (!!other || !!app.compare.earlier));
  let choosing = $state(false);

  async function choose(useOther: boolean) {
    choosing = true;
    await decideVersion(useOther);
    choosing = false;
  }

  const kindLabels: Record<string, string> = {
    project: "Overview",
    flow: "Story flow",
    character: "Characters",
    location: "Locations",
    world: "World",
    timeline: "Timeline",
    research: "Research",
    scrap: "Scratchpad",
  };

  const trail = $derived.by(() => {
    const doc = app.doc;
    if (!doc) return "";
    const section = doc.kind === "scene" ? app.tree?.book?.summary.title : kindLabels[doc.kind];
    // Notes outside any project, such as the general scratchpad, have no world to name.
    const parts = [doc.project ? app.tree?.project.title : null, section];
    if (!["project", "flow", "timeline"].includes(doc.kind)) parts.push(doc.title);
    return parts.filter(Boolean).join("  ›  ");
  });
</script>

<section class="writing" class:focus={app.focus}>
  {#if app.saveState === "conflict"}
    <div class="conflict" role="alert">
      <span>This note was changed outside Story Time (by a sync service, say, or on another computer) since you opened it.</span>
      <button class="btn" onclick={takeTheirs}>Use the other version</button>
      <button class="btn primary" onclick={keepMine}>Keep mine</button>
    </div>
  {/if}
  {#if comparing}
    <Compare />
  {:else}
    {#if other && app.saveState !== "conflict"}
      <div class="conflict" role="alert">
        <span title={other.copy ?? undefined}>
          {#if other.copy}
            This note was changed in two places at once, so {other.service ?? "your cloud storage"} kept a second copy of it.
          {:else}
            This note was changed here and on another computer before they synced. Story Time kept this computer's
            version.
          {/if}
        </span>
        <button class="btn" onclick={compareVersions}>Compare the two</button>
        <button class="btn" disabled={choosing} onclick={() => choose(true)}>
          {other.copy ? "Use the copy" : "Use the other version"}
        </button>
        <button class="btn primary" disabled={choosing} onclick={() => choose(false)}>Keep this one</button>
      </div>
    {/if}
    {#if !app.focus}
      <div class="trail">{trail}</div>
    {/if}
  {/if}
  <div class="editor" class:hidden={comparing} bind:this={host}></div>
</section>

<style>
  .writing {
    display: flex;
    flex-direction: column;
    height: 100%;
  }

  .trail {
    flex: none;
    padding: 10px 1.5rem 0;
    font-size: 12px;
    color: var(--muted);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .editor {
    flex: 1;
    min-height: 0;
  }

  .conflict {
    flex: none;
    display: flex;
    align-items: center;
    gap: 0.6rem;
    padding: 8px 1.5rem;
    background: var(--danger-soft);
    border-bottom: 1px solid var(--line);
  }

  .conflict span {
    flex: 1;
  }

  .editor.hidden {
    display: none;
  }
</style>
