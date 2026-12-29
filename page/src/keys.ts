// Every action with its key. This is data, so another place can bring other keys, and each action can be found without one.
import {
  apply, askRollBack, changesIn, changesOf, closeTab, compareWith, current, currentChange, db, draw, isComparing, keyOf, leftItems, loadChanges, meant, newQuestion, openTab, openTable,
  activate, refreshStart, reload, review, reviewTable, runQuestion, setTheme, showPlan, sortBy, state, stricter, tab, takeCheckpoint, tell, tick, load, rowName, shownChanges, meantChanges, type Window3,
} from "./state";
import { moveColumn, setWidth, widthOf } from "./grid";
import { keep, look } from "./look";
import { openPalette } from "./palette";
import { openAddons } from "./addon";
import { openConnect } from "./connect";
import { openMenuAt, type Item } from "./menu";
import { cellMenu, changeMenu, headerMenu, mainMenu, tabMenu } from "./menus";
import { itemMenu } from "./left";
import { leftMenu, menuOfField, middleMenu } from "./places";
import { selectAll, shown, unselect, type Source } from "./select";
import { canAdd, canChange, dropEdits, hasPending, mayChange, openForm, removeRow, runChange, setCell, startTyping, takeBack, write } from "./edit";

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
/** Reviewing is about what somebody has changed, and not about how two databases differ. */
const mayReview = () => { const t = tab(); return t.kind === "changes" && t.other === undefined; };
const inQuestion = () => tab().kind === "question";
const remembers = () => !!db(current() ?? "")?.remembers;

