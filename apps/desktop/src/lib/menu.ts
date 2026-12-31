/**
 * Makes a `<details>` behave as a menu: it closes on a click or a move of the keyboard's focus anywhere outside it, and
 * on Escape, which puts the focus back on its button. For menus only; a `<details>` that folds part of a page stays open.
 */
export function menu(node: HTMLDetailsElement) {
  const leave = (event: Event) => {
    if (node.open && !node.contains(event.target as Node)) node.open = false;
  };
  const escape = (event: KeyboardEvent) => {
    if (!node.open || event.key !== "Escape") return;
    // Escape closes the menu, and nothing behind it.
    event.preventDefault();
    event.stopPropagation();
    node.open = false;
    node.querySelector("summary")?.focus();
  };
  // Before anything on the page can stop these: the editor and the Board handle clicks and keys of their own.
  document.addEventListener("pointerdown", leave, true);
  document.addEventListener("focusin", leave, true);
  document.addEventListener("keydown", escape, true);
  return {
    destroy() {
      document.removeEventListener("pointerdown", leave, true);
      document.removeEventListener("focusin", leave, true);
      document.removeEventListener("keydown", escape, true);
    },
  };
}
