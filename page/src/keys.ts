// Every action with its key. This is data, so another place can bring other keys, and each action can be found without one.
import {
  askRollBack, changesOf, closeTab, current, currentChange, db, draw, keyOf, load, loadChanges, newQuestion, openTab, openTable, refreshStart, reload, review, reviewTable,
  runQuestion, state, stricter, tab, takeCheckpoint, tell, type Window3,
} from "./state";
import { canAdd, canChange, dropEdits, hasPending, mayChange, openForm, removeRow, runChange, setCell, startTyping, takeBack, write } from "./edit";
import { leftItems } from "./left";

export interface Action {
  name: string;
  /** As it is shown: Ctrl+Alt+Z. A letter alone only counts outside of text fields. */
  key?: string;
  /** Other keys for the same. */
  also?: string[];
  /** The letter in navigation mode. */
  letter?: string;
  menu: "Go to" | "Table" | "Change" | "Changes" | "Question" | "Database" | "Page";
  /** Whether it makes sense right now. */
  when?: () => boolean;
  run: () => void;
}

export function show(w: Window3) {
  if (state.left === w && state.shown && state.focus === "left") state.shown = false;
  else { state.left = w; state.shown = true; state.focus = "left"; }
  if (!state.shown) state.focus = "middle";
  if (w === "record") state.heardUpTo = state.record[0]?.time ?? state.heardUpTo;
  draw();
}
const inTable = () => tab().kind === "table";
const inChanges = () => tab().kind === "changes";
const inQuestion = () => tab().kind === "question";
const remembers = () => !!db(current() ?? "")?.remembers;

function nextChange(step: 1 | -1) {
  const t = tab();
  if (t.kind === "changes") {
    const c = changesOf(t.db, t.table);
    if (!c) return;
    const next = t.row + step;
    if (next >= 0 && next < c.rows.length) { t.row = next; return draw(); }
    // On to the next table with changes.
    const all = state.changes[t.db];
    if (typeof all !== "object") return;
    const other = all.tables[all.tables.findIndex((x) => x.table === t.table) + step];
    if (other) openTab({ kind: "changes", db: t.db, table: other.table, row: step > 0 ? 0 : Math.max(0, other.rows.length - 1), wide: null });
    else tell(step > 0 ? "That was the last change" : "That was the first change");
    return;
  }
  if (t.kind === "table") {
    const c = changesOf(t.db, t.table);
    const keys = new Set(c?.rows.filter((r) => r.now).map((r) => JSON.stringify(r.key)));
    for (let i = t.grid.row + step; i >= 0 && i < t.grid.rows.length; i += step) {
      if (keys.has(JSON.stringify(keyOf(t.grid, t.grid.rows[i]!)))) { t.grid.row = i; t.grid.moved++; return draw(); }
    }
    tell("No more changes among the rows that are loaded");
  }
}
export function compare() {
  const t = tab();
  if ((t.kind === "table" || t.kind === "structure") && changesOf(t.db, t.table)) {
    // It goes on with the row that the user was looking at.
    const row = Math.max(0, changesOf(t.db, t.table)!.rows.indexOf(currentChange()!));
    openTab({ kind: "changes", db: t.db, table: t.table, row, wide: null });
    const now = tab();
    if (now.kind === "changes" && row) now.row = row;
  } else tell("Nothing has changed in this table since the checkpoint");
}
function sort() {
  const t = tab();
  if (t.kind !== "table") return;
  const g = t.grid, c = g.columns[g.column];
  if (!c) return;
  // Up, down, and back to the key.
  if (g.sort !== c) { g.sort = c; g.down = false; } else if (!g.down) g.down = true; else { g.sort = null; g.down = false; }
  void load(t, "start");
}
function details() {
  const t = tab();
  if (t.kind === "table") { t.details = !t.details; draw(); }
}
/** Esc always steps out of the innermost thing. */
export function back() {
  const t = tab();
  if (state.confirm) { if (!state.confirm.busy) state.confirm = null; }
  else if (state.overlay) state.overlay = null;
  else if (state.form) state.form = null;
  else if (t.kind === "table" && t.grid.typing !== null) t.grid.typing = null;
  else if (t.kind === "table" && t.finding) { t.finding = false; t.grid.typed = t.grid.find; }
  else if (t.kind === "table" && t.details && state.focus === "middle") t.details = false;
  else if (t.kind === "table" && t.grid.find && state.focus === "middle") { t.grid.find = t.grid.typed = ""; void load(t, "start"); }
  else if (state.focus === "middle") { state.focus = "left"; state.shown = true; }
  else if (state.narrow && state.tabs.length > 1) { state.shown = false; state.focus = "middle"; }
  draw();
}
function structure() {
  const t = tab();
  if ("table" in t) return openTab({ kind: "structure", db: t.db, table: t.table });
  const item = leftItems()[state.cursor[state.left]];
  if (item?.table && item.db) openTab({ kind: "structure", db: item.db, table: item.table });
}
function refresh() {
  const t = tab();
  if (t.kind === "table") void reload(t);
  void refreshStart();
  const c = current();
  if (c) void loadChanges(c);
}
const goTab = (i: number) => { state.tab = (i + state.tabs.length) % state.tabs.length; state.focus = "middle"; draw(); };