function nextChange(step: 1 | -1) {
  const t = tab();
  if (t.kind === "changes") {
    const c = changesOf(t.db, t.table, t.other);
    if (!c) return;
    const next = t.row + step;
    if (next >= 0 && next < shownChanges(t).length) { t.row = next; return draw(); }
    // On to the next table with changes.
    const all = changesIn(t.db, t.other);
    if (typeof all !== "object") return;
    const other = all.tables[all.tables.findIndex((x) => x.table === t.table) + step];
    if (other) openTab({ kind: "changes", db: t.db, other: t.other, table: other.table, row: step > 0 ? 0 : Math.max(0, other.rows.length - 1), wide: null });
    else tell(step > 0 ? "That was the last change" : "That was the first change");
    return;
  }
  if (t.kind === "table") {
    const c = changesOf(t.db, t.table);
    const keys = new Set(c?.rows.filter((r) => r.now).map((r) => JSON.stringify(r.key)));
    for (let i = t.grid.row + step; i >= 0 && i < t.grid.rows.length; i += step) {
      if (keys.has(JSON.stringify(keyOf(t.grid, t.grid.rows[i]!)))) { t.grid.row = i; t.grid.moved++; return draw(); }
    }
    tell(isComparing(t.db) ? `${t.db} is still being compared. Try again in a moment` : "No more changes among the rows that are loaded");
  }
}
export function compare() {
  const t = tab();
  if ((t.kind === "table" || t.kind === "structure") && changesOf(t.db, t.table)) {
    // It goes on with the row that the user was looking at.
    const mark = rowName(currentChange());
    openTab({ kind: "changes", db: t.db, table: t.table, row: 0, wide: null });
    const now = tab();
    if (now.kind !== "changes" || mark === undefined) return;
    const find = () => shownChanges(now).findIndex((r) => rowName(r) === mark);
    // A row that is hidden there is shown again, because the user asks for it.
    if (find() < 0) now.without = [];
    now.row = Math.max(0, find());
  // Whether something has changed isn't known yet. The tab says so, and shows it as soon as it is.
  } else if ((t.kind === "table" || t.kind === "structure") && isComparing(t.db)) openTab({ kind: "changes", db: t.db, table: t.table, row: 0, wide: null });
  else tell("Nothing has changed in this table since the checkpoint");
}
/** The table or the answer that is on the screen. */
export function grid(): { t: Extract<ReturnType<typeof tab>, { kind: "table" }> | null; g: import("./state").GridState; s: Source } | null {
  const t = tab();
  if (t.kind === "table") return { t, g: t.grid, s: { db: t.db, table: t.table } };
  return t.kind === "question" && t.answer ? { t: null, g: t.answer, s: { db: t.db, table: null } } : null;
}
function sort() {
  const h = grid(), c = h?.g.columns[h.g.column];
  if (!h || !c) return;
  // Up, down, and back to the key.
  void sortBy(h.t, h.g, h.g.sort === c && h.g.down ? null : c, h.g.sort === c);
}
function column(what: "left" | "right" | "wider" | "narrower" | "fit") {
  const h = grid();
  if (!h) return;
  const { g, s } = h, i = g.column, n = shown(g, s).indexOf(i);
  if (what === "left" && n > 0) moveColumn(g, s, i, n - 1);
  if (what === "right") moveColumn(g, s, i, n + 2);
  if (what === "wider" || what === "narrower") setWidth(g, s, i, widthOf(g, s, i) + (what === "wider" ? 24 : -24));
  if (what === "fit") setWidth(g, s, i, "fit");
}
/** The menu of whatever is marked, for those who don't use a mouse. */
function menuHere() {
  if (menuOfField()) return;
  if (state.focus === "left" && state.shown) {
    const n = state.cursor[state.left], of = itemMenu(leftItems()[n]);
    return openMenuAt(document.getElementById(`item-${n}`) ?? document.querySelector(".tool .head"), of.length ? of : leftMenu(), true);
  }
  const h = grid();
  if (h && h.g.rows.length) return openMenuAt(document.querySelector(".cell.here:not([data-h])"), cellMenu(h.t, h.g, h.s), true);
  if (h?.g.columns.length) return openMenuAt(document.querySelector(".headline .here"), headerMenu(h.t, h.g, h.s, h.g.column), true);
  const t = tab(), r = currentChange();
  if (t.kind === "changes" && r) return openMenuAt(document.querySelector(".half .row.cur .cell"), changeMenu(t, r), true);
  const own = tabMenu(state.tab).filter((x): x is Item | "-" => !!x);
  openMenuAt(document.querySelector("[role=tab].on"), [...middleMenu(), own.some((x) => x !== "-") && { name: "This tab", items: own }], true);
}
function details() {
  const t = tab();
  if (t.kind === "table") { t.details = !t.details; draw(); }
}
/** Esc always steps out of the innermost thing. */
export function back() {
  const t = tab(), g = grid()?.g;
  if (state.confirm) { if (!state.confirm.busy) state.confirm = null; }
  else if (state.overlay) state.overlay = null;
  else if (state.form) state.form = null;
  else if (g && g.typing !== null) g.typing = null;
  else if (t.kind === "table" && t.finding) { t.finding = false; t.grid.typed = t.grid.find; t.grid.where = t.grid.filter; }
  else if (g?.from && state.focus === "middle") unselect(g);
  else if (t.kind === "table" && t.details && state.focus === "middle") t.details = false;
  else if (t.kind === "table" && (t.grid.filter || t.grid.find) && state.focus === "middle") void apply(t, { filter: "", find: "" });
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
  if ((t.kind === "overview" || t.kind === "changes") && t.other !== undefined) return void compareWith(t.db, t.other, false);
  if (t.kind === "table") void reload(t);
  void refreshStart();
  const c = current();
  if (c) void loadChanges(c);
}
const goTab = (i: number) => activate((i + state.tabs.length) % state.tabs.length);
const inGrid = () => !!grid();
const inTree = () => state.focus === "left" && state.shown && state.left === "databases";

