// What a right click does at each place of the page. The innermost place that has something to say answers. If it has nothing, the one around
// it answers, and at last the page itself. So no place is silent, and a new part of the page has a menu before anybody has thought of one.
import type { Change, Entry as Happened } from "./api";
import { canAdd, hasPending, mayChange, settle } from "./edit";
import { chooseFile } from "./bring";
import { openConnect } from "./connect";
import { back, grid, show } from "./keys";
import { openItem, showDatabase } from "./left";
import { languageOf } from "./lang";
import { keep, look } from "./look";
import { openMenu, openMenuAt, type Entry, type Item } from "./menu";
import { act, columnsMenu, copies, databaseMenu, forms, goneEntry, keyOfAction, mac, mainMenu, saveMenu, short, tableEntries } from "./menus";
import { shapeColumn } from "./shaping";
import { copyText, selectAll, type Source } from "./select";
import { apply, askRollBack, changesOf, count, db, draw, keepTabs, loadRecord, openTab, shownChanges, sortBy, state, tab, tell, type GridState, type Tab } from "./state";

type TableTab = Extract<Tab, { kind: "table" }>;
type Field = HTMLInputElement | HTMLTextAreaElement;
/** A field for text. A box to tick has nothing to copy. */
export const isField = (e: unknown): e is Field => e instanceof HTMLTextAreaElement || (e instanceof HTMLInputElement && ["text", "search"].includes(e.type));

/** What was selected before the mouse was pressed. On a Mac, a right click selects the word below it, and nobody has asked for that. */
let had = "";
addEventListener("mousedown", () => { had = getSelection()?.toString() ?? ""; }, true);
function selected(e: MouseEvent): string {
  const s = getSelection();
  if (!s?.rangeCount || !had.trim()) return "";
  const inside = [...s.getRangeAt(0).getClientRects()].some((r) => e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom);
  return inside && s.toString() === had ? had : "";
}

/** Answers a right click. With Shift, the browser's own menu comes, for those who look for something in it. */
export const menuOn = (of: (e: MouseEvent) => Entry[]) => (e: MouseEvent) => {
  if (e.defaultPrevented || e.shiftKey) return;
  const at = e.target as Element, field = isField(at) ? at : null, text = field ? "" : selected(e), said = at.closest<HTMLElement>("[role=alert]");
  const first: Entry[] = field ? fieldMenu(field) : text ? [{ name: "Copy", key: mac ? "⌘C" : "Ctrl+C", icon: "copy", run: () => void copyText(text, "The text") }]
    : said ? [{ name: "Copy this message", icon: "copy", run: () => void copyText(said.innerText.trim(), "The message") }] : [];
  const all = [...first, "-" as const, ...of(e)];
  if (!all.some((x) => x && x !== "-")) return;
  e.preventDefault();
  if (field) { if (document.activeElement !== field) field.focus(); } else if (!text) getSelection()?.removeAllRanges();
  openMenu(e.clientX, e.clientY, all);
};

/** What every field for text can do. */
export function fieldMenu(field: Field): Entry[] {
  const from = field.selectionStart ?? 0, to = field.selectionEnd ?? 0, some = field.value.slice(from, to), none = some ? undefined : "Nothing is selected";
  const put = (text: string) => {
    if (!field.isConnected) return;
    field.focus();
    field.setSelectionRange(from, to);
    // Done this way, the browser can take it back with its usual key.
    if (document.execCommand(text ? "insertText" : "delete", false, text)) return;
    field.setRangeText(text, from, to, "end");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  };
  const paste = async () => {
    let text = "";
    try { text = await navigator.clipboard.readText(); } catch { return tell(`This browser doesn't let a page read what was copied. ${mac ? "⌘V" : "Ctrl+V"} does it`); }
    if (text) put(field instanceof HTMLInputElement ? text.trim().replace(/\s*\r?\n\s*/g, " ") : text);
  };
  return [
    { name: "Cut", key: mac ? "⌘X" : "Ctrl+X", off: none, run: () => { void copyText(some, "The text"); put(""); } },
    { name: "Copy", key: mac ? "⌘C" : "Ctrl+C", icon: "copy", off: none, run: () => void copyText(some, "The text") },
    { name: "Paste", key: mac ? "⌘V" : "Ctrl+V", run: () => void paste() },
    { name: "Select all", key: mac ? "⌘A" : "Ctrl+A", off: field.value ? undefined : "There is nothing in it", run: () => { field.focus(); field.select(); } },
  ];
}

