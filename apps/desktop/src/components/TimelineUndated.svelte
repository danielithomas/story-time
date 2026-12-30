<script lang="ts">
  import { openNote } from "../lib/store.svelte";
  import type { TimelineItem } from "../lib/types";

  /** What can't be placed yet; `books` shows which book each scene is in. */
  let { items, books = false }: { items: TimelineItem[]; books?: boolean } = $props();
</script>

{#snippet reason(text: string)}{#each text.split("`") as piece, i (i)}{#if i % 2}<code>{piece}</code>{:else}{piece}{/if}{/each}{/snippet}

{#if items.length}
  <section>
    <h2>Not on the timeline yet</h2>
    <p class="muted">
      Give a scene a time in the inspector's When: “Year 3, day 12”, “the next morning”, “three days after the landing”.
      Events go in the timeline note, one a line: “- Year 3, day 12: the landing”.
    </p>
    <ul>
      {#each items as item, i (i)}
        <li>
          <button class="link" onclick={() => openNote(item.path)}>{item.name}</button
          >{#if item.kind === "event"}{" "}<span class="muted">(timeline note)</span>{:else if books}{" "}<span
              class="muted">({item.bookTitle})</span
            >{/if}{#if item.when}{" "}<span class="quote">“{item.when}”</span>{/if}<span class="muted"
            >: {@render reason(item.reason ?? "")}</span
          >
        </li>
      {/each}
    </ul>
  </section>
{/if}

<style>
  h2 {
    font-size: 16px;
    margin: 0 0 0.6rem;
  }

  p {
    margin: 0;
  }

  ul {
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
    text-align: left;
    text-decoration: underline;
    text-underline-offset: 2px;
  }

  code {
    font-family: var(--mono);
    font-size: 12px;
  }
</style>