export const actions: Action[] = [
  { name: "Databases", key: "Alt+1", letter: "D", menu: "Go to", run: () => show("databases") },
  { name: "Changes", key: "Alt+0", letter: "C", menu: "Go to", run: () => show("changes") },
  { name: "Record", key: "Alt+9", letter: "R", menu: "Go to", run: () => show("record") },
  { name: "Next Tab", key: "Alt+Right", letter: "N", menu: "Go to", when: () => state.tabs.length > 1, run: () => goTab(state.tab + 1) },
  { name: "Previous Tab", key: "Alt+Left", letter: "P", menu: "Go to", when: () => state.tabs.length > 1, run: () => goTab(state.tab - 1) },
  { name: "Close Tab", key: "Alt+W", letter: "W", menu: "Go to", when: () => state.tabs.length > 1, run: closeTab },

  { name: "Filter Rows", key: "/", letter: "F", menu: "Table", when: () => inTable() || inTree(), run: () => { const t = tab(); if (inTree()) { document.querySelector<HTMLInputElement>(".treefind input")?.focus(); return; } state.focus = "middle"; if (t.kind === "table") { t.finding = "where"; draw(); } } },
  { name: "Find a Text in the Rows", key: "Ctrl+F", also: ["Cmd+F"], menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table") { state.focus = "middle"; t.finding = "find"; draw(); } } },
  { name: "Sort by This Column", key: "S", letter: "S", menu: "Table", when: inGrid, run: sort },
  { name: "Whole Row", key: "Enter", letter: "E", menu: "Table", when: () => inTable() && state.focus === "middle", run: details },
  { name: "Select All Rows", key: "Ctrl+A", also: ["Cmd+A"], menu: "Table", when: () => inGrid() && state.focus === "middle", run: () => selectAll(grid()!.g) },
  { name: "First Row", key: "Ctrl+Home", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table") void load(t, "start"); } },
  { name: "Last Row", key: "Ctrl+End", menu: "Table", when: inTable, run: () => { const t = tab(); if (t.kind === "table" && !t.grid.sort) void load(t, "end"); } },
  { name: "Hide or Show Gone Rows", key: "G", letter: "G", menu: "Table", when: inTable, run: () => { look.noGone = !look.noGone; keep(); draw(); } },
  { name: "Fit This Column", key: "Ctrl+Alt+Down", menu: "Table", when: inGrid, run: () => column("fit") },
  { name: "Make This Column Wider", key: "Ctrl+Alt+Right", menu: "Table", when: inGrid, run: () => column("wider") },
  { name: "Make This Column Narrower", key: "Ctrl+Alt+Left", menu: "Table", when: inGrid, run: () => column("narrower") },
  { name: "Move This Column Right", key: "Shift+Alt+Right", menu: "Table", when: inGrid, run: () => column("right") },
  { name: "Move This Column Left", key: "Shift+Alt+Left", menu: "Table", when: inGrid, run: () => column("left") },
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
  { name: "What Changed in This Database", key: "Ctrl+Alt+O", menu: "Changes", when: remembers, run: () => { const name = current(); if (name) openTab({ kind: "overview", db: name }); } },
  { name: "Mark as Reviewed", key: "Space", letter: "V", menu: "Changes", when: mayReview, run: () => void review() },
  { name: "Tick This Row", key: "T", menu: "Changes", when: inChanges, run: () => { const t = tab(), r = currentChange(); if (t.kind !== "changes" || !r) return; tick(t, r.id); if (t.row < shownChanges(t).length - 1) t.row++; draw(); } },
  { name: "Only What Differs", key: "D", menu: "Changes", when: inChanges, run: () => { look.onlyDifferent = !look.onlyDifferent; keep(); draw(); } },
  { name: "Mark the Whole Table as Reviewed", key: "Shift+Space", menu: "Changes", when: mayReview, run: () => void reviewTable() },
  { name: "One or Two Columns", key: "U", letter: "U", menu: "Changes", when: inChanges, run: () => { const t = tab(); if (t.kind === "changes") { t.wide = !t.shown; draw(); } } },
  { name: "Open the Table", key: "F4", letter: "T", menu: "Changes", when: () => inChanges() || tab().kind === "structure", run: () => { const t = tab(); if ("table" in t) void openTable(t.db, t.table); } },
  { name: "Roll Back This Row", key: "Ctrl+Alt+Z", letter: "Z", menu: "Changes", when: () => meantChanges().length > 0, run: () => askRollBack("row") },
  { name: "Roll Back This Table", key: "Ctrl+Alt+T", letter: "Y", menu: "Changes", when: () => { const m = meant(); return !!m?.table && !!changesOf(m.db, m.table, m.other); }, run: () => askRollBack("table") },
  { name: "Roll Back Everything", key: "Shift+Ctrl+Alt+Z", letter: "X", menu: "Changes", when: remembers, run: () => askRollBack("everything") },
  { name: "Remember This State", key: "Ctrl+Alt+S", letter: "M", menu: "Changes", when: remembers, run: () => void takeCheckpoint() },

  { name: "Earlier Questions", key: "Ctrl+Alt+E", menu: "Question", when: () => !!current(), run: () => openPalette("asked") },
  { name: "Keep This Question", menu: "Question", when: () => { const t = tab(); return t.kind === "question" && !!t.text.trim(); }, run: () => { const t = tab(); if (t.kind === "question") { state.naming = null; state.overlay = "name"; state.overlayText = t.name ?? ""; draw(); } } },
  { name: "New Question", key: "Ctrl+Alt+Q", letter: "Q", menu: "Question", run: () => newQuestion() },
  { name: "Run the Question", key: "Ctrl+Enter", also: ["Cmd+Enter"], letter: "I", menu: "Question", when: inQuestion, run: () => void runQuestion() },
  { name: "Show How It Runs", key: "Ctrl+Alt+P", menu: "Question", when: () => { const t = tab(); return t.kind === "question" && !!t.text.trim() && db(t.db)?.kind !== "redis"; }, run: () => void showPlan() },
  { name: "Run It as a Change", key: "Ctrl+Shift+Enter", also: ["Cmd+Shift+Enter"], menu: "Question", when: () => { const t = tab(); return t.kind === "question" && mayChange(t.db); }, run: () => void runChange() },

  { name: "Add a Database", key: "A", menu: "Database", when: () => !!state.start?.person && (tab().kind === "start" || state.focus === "left"), run: openConnect },
  { name: "Add-ons", menu: "Database", run: () => openAddons() },
  { name: "Call It Production", key: "P", menu: "Database", when: () => state.focus === "left" && state.left === "databases" && leftItems()[state.cursor.databases]?.kind === "db", run: () => { const i = leftItems()[state.cursor.databases]; if (i?.db) void stricter(i.db); } },

  { name: "Menu of What Is Marked", key: "Shift+F10", also: ["ContextMenu"], menu: "Page", run: menuHere },
  { name: "Menu", key: "F10", menu: "Page", run: () => openMenuAt(document.querySelector(".top button"), mainMenu(), true) },
  { name: "Find Anything", key: "Ctrl+K", also: ["Cmd+K", "Ctrl+Shift+A", "Cmd+Shift+A"], letter: "A", menu: "Page", run: () => openPalette("find") },
  { name: "Light Look", menu: "Page", when: () => look.theme !== "light", run: () => setTheme("light") },
  { name: "Dark Look", menu: "Page", when: () => look.theme !== "dark", run: () => setTheme("dark") },
  { name: "Look of the System", menu: "Page", when: () => !!look.theme, run: () => setTheme(undefined) },
  { name: "Navigate", key: "Ctrl+.", also: ["Cmd+."], menu: "Page", run: () => { state.overlay = "navigate"; draw(); } },
  { name: "Step Out", key: "Esc", menu: "Page", run: back },
];
// These modules know each other, so one of them can be asked for something before it has it. An action whose guard got lost that way would
// be offered always, also in production. Then nothing at all is better.
for (const a of actions) if (typeof a.run !== "function" || ("when" in a && typeof a.when !== "function")) throw new Error(`The action ${a.name} isn't whole`);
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
