import type { KeyboardEvent as ReactKeyboardEvent } from "react";

const ROW_SELECTOR = "[data-list-row]";

function visibleRows(container: HTMLElement): HTMLElement[] {
  return Array.from(container.querySelectorAll<HTMLElement>(ROW_SELECTOR)).filter(
    (el) => el.offsetParent !== null,
  );
}

export function focusListRow(container: HTMLElement | null, targetIndex = 0) {
  if (!container) return;
  const rows = visibleRows(container);
  if (rows.length === 0) return;
  const clamped = Math.max(0, Math.min(rows.length - 1, targetIndex));
  const row = rows[clamped];
  for (const item of rows) item.tabIndex = item === row ? 0 : -1;
  row.focus();
  row.scrollIntoView({ block: "nearest" });
}

export function focusListRowById(container: HTMLElement | null, id: string) {
  if (!container) return;
  const rows = visibleRows(container);
  const match = rows.find((el) => el.dataset.rowId === id);
  if (!match) return;
  for (const item of rows) item.tabIndex = item === match ? 0 : -1;
  match.focus();
  match.scrollIntoView({ block: "nearest" });
}

/**
 * Jump straight from a page's search input into the first visible list row on
 * ArrowDown (respecting IME composition).
 */
export function handleSearchArrowDown(
  event: ReactKeyboardEvent<HTMLInputElement>,
  container: HTMLElement | null,
) {
  if (
    event.key !== "ArrowDown" ||
    event.defaultPrevented ||
    event.nativeEvent.isComposing ||
    event.keyCode === 229 ||
    event.altKey ||
    event.ctrlKey ||
    event.metaKey
  ) {
    return;
  }
  if (!container || visibleRows(container).length === 0) return;
  event.preventDefault();
  focusListRow(container, 0);
}

/**
 * Shared roving-focus keyboard navigation for desktop lists (Nodes, Rules,
 * Connections, Subscriptions).
 *
 * - ArrowDown / ArrowUp (and j / k when the row itself is focused) step rows
 * - Home / End jump to ends
 * - Esc inside a row's action button returns focus to the row; Esc on the row blurs it
 * - Enter / Space / Backspace / Delete fire row shortcuts only when the row itself is focused
 * - Alt+ArrowUp / Alt+ArrowDown reorder rows when onAltMove is supplied
 */
export function handleListKeyDown(
  event: ReactKeyboardEvent<HTMLElement>,
  options?: {
    onEnter?: (row: HTMLElement, index: number) => void;
    onSpace?: (row: HTMLElement, index: number) => void;
    onDelete?: (row: HTMLElement, index: number) => void;
    onAltMove?: (row: HTMLElement, index: number, direction: -1 | 1) => void;
  },
) {
  if (
    event.defaultPrevented ||
    event.nativeEvent.isComposing ||
    event.keyCode === 229 ||
    event.metaKey ||
    event.ctrlKey
  ) {
    return;
  }
  const target = event.target as HTMLElement | null;
  if (!target) return;
  if (
    target.tagName === "INPUT" ||
    target.tagName === "TEXTAREA" ||
    target.tagName === "SELECT" ||
    target.isContentEditable
  ) {
    return;
  }

  const container = event.currentTarget;
  const currentRow = target.closest<HTMLElement>(ROW_SELECTOR);
  const rows = visibleRows(container);
  if (rows.length === 0) return;

  const index = currentRow ? rows.indexOf(currentRow) : -1;

  if (
    event.altKey &&
    (event.key === "ArrowUp" || event.key === "ArrowDown") &&
    currentRow &&
    index >= 0 &&
    options?.onAltMove
  ) {
    event.preventDefault();
    options.onAltMove(currentRow, index, event.key === "ArrowUp" ? -1 : 1);
    return;
  }
  if (event.altKey) return;

  const moveTo = (nextIndex: number) => {
    const clamped = Math.max(0, Math.min(rows.length - 1, nextIndex));
    const nextRow = rows[clamped];
    if (!nextRow) return;
    for (const row of rows) row.tabIndex = row === nextRow ? 0 : -1;
    nextRow.focus();
    nextRow.scrollIntoView({ block: "nearest" });
  };

  if (event.key === "ArrowDown" || (event.key === "j" && target === currentRow)) {
    event.preventDefault();
    moveTo(index < 0 ? 0 : index + 1);
    return;
  }
  if (event.key === "ArrowUp" || (event.key === "k" && target === currentRow)) {
    event.preventDefault();
    moveTo(index <= 0 ? 0 : index - 1);
    return;
  }
  if (event.key === "Home" && currentRow) {
    event.preventDefault();
    moveTo(0);
    return;
  }
  if (event.key === "End" && currentRow) {
    event.preventDefault();
    moveTo(rows.length - 1);
    return;
  }
  if (event.key === "Escape" && currentRow) {
    event.preventDefault();
    if (target === currentRow) {
      currentRow.blur();
    } else {
      currentRow.focus();
    }
    return;
  }

  if (!currentRow || target !== currentRow || index < 0) return;

  if (event.key === "Enter" && options?.onEnter) {
    event.preventDefault();
    options.onEnter(currentRow, index);
  } else if (event.key === " " && options?.onSpace) {
    event.preventDefault();
    options.onSpace(currentRow, index);
  } else if (
    (event.key === "Backspace" || event.key === "Delete") &&
    options?.onDelete
  ) {
    event.preventDefault();
    options.onDelete(currentRow, index);
  }
}