/** The end of the menu of an empty place: the way to everything else. */
const rest = (): Entry[] => ["-", act("Find Anything", { name: "Find anything…", icon: "search" }), { name: "All actions", icon: "menu", items: mainMenu().filter((x) => !x || x === "-" || x.name !== "Find Anything") }];
/** The three windows at the left. The one that is there has a tick, and goes away with one more click. */
const windows = (): Item[] => ([["databases", "Databases", "database"], ["changes", "Changes", "changes"], ["record", "Record", "record"]] as const).map(([w, name, icon]) => {
  const on = state.shown && state.left === w;
  return { name, key: keyOfAction(name), icon, checked: on, run: () => { if (on) { state.shown = false; state.focus = "middle"; draw(); } else show(w); } };
});
/** Only a person may add a database. For everybody else there is the command that a person can run. */
const howToAdd = (): Item => state.start?.person ? { name: "Add a database…", key: keyOfAction("Add a Database"), icon: "plus", run: openConnect } : ({ name: "Copy the command that adds a database", run: () => void copyText("rowcomb connect <name> <address>", "The command for your own terminal") });
const refresh = () => act("Refresh", { icon: "refresh" });

/** Below, between and beside what stands in the window at the left. */
export function leftMenu(): Entry[] {
  const dbs = state.start?.databases ?? [];
  return [
    ...(state.left === "databases" ? [
      dbs.length > 0 && { name: "Find a table…", key: keyOfAction("Filter Rows"), icon: "search" as const, run: () => document.querySelector<HTMLInputElement>(".treefind input")?.focus() },
      dbs.length > 0 && act("New Question", { name: "New question", icon: "question" }),
      refresh(),
      state.open.size > 0 && { name: "Fold everything up", run: () => { state.open.clear(); state.unfolded.clear(); keepTabs(); draw(); } },
      "-" as const,
      howToAdd(),
    ] : state.left === "changes" ? [act("What Changed in This Database", { name: "What changed", icon: "changes" }), act("Remember This State", { name: "Remember it as it is now", icon: "clock" }), refresh()]
      : [{ name: "Refresh", icon: "refresh" as const, run: () => void loadRecord() }]),
    "-",
    ...windows(),
    ...rest(),
  ];
}
export const stripMenu = (): Entry[] => [...windows(), ...rest()];

/** One line of the record. */
export function eventMenu(e: Happened): Entry[] {
  const t = tab(), d = e.database ? db(e.database) : undefined;
  return [
    !(t.kind === "event" && t.entry === e) && { name: "Show all of it", icon: "record", run: () => openTab({ kind: "event", entry: e }) },
    !!e.command && { name: "Copy the command", icon: "copy", run: () => void copyText(e.command!, "The command") },
    !!e.more && { name: "Copy what happened", icon: e.command ? undefined : "copy", run: () => void copyText(e.more, "What happened") },
    { name: "Copy the folder", run: () => void copyText(e.folder, "The folder") },
    "-",
    d && { name: `Show ${short(d.name)}`, icon: "database", run: () => showDatabase(d.name) },
    d?.remembers && { name: "What changed in it", icon: "changes", run: () => openTab({ kind: "overview", db: d.name }) },
  ];
}
/** A column where it stands for itself, and not above its rows. */
export function columnEntries(name: string, table: string, column: string): Entry[] {
  const open = () => openItem({ kind: "column", db: name, table, text: column });
  return [
    { name: "Show it in the table", icon: "table", run: open },
    db(name)?.kind !== "redis" && {
      name: `Filter by ${short(column)}…`, icon: "filter", run: () => void open()?.then(() => {
        const t = tab();
        // Of production, the rows are only shown after a question, and then somebody else decides when.
        if (t.kind !== "table" || t.db !== name || t.table !== table) return;
        t.grid.where = languageOf(name).and(t.grid.filter, languageOf(name).begin(column)); t.finding = "where"; draw();
      }),
    },
    shapeColumn(name, table, column),
    { name: "Copy its name", icon: "copy", run: () => void copyText(column, "The name") },
    "-",
    { name: "Its table", icon: "table", items: tableEntries(name, table).filter((x): x is Item | "-" => !!x) },
  ];
}