export const actions: Action[] = [
  { name: "Databases", key: "Alt+1", letter: "D", menu: "Go to", run: () => show("databases") },
  { name: "Changes", key: "Alt+0", letter: "C", menu: "Go to", run: () => show("changes") },
  { name: "Record", key: "Alt+9", letter: "R", menu: "Go to", run: () => show("record") },
  { name: "Next Tab", key: "Alt+Right", letter: "N", menu: "Go to", when: () => state.tabs.length > 1, run: () => goTab(state.tab + 1) },
  { name: "Previous Tab", key: "Alt+Left", letter: "P", menu: "Go to", when: () => state.tabs.length > 1, run: () => goTab(state.tab - 1) },
  { name: "Close Tab", key: "Alt+W", letter: "W", menu: "Go to", when: () => state.tabs.length > 1, run: closeTab },

  { name: "Filter Rows", key: "/", letter: "F", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table") { t.finding = true; draw(); } } },
  { name: "Sort by This Column", key: "S", letter: "S", menu: "Table", when: inTable, run: sort },
  { name: "Whole Row", key: "Enter", letter: "E", menu: "Table", when: () => inTable() && state.focus === "middle", run: details },
  { name: "First Row", key: "Ctrl+Home", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table") void load(t, "start"); } },
  { name: "Last Row", key: "Ctrl+End", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table" && !t.grid.sort) void load(t, "end"); } },
  { name: "Hide or Show Gone Rows", key: "G", letter: "G", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table") { t.grid.hideGone = !t.grid.hideGone; draw(); } } },
  { name: "Structure of This Table", key: "Ctrl+B", letter: "B", menu: "Table", when: () => "table" in tab() || state.left === "databases", run: structure },
  { name: "Refresh", key: "R", letter: "L", menu: "Table", run: refresh },

  { name: "Change This Cell", key: "F2", letter: "H", menu: "Change", when: canChange, run: startTyping },
  { name: "Empty This Cell (NULL)", key: "Ctrl+Alt+N", menu: "Change", when: canChange, run: () => setCell(null) },
  { name: "Add a Row", key: "N", menu: "Change", when: canAdd, run: openForm },
  { name: "Remove This Row", key: "Delete", also: ["Backspace"], menu: "Change", when: canChange, run: removeRow },
  { name: "Write What You Changed", key: "Ctrl+S", also: ["Cmd+S"], menu: "Change", when: hasPending, run: write },
  { name: "Drop What Isn't Written", key: "Ctrl+Alt+D", menu: "Change", when: hasPending, run: dropEdits },
  { name: "Take Back Your Last Change", key: "Ctrl+Alt+Backspace", menu: "Change", when: () => !!state.last, run: takeBack },

  { name: "Compare This Table with the Checkpoint", key: "Ctrl+D", letter: "O", menu: "Changes", when: () => "table" in tab() && !inChanges(), run: compare },
  { name: "Next Change", key: "F7", letter: "J", menu: "Changes", when: () => inTable() || inChanges(), run: () => nextChange(1) },
  { name: "Previous Change", key: "Shift+F7", letter: "K", menu: "Changes", when: () => inTable() || inChanges(), run: () => nextChange(-1) },
  { name: "Mark as Reviewed", key: "Space", letter: "V", menu: "Changes", when: inChanges, run: () => void review() },
  { name: "Mark the Whole Table as Reviewed", key: "Shift+Space", menu: "Changes", when: inChanges, run: () => void reviewTable() },
  { name: "One or Two Columns", key: "U", letter: "U", menu: "Changes", when: inChanges, run: () => { const t = tab(); if (t.kind === "changes") { t.wide = !t.shown; draw(); } } },
  { name: "Open the Table", key: "F4", letter: "T", menu: "Changes", when: () => inChanges() || tab().kind === "structure", run: () => { const t = tab(); if ("table" in t) void openTable(t.db, t.table); } },
  { name: "Roll Back This Row", key: "Ctrl+Alt+Z", letter: "Z", menu: "Changes", when: () => !!currentChange(), run: () => askRollBack("row") },
  { name: "Roll Back This Table", key: "Ctrl+Alt+T", letter: "Y", menu: "Changes", when: () => { const t = tab(); return "table" in t && !!changesOf(t.db, t.table); }, run: () => askRollBack("table") },
  { name: "Roll Back Everything", key: "Shift+Ctrl+Alt+Z", letter: "X", menu: "Changes", when: remembers, run: () => askRollBack("everything") },
  { name: "Remember This State", key: "Ctrl+Alt+S", letter: "M", menu: "Changes", when: remembers, run: () => void takeCheckpoint() },

  { name: "New Question", key: "Ctrl+Alt+Q", letter: "Q", menu: "Question", run: () => newQuestion() },
  { name: "Run the Question", key: "Ctrl+Enter", also: ["Cmd+Enter"], letter: "I", menu: "Question", when: inQuestion, run: () => void runQuestion() },
  { name: "Run It as a Change", key: "Ctrl+Shift+Enter", also: ["Cmd+Shift+Enter"], menu: "Question", when: () => { const t = tab(); return t.kind === "question" && mayChange(t.db); }, run: () => void runChange() },

  { name: "Call It Production", key: "P", menu: "Database", when: () => state.focus === "left" && state.left === "databases" && leftItems()[state.cursor.databases]?.kind === "db", run: () => { const i = leftItems()[state.cursor.databases]; if (i?.db) void stricter(i.db); } },

  { name: "Menu", key: "F10", menu: "Page", run: () => { state.overlay = "menu"; state.overlayCursor = 0; state.overlayText = ""; draw(); } },
  { name: "Find Any Action", key: "Ctrl+Shift+A", also: ["Cmd+Shift+A"], letter: "A", menu: "Page", run: () => { state.overlay = "find"; state.overlayCursor = 0; state.overlayText = ""; draw(); } },
  { name: "Navigate", key: "Ctrl+.", also: ["Cmd+."], menu: "Page", run: () => { state.overlay = "navigate"; draw(); } },
  { name: "Step Out", key: "Esc", menu: "Page", run: back },
];
export const usable = () => actions.filter((a) => !a.when || a.when());

/** A key press as it is written in the list. */
export function named(e: KeyboardEvent): string {
  const names: Record<string, string> = { " ": "Space", Escape: "Esc", ArrowLeft: "Left", ArrowRight: "Right", ArrowUp: "Up", ArrowDown: "Down" };
  // With Alt, some keyboards write other letters. The place of the key says which one was meant.
  const place = e.altKey && /^(Key|Digit)/.test(e.code) ? e.code.replace(/^(Key|Digit)/, "") : e.key;
  const key = names[place] ?? (place.length === 1 ? place.toUpperCase() : place);
  const shift = e.shiftKey && (key.length > 1 || e.ctrlKey || e.altKey || e.metaKey);
  return [shift && "Shift", e.ctrlKey && "Ctrl", e.metaKey && "Cmd", e.altKey && "Alt", key].filter(Boolean).join("+");
}
export function find(pressed: string): Action | undefined {
  const same = (k?: string) => k && k.split("+").sort().join() === pressed.split("+").sort().join();
  return usable().find((a) => same(a.key) || a.also?.some(same));
}
