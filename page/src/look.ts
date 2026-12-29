// How the user has arranged the page. The program keeps it for each project, because the page can have another address the next time.
import { ask } from "./api";

export interface ColumnsLook { order?: string[]; hidden?: string[]; widths?: Record<string, number>; pinned?: string[] }
export interface KeptTab { kind: "table" | "structure" | "about" | "changes" | "question" | "overview"; db: string; table?: string; text?: string; name?: string; filter?: string; find?: string; sort?: string | null; down?: boolean }
export interface Asked { text: string; time: number; name?: string }
export interface Look {
  theme?: "light" | "dark"; left?: number; side?: number; editor?: number; /** Whether rows that are gone aren't shown among the others. */ noGone?: boolean; /** Whether a comparison leaves out columns that are the same everywhere. */ onlyDifferent?: boolean; /** Plans as the database says them. */ planAsText?: boolean;
  columns?: Record<string, ColumnsLook>; tabs?: KeptTab[]; tab?: number; open?: string[]; filters?: Record<string, string[]>; asked?: Record<string, Asked[]>;
}
export let look: Look = {};
export async function readLook() {
  // Without it, everything is where it is at first. That is no reason to stop.
  try { look = await ask<Look>("look"); } catch { look = {}; }
}

let waiting: ReturnType<typeof setTimeout> | undefined, last = "";
/** Keeps it soon. Many small changes, as while a column is dragged, are written once. */
export function keep() {
  clearTimeout(waiting);
  waiting = setTimeout(write, 400);
}
function write() {
  waiting = undefined;
  const kept = forTheDisk(), text = JSON.stringify(kept);
  if (text === last) return;
  last = text;
  void ask("keep", { look: kept }).catch(() => { /* It is only comfort. */ });
}
/** Filters and questions can hold somebody's name or address. Those about production stay in this page, and never reach the disk. */
let isPrivate: (database: string) => boolean = () => true;
export const setPrivate = (f: typeof isPrivate) => { isPrivate = f; };
function forTheDisk(): Look {
  const some = <T>(all: Record<string, T> | undefined, keep: (id: string, x: T) => boolean) => all && Object.fromEntries(Object.entries(all).filter(([id, x]) => keep(id, x)));
  const open = (id: string) => !isPrivate(id.split("\n")[0]!);
  return { ...look, tabs: look.tabs?.filter((t) => open(t.db)), open: look.open?.filter(open), filters: some(look.filters, open), asked: some(look.asked, open), columns: some(look.columns, (_, x) => Object.keys(x).length > 0) };
}
/** Before the page goes, nothing may wait any more. */
export const keepNow = () => { if (waiting) { clearTimeout(waiting); write(); } };

export const columnsLook = (id: string): ColumnsLook => ((look.columns ??= {})[id] ??= {});
/** Puts something at the front of a short list of what was used last. */
export function used(all: Record<string, string[]>, id: string, text: string, most = 12) {
  if (text.trim()) all[id] = [text, ...(all[id] ?? []).filter((t) => t !== text)].slice(0, most);
  keep();
}