/** Below and beside the rows of a table or of an answer. */
export function spaceMenu(t: TableTab | null, g: GridState, s: Source): Entry[] {
  const changed = t && changesOf(t.db, t.table);
  return [
    hasPending() && act("Write What You Changed", { name: "Look and write…", icon: "save", strong: true }),
    hasPending() && act("Drop What Isn't Written", { name: "Drop what isn't written" }),
    t && canAdd() && act("Add a Row", { name: "Add a row…", icon: "plus" }),
    t && canAdd() && db(t.db)?.kind !== "redis" && { name: "Bring in a file…", icon: "save", run: () => chooseFile(t.db, t.table) },
    "-",
    t && act("Filter Rows", { name: db(t.db)?.kind === "redis" ? "Filter the keys…" : "Filter the rows…", icon: "filter" }),
    t && !!(g.filter || g.find) && { name: "Show all rows again", key: "Esc", run: () => void apply(t, { filter: "", find: "" }) },
    g.sort !== null && { name: "Don't sort", run: () => void sortBy(t, g, null) },
    ...(g.columns.length ? columnsMenu(g, s) : []),
    "-",
    g.rows.length > 0 && { name: "Select every row that is here", key: keyOfAction("Select All Rows"), run: () => selectAll(g) },
    ...(g.rows.length ? saveMenu(g, s) : []),
    "-",
    t && act("Structure of This Table", { name: "Structure", icon: "structure" }),
    changed && act("Compare This Table with the Checkpoint", { name: "Compare with the checkpoint", icon: "changes" }),
    changed && act("Roll Back This Table", { name: "Roll back this table…", icon: "undo" }),
    t && refresh(),
    ...rest(),
  ];
}
/** The line that says what is different since the checkpoint. */
export const sinceMenu = (t: TableTab): Entry[] => [
  act("Compare This Table with the Checkpoint", { name: "Compare with the checkpoint", icon: "changes" }),
  act("Next Change", { name: "Next change" }), act("Previous Change", { name: "Previous change" }),
  !!changesOf(t.db, t.table)?.gone && goneEntry(),
  "-",
  act("Roll Back This Table", { name: "Roll back this table…", icon: "undo" }),
  refresh(),
];
/** A row that isn't in the table any more, but still in the checkpoint. `v` is the value under the mouse. */
export const goneMenu = (t: TableTab, r: Change, v: string | null): Entry[] => [
  mayChange(t.db) && !!changesOf(t.db, t.table)?.key.length && { name: "Bring this row back…", icon: "undo", strong: true, run: () => askRollBack("row", { db: t.db, table: t.table, rows: [r] }) },
  v !== null && { name: "Copy the value as it was", icon: "copy", run: () => void copyText(v, "The old value") },
  "-",
  act("Compare This Table with the Checkpoint", { name: "Compare with the checkpoint", icon: "changes" }),
  goneEntry(),
];
/** The cell that somebody types in. */
export const typingMenu = (g: GridState): Entry[] => [
  { name: "Keep it", key: "Enter", icon: "check", run: () => { settle(); draw(); } },
  { name: "Leave the cell as it was", key: "Esc", run: () => { g.typing = null; draw(); } },
];
export function filterMenu(t: TableTab, used: string[]): Entry[] {
  const g = t.grid;
  return [
    g.where.trim() !== g.filter && { name: "Use this filter", key: "Enter", icon: "run", run: () => void apply(t, { filter: g.where }) },
    used.length > 0 && { name: "Earlier filters", icon: "clock", items: used.map((f) => ({ name: f, checked: f === g.filter, run: () => void apply(t, { filter: f }) })) },
    !!(g.where || g.filter) && { name: "Show all rows again", icon: "close", run: () => void apply(t, { filter: "" }) },
  ];
}
/** Beside the fields of the whole row. */
export function detailsMenu(t: TableTab, s: Source): Entry[] {
  const g = t.grid, whole = () => { g.from = { row: g.row, column: g.column }; g.whole = true; };
  return [{ name: "Copy the row as", icon: "copy", items: forms(g, s).map((f) => ({ ...f, run: () => { whole(); f.run!(); draw(); } })) }, "-", { name: "Close", key: keyOfAction("Whole Row"), icon: "close", run: () => { t.details = false; draw(); } }];
}
/** Where the user is, or what is selected. */
export function standingMenu(): Entry[] {
  const h = grid();
  if (!h?.g.rows.length) return [];
  const { t, g, s } = h;
  return [...copies(g, s), "-", act("First Row", { name: "Go to the first row", icon: "up" }), !g.sort && act("Last Row", { name: "Go to the last row", icon: "down" }), t && g.count === null && (g.before || g.after) && { name: "Count the rows", run: () => void count(t) }];
}

/** The part of the page in the middle, where nothing in it has an answer of its own. */
export function middleMenu(): Entry[] {
  const t = tab();
  if (t.kind === "table") return spaceMenu(t, t.grid, { db: t.db, table: t.table });
  if (t.kind === "structure") return [...tableEntries(t.db, t.table), refresh(), ...rest()];
  if (t.kind === "overview" || t.kind === "about") return [...databaseMenu(t.db), ...rest()];
  if (t.kind === "event") return [...eventMenu(t.entry), ...rest()];
  if (t.kind === "addon") return rest();
  if (t.kind === "changes") {
    const rows = shownChanges(t), all = rows.length > 0 && rows.every((r) => t.ticks?.includes(r.id)), may = mayChange(t.db) && !!changesOf(t.db, t.table, t.other)?.key.length;
    return [
      rows.length > 0 && act("Mark the Whole Table as Reviewed", { name: "The whole table is reviewed", icon: "check" }),
      rows.length > 0 && may && { name: all ? "Take all ticks away" : "Tick every row", run: () => { t.ticks = all ? [] : rows.map((r) => r.id); draw(); } },
      "-",
      act("Only What Differs", { name: "Only what differs", checked: !!look.onlyDifferent, run: () => { look.onlyDifferent = !look.onlyDifferent; keep(); draw(); } }),
      act("One or Two Columns", { name: "Side by side", checked: !!t.shown }),
      "-",
      act("Open the Table", { name: "Open the table", icon: "table" }),
      act("Roll Back This Table", { name: "Roll back this table…", icon: "undo" }),
      act("Refresh", { name: "Compare again", icon: "refresh" }),
      ...rest(),
    ];
  }
  if (t.kind === "question") return questionMenu(t);
  return [act("New Question", { name: "New question", icon: "question" }), refresh(), howToAdd(), "-", ...windows(), ...rest()];
}
export const questionMenu = (t: Extract<Tab, { kind: "question" }>): Entry[] => [
  !!t.text.trim() && act("Run the Question", { name: "Run", icon: "run", strong: true }),
  act("Show How It Runs", { name: "How it runs", icon: "structure" }),
  !!t.text.trim() && act("Run It as a Change", { name: "Look at what it changes…" }),
  "-",
  act("Keep This Question", { name: "Keep it under a name…", icon: "mark" }),
  !!t.text.trim() && { name: "Copy the question", icon: "copy", run: () => void copyText(t.text, "The question") },
  act("Earlier Questions", { name: "Earlier questions…", icon: "clock" }),
  act("New Question", { name: "New question", icon: "question" }),
  ...rest(),
];

/** Beside the last tab. */
export const tabsMenu = (): Entry[] => [
  act("New Question", { name: "New question", icon: "question" }),
  "-",
  act("Close Tab", { name: "Close this tab", icon: "close" }),
  act("Next Tab", { name: "Next tab" }), act("Previous Tab", { name: "Previous tab" }),
  ...rest(),
];
/** What nothing else has answered: the top and the bottom line, and whatever lies above the page. */
export function pageMenu(e: MouseEvent): Entry[] {
  const above = (e.target as Element).closest(".shade")?.querySelector<HTMLElement>(".dialog");
  if (!above) return mainMenu();
  // While something is asked, nothing else can be done. The answer itself is only given by its button or its key.
  return [
    above.getAttribute("role") === "alertdialog" && { name: "Copy what it says", icon: "copy", run: () => void copyText([...above.querySelectorAll<HTMLElement>("h2, p, pre, li, tr")].map((x) => x.innerText.trim()).join("\n"), "The text") },
    { name: "Cancel", key: "Esc", icon: "close", run: back },
  ];
}
/** The menu of where the keys are, for those who don't use a mouse. It says whether there was one. */
export function menuOfField(): boolean {
  const at = document.activeElement;
  if (!isField(at)) return false;
  const t = tab();
  openMenuAt(at, [...fieldMenu(at), "-", ...(at.closest(".tool") ? leftMenu() : at.closest(".where") && t.kind === "table" ? filterMenu(t, look.filters?.[`${t.db}\n${t.table}`] ?? []) : middleMenu())], true);
  return true;
}
