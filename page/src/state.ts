// Everything the page knows, in one place. Whoever changes something calls `draw` afterwards.
import type { Edit } from "./edit";
import { keep, look, readLook, setPrivate, used, type ColumnsLook, type KeptTab } from "./look";
import type { MenuState } from "./menu";
import { settle } from "./edit";
import { meantText, remember } from "./question";
import { ask, listen, type About, type Change, type Changes, type Db, type Entry, type Pair, type Part, type Plan, type PointedAt, type Rows, type Start, type Table, type Value } from "./api";

export interface GridState {
  rows: Value[][]; columns: string[]; kinds: string[]; key: string[];
  /** Whether there is more before the first and after the last row that is here. */
  before: boolean; after: boolean;
  /** The place of the first row that is here. After a jump to the end it isn't known, and rows are counted from there. */
  skipped: number; fromEnd: boolean; tail: number;
  /** Goes up when rows are left out at the front, and down when some are put there, so that the grid can stay where it is. */
  front: number;
  /** Goes up when the cursor was moved, and only then the grid follows it. */
  moved: number;
  /** The first row that can be seen. */
  look: number;
  /** The newest request. The answer to an older one doesn't count any more. */
  ticket: number; stale: boolean;
  row: number; column: number; busy: boolean; why: string; sort: string | null; down: boolean; find: string; /** What is being typed, until Enter makes it count. */ typed: string;
  /** Only rows for which this holds, in the language of the database, and what is being typed for it. */
  filter: string; where: string;
  /** How many rows there are with that filter, once somebody has counted. */
  count: number | null; counting: boolean;
  /** The other corner of what is selected, and whether whole rows are. */
  from: { row: number; column: number } | null; whole: boolean;
  /** The arrangement of an answer, which belongs to no table. */
  own: ColumnsLook; origin: Value[][] | null;
  /** Changes that aren't written yet, by the key of their row. And what is being typed into a cell. */
  edits: Record<string, Edit>; typing: string | null;
}
export type Tab =
  | { kind: "start" }
  | { kind: "table"; db: string; table: string; grid: GridState; details: boolean; /** Which field is being typed in. */ finding: false | "where" | "find" }
  | { kind: "structure"; db: string; table: string; parts?: Part[]; pointed?: PointedAt[]; why?: string }
  | { kind: "about"; db: string; about?: About; why?: string }
  | { kind: "changes"; db: string; /** Another database that it is held against, and not its checkpoint. */ other?: string; table: string; row: number; /** What the user chose, and what is on the screen. */ wide: boolean | null; shown?: boolean;
      /** Kinds of rows that aren't shown, the rows that are ticked, and where the last tick was. */ without?: ("new" | "changed" | "gone")[]; ticks?: string[]; lastTick?: string }
  | { kind: "overview"; db: string; other?: string }
  | { kind: "question"; db: string; number: number; name?: string; text: string; /** What is selected in it. */ cursor: [number, number]; /** What the answer below is the answer to. */ asked: string; answer: GridState | null; /** How it runs, if that is what is shown. */ plan?: Plan | null; milliseconds: number; more: boolean; why: string; busy: boolean }
  | { kind: "event"; entry: Entry }
  | { kind: "addon"; /** Which database needs it. Empty if somebody only looks. */ db: string };
export type Window3 = "databases" | "changes" | "record";
/** What will be written to one row, for the look before it. */
export interface Written { row: string; remove?: boolean; /** It is gone, and is put back. */ back?: boolean; cells: { column: string; was?: Value; now: Value }[] }
export interface Confirm { title: string; edits?: Written[]; /** What will run, as it stands. */ text?: string; points: string[]; yes: string; doing?: string; go: () => Promise<void>; since: number; why: string; busy: boolean }

export interface Told { text: string; action?: { name: string; run: () => void }; bad?: boolean; until: number }

export const state = {
  start: null as Start | null,
  why: "",
  /** The window at the left, and whether it is open. */
  left: "databases" as Window3,
  shown: true,
  /** Where the keys go. */
  focus: "left" as "left" | "middle",
  cursor: { databases: 0, changes: 0, record: 0 } as Record<Window3, number>,
  open: new Set<string>(),
  tables: {} as Record<string, Table[] | string>,
  changes: {} as Record<string, Changes | string>,
  since: {} as Record<string, string>,
  record: [] as Entry[],
  heardUpTo: 0,
  tabs: [{ kind: "start" }] as Tab[],
  tab: 0,
  overlay: null as null | "find" | "asked" | "name" | "navigate" | "production" | "connect" | "bring" | "shape",
  overlayCursor: 0,
  overlayText: "",
  /** The structure that is being changed. */
  shaping: null as import("./shaping").Shaping | null,
  /** Two databases that were compared, by both names. */
  pairs: {} as Record<string, Pair | string | undefined>,
  /** A file whose rows are being brought in. */
  bringing: null as import("./bring").Bringing | null,
  /** A database that is being added by hand. */
  adding: null as import("./connect").Adding | null,
  /** The checkpoint that gets a name, if it isn't a question. */
  naming: null as { db: string; id: string } | null,
  confirm: null as Confirm | null,
  /** A new row that is being typed. */
  form: null as { db: string; table: string; values: Record<string, string>; /** What some columns can only hold. */ choices?: Record<string, string[]> } | null,
  /** What was written last, so that it can be taken back. */
  last: null as { db: string; table: string; since: string; keys: Value[][]; written: object } | null,
  told: null as Told | null,
  menu: null as MenuState | null,
  /** What is looked for in the tree, and the tables in it that show their columns. */
  treeFind: "", unfolded: new Set<string>(),
  /** A database that the cursor goes to as soon as it is there. */
  markDatabase: null as string | null,
  narrow: false,
  /** Production rows can be read by an agent that shares this page. The user has been told so. */
  warned: new Set<string>(),
};

let drawer = () => {};
let waiting = false;
export function draw() {
  if (waiting) return;
  waiting = true;
  // Not at the next picture, because a pane in the background gets none.
  queueMicrotask(() => { waiting = false; drawer(); });
}
export function onDraw(f: () => void) { drawer = f; }

export function db(name: string): Db | undefined { return state.start?.databases.find((d) => d.name === name); }
/** Whether the open tab shows documents, which don't all have the same fields. */
export function documents() { const t = tab(); return "db" in t && db(t.db)?.kind === "mongodb"; }
/** The word for a value that isn't there. In a document, `null` is a value like others. */
export const nothing = () => (documents() ? "no field" : "NULL");
export function tab(): Tab { return state.tabs[state.tab] ?? { kind: "start" }; }
export interface Item { kind: "db" | "table" | "column" | "change" | "point" | "entry" | "note"; db?: string; table?: string; id?: string; index?: number; text?: string }

/** What stands in the window, line by line, as the cursor goes through it. */
export function leftItems(): Item[] {
  const all: Item[] = [];
  const dbs = state.start?.databases ?? [];
  if (state.left === "databases") {
    // Those of the project first, and then those that the user has added.
    dbs.sort((a, b) => Number(a.added) - Number(b.added));
    const typed = state.treeFind.trim().toLowerCase(), fits = (n: string) => n.toLowerCase().includes(typed);
    for (const d of dbs) {
      const tables = state.tables[d.name];
      // What is looked for shows up although its database is closed, as long as its tables are known.
      if (typed && !fits(d.name) && !(Array.isArray(tables) && tables.some((t) => fits(t.name)))) continue;
      all.push({ kind: "db", db: d.name });
      if (!state.open.has(d.name) && !(typed && Array.isArray(tables))) continue;
      if (typeof tables === "string") all.push({ kind: "note", db: d.name, text: tables });
      else if (!tables) all.push({ kind: "note", text: "Opening…" });
      else if (!tables.length) all.push({ kind: "note", text: "There is no table in it" });
      else for (const t of tables) {
        if (!fits(t.name) && !fits(d.name)) continue;
        all.push({ kind: "table", db: d.name, table: t.name });
        if (state.unfolded.has(`${d.name}\n${t.name}`)) for (const c of t.columns) all.push({ kind: "column", db: d.name, table: t.name, text: c.name });
      }
    }
  }
  if (state.markDatabase !== null && state.left === "databases") {
    const at = all.findIndex((i) => i.kind === "db" && i.db === state.markDatabase);
    if (at >= 0) { state.cursor.databases = at; state.markDatabase = null; }
  }
  if (state.left === "changes") {
    for (const d of dbs.filter((d) => d.remembers)) {
      const c = state.changes[d.name];
      if (typeof c === "object") for (const t of c.tables) all.push({ kind: "change", db: d.name, table: t.table });
      for (const p of d.checkpoints) all.push({ kind: "point", db: d.name, id: p.id });
    }
  }
  if (state.left === "record") state.record.forEach((_, i) => all.push({ kind: "entry", index: i }));
  return all;
}

/** What the user means now: what is marked at the left while the keys go there, and otherwise what the open tab is about. */
export function meant(): { db: string; other?: string; table?: string } | null {
  const items = leftItems(), marked = items[Math.min(state.cursor[state.left], items.length - 1)];
  const left = marked?.db ? { db: marked.db, table: marked.table } : null;
  if (left && state.shown && state.focus === "left") return left;
  const t = tab();
  if ("db" in t) return { db: t.db, other: "other" in t ? t.other : undefined, table: "table" in t ? t.table : undefined };
  if (left) return left;
  // Never one of several, because then it would be a guess.
  const all = state.start?.databases ?? [];
  return all.length === 1 ? { db: all[0]!.name } : null;
}
export function current(): string | null { return meant()?.db ?? null; }
/** The database whose news are heard: that of the open tab, or the first that is remembered. */
function onScreen(): string | null {
  const t = tab();
  if ("db" in t) return t.db;
  return state.start?.databases.find((d) => d.remembers)?.name ?? null;
}
/** Says something for a while. With something to do in it, it stays longer. */
export function tell(text: string, more: { action?: Told["action"]; bad?: boolean } = {}) {
  const told: Told = { text, ...more, until: Date.now() + (more.action || more.bad ? 12_000 : 5000) };
  state.told = told;
  draw();
  const end = () => { if (state.told !== told) return; const left = told.until - Date.now(); if (left > 0) setTimeout(end, left); else { state.told = null; draw(); } };
  end();
}
export const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

export async function begin() {
  try {
    [state.start] = await Promise.all([ask<Start>("start"), readLook()]);
    state.why = "";
    restore();
  } catch (e) { state.why = why(e); }
  draw();
  await loadRecord();
  for (const d of state.start?.databases ?? []) if (d.remembers) void loadChanges(d.name);
  hear();
}
export async function refreshStart() {
  const careful = () => (state.start?.databases ?? []).filter((d) => d.treated_as_production).map((d) => d.name).join("\n"), before = careful();
  const had = new Set(state.start?.databases.filter((d) => d.remembers).map((d) => d.name));
  try { state.start = await ask<Start>("start"); } catch (e) { tell(why(e)); }
  // One that has just got its label is compared from here on, like all others.
  for (const d of state.start?.databases ?? []) if (d.remembers && !had.has(d.name)) void loadChanges(d.name);
  // What was kept about a database that is production now has to go from the disk.
  if (careful() !== before) keepTabs();
  draw();
}

/** Whether the rows of a database may be read again without asking, as when the page is loaded again. */
const mayRestore = (name: string) => { const d = db(name); return !!d && !d.treated_as_production; };
export function setTheme(theme: "light" | "dark" | undefined) {
  look.theme = theme;
  document.documentElement.dataset.theme = theme ?? "";
  keep();
  draw();
}
setPrivate((name) => !mayRestore(name));
/** Brings back what was open. Rows of production only come back when somebody opens them. */
function restore() {
  document.documentElement.dataset.theme = look.theme ?? "";
  for (const name of look.open ?? []) if (mayRestore(name)) { state.open.add(name); void loadTables(name); }
  for (const k of look.tabs ?? []) {
    if (!mayRestore(k.db)) continue;
    if (k.kind === "question") { questions++; state.tabs.push({ kind: "question", db: k.db, number: questions, name: k.name, text: k.text ?? "", cursor: [0, 0], asked: "", answer: null, milliseconds: 0, more: false, why: "", busy: false }); }
    else if (k.table && k.kind === "table") state.tabs.push({ kind: "table", db: k.db, table: k.table, details: false, finding: false, grid: { ...emptyGrid(), filter: k.filter ?? "", where: k.filter ?? "", find: k.find ?? "", typed: k.find ?? "", sort: k.sort ?? null, down: !!k.down } });
    else if (k.table && k.kind === "structure") state.tabs.push({ kind: "structure", db: k.db, table: k.table });
    else if (k.kind === "about") state.tabs.push({ kind: "about", db: k.db });
    else if (k.kind === "overview") state.tabs.push({ kind: "overview", db: k.db });
    else if (k.table && k.kind === "changes") state.tabs.push({ kind: "changes", db: k.db, table: k.table, row: 0, wide: null });
  }
  if (look.tab && look.tab < state.tabs.length) { activate(look.tab); if (state.narrow) state.shown = false; }
}
/** Remembers what is open, for the next time that the page is loaded. */
export function keepTabs() {
  look.open = [...state.open];
  const kept = (t: Tab) => ["table", "structure", "about", "changes", "question", "overview"].includes(t.kind) && "db" in t && !("other" in t && t.other !== undefined) && mayRestore(t.db);
  look.tabs = state.tabs.filter(kept).flatMap((t): KeptTab[] => {
    if (t.kind === "table") return [{ kind: t.kind, db: t.db, table: t.table, filter: t.grid.filter, find: t.grid.find, sort: t.grid.sort, down: t.grid.down }];
    if (t.kind === "structure" || t.kind === "changes") return [{ kind: t.kind, db: t.db, table: t.table }];
    if (t.kind === "overview" || t.kind === "about") return [{ kind: t.kind, db: t.db }];
    return t.kind === "question" ? [{ kind: t.kind, db: t.db, text: t.text, name: t.name }] : [];
  });
  look.tab = state.tabs.slice(0, state.tab + 1).filter(kept).length;
  keep();
}
/** Shows a tab, and gets its rows if that hasn't happened yet. */
export function activate(i: number) {
  settle();
  state.tab = Math.max(0, Math.min(i, state.tabs.length - 1));
  state.focus = "middle";
  const t = tab();
  if ("db" in t && !Array.isArray(state.tables[t.db])) void loadTables(t.db);
  if (t.kind === "table" && !t.grid.rows.length && !t.grid.busy && !t.grid.why) void load(t, "start").then(() => { if (t.grid.filter || t.grid.find) void count(t); });
  hear();
  keepTabs();
  draw();
}

let heard: string | null | undefined;
/** What each database had counted when the page last heard of it, and when it was last compared. */
const heardOf: Record<string, string | null> = {}, comparedAt: Record<string, string | null> = {};
/** Hears about the database that is on the screen. */
export function hear() {
  const now = onScreen();
  if (now === heard) return;
  heard = now;
  listen(now, (what, pulse) => {
    if (what === "record") void loadRecord();
    else if (now && what === "changed") { heardOf[now] = pulse; void changed(now); }
    else if (now && what === "here") {
      const before = heardOf[now], again = now in heardOf;
      heardOf[now] = pulse;
      // Of production, and of a server that doesn't answer, nobody counts anything. So whoever comes back to one looks at it again.
      if (pulse === null) { if (again) void changed(now); }
      // What this page knows is from then or newer, if the database hasn't counted anything since.
      else if (before !== pulse || missed.has(now)) void changed(now, pulse);
    }
  });
}
/** Databases that the page is looking at. One that never answers mustn't keep the news of the others away. */
const looking = new Set<string>();
/** Databases of which something came while the page was looking at one. */
const missed = new Set<string>();
/** Something changed in a database. While an agent writes without a pause, looking at it may take a quarter of the time and not all of it.
 *  `since` is what the database had counted then. A comparison that is newer doesn't have to be made again. */
async function changed(name: string, since?: string) {
  if (looking.has(name)) { missed.add(name); return; }
  missed.delete(name);
  // Tabs that aren't in front read their rows again when somebody comes back to them.
  for (const o of state.tabs) if (o.kind === "table" && o.db === name && o !== tab() && o.grid.rows.length) o.grid.stale = true;
  looking.add(name);
  const start = Date.now(), t = tab();
  if (t.kind === "table" && t.db === name) await reload(t);
  // One may be on its way that knows it already.
  if (since !== undefined) await comparing[name]?.now;
  if (since === undefined || comparedAt[name] !== since) await loadChanges(name);
  await new Promise((go) => setTimeout(go, Math.max(300, 3 * (Date.now() - start))));
  looking.delete(name);
  // The one that is on the screen now, which can be another one than before. The rest waits until somebody comes back to it.
  const now = onScreen();
  if (now !== null && missed.has(now)) void changed(now);
}

export async function loadRecord() {
  try {
    state.record = (await ask<{ record: Entry[] }>("record")).record;
    if (!state.heardUpTo) state.heardUpTo = state.record[0]?.time ?? 1;
    // Somebody has given a label in a terminal, and this page has to know it.
    if (state.record.some((e) => e.what === "label" && e.time >= (state.start?.now ?? Infinity))) void refreshStart();
  } catch { /* The record is never worth a message. */ }
  draw();
}
export async function loadTables(name: string) {
  try { state.tables[name] = (await ask<{ tables: Table[] }>("structure", { database: name })).tables; } catch (e) { state.tables[name] = why(e); }
  draw();
}
/** The comparison that goes on now for each database, and the one that is wanted after it. */
const comparing: Record<string, { now: Promise<void>; next?: Promise<void> } | undefined> = {};
/** Compares a database with its checkpoint. That goes through whole tables, so it never happens twice at the same time. Whoever asks while one
 *  goes on gets the next one, which knows everything that has happened by then, and all who ask meanwhile share it. */
export function loadChanges(name: string): Promise<void> {
  if (!db(name)?.remembers) return Promise.resolve();
  const begin = () => {
    const mine: { now: Promise<void>; next?: Promise<void> } = { now: Promise.resolve() };
    comparing[name] = mine;
    draw();
    return (mine.now = compareNow(name).then(() => { if (!mine.next) { comparing[name] = undefined; draw(); } }));
  };
  const on = comparing[name];
  return on ? (on.next ??= on.now.then(begin)) : begin();
}
/** Whether what is on the screen about changes is being looked at again. */
export function isComparing(name: string) { return !!comparing[name]; }
/** Reads again what is on the screen after something was written. Only comparing takes long in a large table, so nobody waits for that. */
export async function catchUpWith(name: string, structure = false) {
  void loadChanges(name);
  await Promise.all([refreshStart(), structure && loadTables(name)]);
  await Promise.all(state.tabs.flatMap((o) => (o.kind === "table" && o.db === name ? [reload(o)] : [])));
}
async function compareNow(name: string) {
  const since = state.since[name];
  try {
    const had = db(name)?.checkpoints.length, now = await ask<Changes>("changes", { database: name, since: since ?? "" });
    // Somebody has chosen another checkpoint meanwhile, and the next round answers that.
    if (state.since[name] !== since) return;
    // The cursor stays on its row, whatever comes before it now.
    const marks = state.tabs.flatMap((t) => (t.kind === "changes" && t.db === name && t.other === undefined ? [{ t, key: rowName(shownChanges(t)[t.row]) }] : []));
    state.changes[name] = now;
    comparedAt[name] = now.pulse;
    for (const { t, key } of marks) { const at = key === undefined ? -1 : shownChanges(t).findIndex((r) => rowName(r) === key); if (at >= 0) t.row = at; }
    // A tick was for what stood there then. Once that is gone, it doesn't come back by itself.
    for (const t of state.tabs) if (t.kind === "changes" && t.db === name && t.other === undefined && t.ticks?.length) { const there = new Set(changesOf(name, t.table)?.rows.map((r) => r.id)); t.ticks = t.ticks.filter((x) => there.has(x)); }
    if (!had) await refreshStart();
  } catch (e) { if (state.since[name] === since) state.changes[name] = why(e); }
  draw();
}
/** What a tab about changes shows: what is different since the checkpoint, or from another database. */
export const changesIn = (name: string, other?: string) => (other === undefined ? state.changes[name] : state.pairs[`${name}\n${other}`]);
export const changesOf = (name: string, table: string, other?: string) => {
  const c = changesIn(name, other);
  return typeof c === "object" ? c.tables.find((t) => t.table === table) : undefined;
};
const pairing = new Set<string>();
export const isPairing = (name: string, other: string) => pairing.has(`${name}\n${other}`);
/** Holds a database against another one, in a tab of its own. What it showed before stays until the new answer is there. */
export async function compareWith(name: string, other: string, open = true) {
  const pair = `${name}\n${other}`;
  if (open) openTab({ kind: "overview", db: name, other });
  if (pairing.has(pair)) return;
  pairing.add(pair); draw();
  try { state.pairs[pair] = await ask<Pair>("compare", { database: name, other }); } catch (e) { state.pairs[pair] = why(e); }
  pairing.delete(pair);
  draw();
  void refreshStart();
}

export function openTab(t: Tab) {
  settle();
  const same = (o: Tab) => o.kind === t.kind && ("other" in o ? o.other : undefined) === ("other" in t ? t.other : undefined) && (!("db" in o) || ("db" in t && o.db === t.db)) && (!("table" in o) || ("table" in t && o.table === t.table)) && (o.kind !== "question" || (t.kind === "question" && o.number === t.number)) && (o.kind !== "event" || (t.kind === "event" && o.entry === t.entry));
  const at = state.tabs.findIndex(same);
  if (at >= 0) state.tab = at;
  else { state.tabs.splice(state.tab + 1, 0, t); state.tab++; }
  state.focus = "middle";
  if (state.narrow) state.shown = false;
  hear();
  keepTabs();
  draw();
}
/** Closes some tabs. What isn't written yet is only lost after a yes. */
export function closeTabs(which: Tab[]) {
  const some = which.filter((t) => t.kind !== "start" && state.tabs.includes(t));
  const open = some.filter((t): t is TableTab => t.kind === "table" && Object.keys(t.grid.edits).length > 0);
  const close = () => {
    const now = tab();
    const before = state.tabs.slice(0, state.tab).filter((t) => !some.includes(t)).length;
    state.tabs = state.tabs.filter((t) => !some.includes(t));
    const same = state.tabs.indexOf(now);
    activate(same >= 0 ? same : Math.min(before, state.tabs.length - 1));
  };
  if (!open.length) return some.length ? close() : undefined;
  state.confirm = { title: `Close ${open.map((t) => t.table).join(" and ")} without writing what you changed?`, points: [], yes: "Close", since: Date.now(), why: "", busy: false, go: async () => { open.forEach((t) => { t.grid.edits = {}; }); close(); } };
  draw();
}
export function closeTab() { return closeTabs([tab()]); }

const PAGE = 200;
const MOST = 5000;
export const emptyGrid = (): GridState => ({ rows: [], columns: [], kinds: [], key: [], before: false, after: false, skipped: 0, fromEnd: false, tail: 0, front: 0, moved: 0, look: 0, ticket: 0, stale: false, row: 0, column: 0, busy: false, why: "", sort: null, down: false, find: "", typed: "", filter: "", where: "", count: null, counting: false, from: null, whole: false, own: {}, origin: null, edits: {}, typing: null });
type TableTab = Extract<Tab, { kind: "table" }>;

/** The values that name a row. Without a key, its place in the table stands at the end. */
export const keyOf = (g: GridState, row: Value[]): string[] => (g.key.length ? g.key.map((k) => row[g.columns.indexOf(k)] ?? "") : [row[row.length - 1] ?? ""]);

export async function openTable(name: string, table: string) {
  const d = db(name);
  if (d?.treated_as_production && !state.warned.has(name)) {
    state.warned.add(name);
    if (state.start?.person) { state.overlay = "production"; state.overlayText = `${name}\n${table}`; draw(); return; }
  }
  if (!Array.isArray(state.tables[name])) await loadTables(name);
  const t: Tab = { kind: "table", db: name, table, grid: emptyGrid(), details: false, finding: false };
  openTab(t);
  const now = tab();
  if (now.kind === "table" && !now.grid.rows.length) await load(now, "start");
}
/** Opens a table with a filter, as when somebody follows a link. */
export async function openFiltered(name: string, table: string, filter: string) {
  await openTable(name, table);
  const t = tab();
  if (t.kind === "table" && t.table === table && t.db === name) await apply(t, { filter });
}
/** Makes a filter count, or a text that rows have to hold. */
export async function apply(t: TableTab, w: { filter?: string; find?: string }) {
  const g = t.grid;
  // A name of Redis can end with a space.
  if (w.filter !== undefined) g.filter = g.where = db(t.db)?.kind === "redis" ? w.filter : w.filter.trim();
  if (w.find !== undefined) g.find = g.typed = w.find;
  g.count = null; g.why = ""; g.from = null; g.whole = false; t.finding = false;
  keepTabs();
  await load(t, "start");
  if (g.why) return;
  if (g.filter) used((look.filters ??= {}), `${t.db}\n${t.table}`, g.filter);
  // Counting can mean reading the whole table. In production, only somebody who asks for it does that.
  if ((g.filter || g.find) && !db(t.db)?.treated_as_production) await count(t);
}
/** Counts the rows that fit. The answer to an older filter doesn't count any more. */
export async function count(t: TableTab) {
  const g = t.grid, about = `${g.filter}\n${g.find}`;
  // Everything is here already, so nobody has to ask.
  if (!g.before && !g.after && !g.skipped) { g.count = g.rows.length; return draw(); }
  g.counting = true;
  draw();
  try {
    const n = (await ask<{ rows: number }>("count", { database: t.db, table: t.table, filter: g.filter, find: g.find })).rows;
    if (about === `${g.filter}\n${g.find}`) g.count = n;
  } catch (e) { tell(`The rows can't be counted. ${why(e)}`, { bad: true }); }
  g.counting = false;
  draw();
}
const collator = new Intl.Collator("en", { numeric: true });
/** Sorts by a column, or by none. The database does it for a table, and the page for an answer. */
export async function sortBy(t: TableTab | null, g: GridState, column: string | null, down = false) {
  g.sort = column; g.down = down; g.from = null; g.whole = false;
  if (t) { keepTabs(); return load(t, "start"); }
  g.origin ??= g.rows;
  const i = column === null ? -1 : g.columns.indexOf(column), way = down ? -1 : 1;
  // What is empty stands at the end, whichever way.
  g.rows = i < 0 ? g.origin : [...g.origin].sort((a, b) => { const x = a[i], y = b[i]; return x == null || y == null ? Number(x == null) - Number(y == null) : way * (isPlain(x) && isPlain(y) ? Number(x) - Number(y) : collator.compare(x, y)); });
  g.row = 0; g.moved++;
  draw();
}
const isPlain = (v: string) => /^-?\d+(\.\d+)?(e[+-]?\d+)?$/i.test(v);
/** An answer to a question as a table of its own. */
export function gridOf(r: Rows): GridState {
  // SQLite doesn't say what it has worked out. If every value looks like a number, it is meant as one.
  const looks = (i: number) => r.rows.some((x) => x[i] != null) && r.rows.every((x) => x[i] == null || isPlain(x[i]!));
  return { ...emptyGrid(), rows: r.rows, columns: unique(r.columns), kinds: r.kinds.map((k, i) => k || (looks(i) ? "number" : "")) };
}
/** Two columns of an answer can have one name. The page needs to tell them apart. */
function unique(all: string[]): string[] {
  const seen = new Map<string, number>();
  return all.map((c) => { const n = (seen.get(c) ?? 0) + 1; seen.set(c, n); return n > 1 ? `${c} (${n})` : c; });
}

async function get(t: TableTab, w: { after: string[]; back?: boolean; limit: number }): Promise<Rows | null> {
  const g = t.grid, ticket = ++g.ticket;
  g.busy = true;
  draw();
  try {
    const r = await ask<Rows>("rows", { database: t.db, table: t.table, sort: g.sort, down: g.down, find: g.find, filter: g.filter, ...w });
    if (ticket !== g.ticket) return null;
    // Documents don't all have the same fields. A field that shows up later becomes one more column, and no column moves meanwhile.
    if (g.rows.length && r.columns.join("\n") !== g.columns.join("\n")) {
      const all = [...g.columns, ...r.columns.filter((c) => !g.columns.includes(c))];
      const fit = (from: string[]) => { const at = all.map((c) => from.indexOf(c)); return (row: Value[]) => [...at.map((i) => (i < 0 ? null : row[i] ?? null)), ...row.slice(from.length)]; };
      const kinds = all.map((c) => { const i = r.columns.indexOf(c); return (i < 0 ? "" : r.kinds[i]) || g.kinds[g.columns.indexOf(c)] || ""; });
      g.rows = g.rows.map(fit(g.columns)); r.rows = r.rows.map(fit(r.columns)); r.columns = all; r.kinds = kinds;
    }
    g.columns = r.columns; g.kinds = r.kinds; g.key = r.key ?? []; g.why = ""; g.busy = false;
    return r;
  } catch (e) {
    if (ticket === g.ticket) { g.why = why(e); g.busy = false; draw(); }
    return null;
  }
}
/** Gets rows: from the start, from the end, or more in one of the directions. */
export async function load(t: TableTab, where: "start" | "end" | "more" | "back") {
  const g = t.grid;
  // More rows can wait. A new start is what the user wants now, whatever is still on its way.
  if (g.busy && (where === "more" || where === "back")) return;
  if (where === "start" || where === "end") {
    if (tab() === t) settle();
    // Sorted by a column, the end has no key that it could begin with.
    if (where === "end" && g.sort) return;
    const r = await get(t, { after: [], back: where === "end", limit: PAGE });
    if (!r) return;
    const end = where === "end";
    Object.assign(g, { rows: r.rows, before: end && r.more, after: !end && r.more, skipped: 0, fromEnd: end, tail: 0, front: 0, row: end ? Math.max(0, r.rows.length - 1) : 0, stale: false, from: null, whole: false });
    g.moved++;
  } else if (where === "more") {
    const last = g.rows[g.rows.length - 1];
    if (!last) return;
    const r = await get(t, { after: g.sort ? [String(g.skipped + g.rows.length)] : keyOf(g, last), limit: PAGE });
    if (!r) return;
    g.rows = g.rows.concat(r.rows); g.after = r.more; g.tail = Math.max(0, g.tail - r.rows.length);
    const n = g.rows.length - MOST;
    if (n > 0) {
      // Rows that leave the page can't stay chosen, and nobody types in them any more.
      if (g.from && Math.min(g.from.row, g.row) < n) { g.from = null; g.whole = false; }
      if (g.row < n && tab() === t) settle();
      g.rows.splice(0, n); g.row = Math.max(0, g.row - n); if (g.from) g.from.row -= n; g.before = true; g.skipped += n; g.front += n; }
  } else {
    const first = g.rows[0], limit = g.sort ? Math.min(PAGE, g.skipped) : PAGE;
    if (!first || !limit) return;
    // Sorted by a column, places are counted from the start, and going back is the same as starting earlier.
    const r = await get(t, { after: g.sort ? [String(g.skipped - limit)] : keyOf(g, first), back: !g.sort, limit });
    if (!r) return;
    g.rows = r.rows.concat(g.rows); g.row += r.rows.length; if (g.from) g.from.row += r.rows.length; g.front -= r.rows.length;
    g.skipped = Math.max(0, g.skipped - r.rows.length);
    g.before = g.sort ? g.skipped > 0 : r.more;
    if (g.rows.length > MOST) {
      if (g.from && Math.max(g.from.row, g.row) >= MOST) { g.from = null; g.whole = false; }
      if (g.row >= MOST && tab() === t) settle();
      g.tail += g.rows.length - MOST; g.rows.length = MOST; g.row = Math.min(g.row, MOST - 1); g.after = true; }
  }
  draw();
  if (g.stale) void reload(t);
}
/** Gets the rows around those that can be seen once more, and stays where the user is. */
/** Nothing moves under the user's hands: not while they type in a cell or a filter, and not while a menu speaks about a row. */
const inHand = (t: TableTab) => tab() === t && (t.grid.typing !== null || !!t.finding || state.menu !== null);
/** Does what had to wait for that. */
export function catchUp() {
  const t = tab();
  if (t.kind === "table" && t.grid.stale && !t.grid.busy && !inHand(t)) void reload(t);
}
/** One question can fail although the database has never been away. The server only tells of changes, so nobody would say that it works again, and
 *  the rows would count as old for ever. So the page looks again by itself, less and less often. */
const failed = new Map<TableTab, { times: number; timer: number }>();
function askAgain(t: TableTab) {
  const had = failed.get(t), times = (had?.times ?? 0) + 1;
  clearTimeout(had?.timer);
  failed.delete(t);
  // Nobody asks production without the user. And if a newer question is on its way, that one has the answer.
  if (!t.grid.why || !t.grid.rows.length || !state.tabs.includes(t) || db(t.db)?.treated_as_production) return;
  const timer = window.setTimeout(() => {
    if (!state.tabs.includes(t) || !t.grid.why) failed.delete(t);
    else if (tab() === t) void reload(t);
    else { failed.delete(t); t.grid.stale = true; }
  }, Math.min(60_000, 500 * 2 ** times));
  failed.set(t, { times, timer });
}
export async function reload(t: TableTab) {
  const g = t.grid;
  if (g.busy || inHand(t)) { g.stale = true; return; }
  g.stale = false;
  const from = Math.max(0, g.look - 300), first = g.rows[0];
  // What stands in front of the first row isn't known, so that row stays as it is and those behind it are read.
  const keep = from === 0 && g.before && !g.sort && first ? 1 : 0;
  const after = g.sort ? [String(g.skipped + from)] : from > 0 ? keyOf(g, g.rows[from - 1]!) : keep ? keyOf(g, first!) : [];
  if (g.sort && g.skipped + from === 0) after.length = 0;
  const had = g.rows.length;
  const r = await get(t, { after, limit: Math.min(1000, Math.max(PAGE, had - from)) });
  if (!r) return askAgain(t);
  failed.delete(t);
  // Somebody began to type while the rows were on their way.
  if (inHand(t)) { g.stale = true; return; }
  // The user may have moved the cursor meanwhile, so only now it is time to look where it is.
  const id = (x: Value[] | undefined) => x && JSON.stringify(keyOf(g, x));
  const at = g.rows[g.row], mark = id(at), down = !!g.from && g.from.row <= g.row;
  const chosen = g.from ? g.rows.slice(Math.min(g.from.row, g.row), Math.max(g.from.row, g.row) + 1).map(id) : [];
  g.rows = keep ? [first!, ...r.rows] : r.rows;
  g.tail = r.more ? g.tail + Math.max(0, had - from - g.rows.length) : 0;
  g.before = g.before || from > 0; g.after = r.more; g.skipped += from; g.front += from;
  const same = g.rows.findIndex((x) => JSON.stringify(keyOf(g, x)) === mark);
  g.row = same >= 0 ? same : Math.max(0, Math.min(g.row - from, g.rows.length - 1));
  if (g.from) {
    // Exactly the same rows, one after the other, or none. Nobody has chosen a row that came in between.
    const top = g.rows.findIndex((x) => id(x) === chosen[0]);
    if (top >= 0 && chosen.every((k, i) => id(g.rows[top + i]) === k)) { g.from.row = down ? top : top + chosen.length - 1; g.row = down ? top + chosen.length - 1 : top; }
    else { g.from = null; g.whole = false; }
  }
  // A number that was exact before isn't any more. Counting again is only done where it is quick.
  if (g.count !== null) {
    g.count = null;
    const large = state.tables[t.db], about = Array.isArray(large) ? large.find((x) => x.name === t.table)?.about_rows : null;
    if ((g.filter || g.find) && !db(t.db)?.treated_as_production && (about ?? Infinity) < 200_000) void count(t);
  }
  draw();
  if (g.stale) void reload(t);
}

let questions = 0;
export function newQuestion(text = "", name = current(), own?: string) {
  if (!name) return tell("Choose a database at the left first");
  if (!Array.isArray(state.tables[name])) void loadTables(name);
  openTab({ kind: "question", db: name, number: ++questions, name: own, text, cursor: [text.length, text.length], asked: "", answer: null, milliseconds: 0, more: false, why: "", busy: false });
}
export async function runQuestion() {
  const t = tab();
  if (t.kind !== "question" || t.busy || !t.text.trim()) return;
  const question = meantText(t);
  t.busy = true;
  draw();
  try { const r = await ask<Rows>("ask", { database: t.db, question }); t.answer = gridOf(r); t.plan = null; t.milliseconds = r.milliseconds ?? 0; t.more = r.more; t.why = ""; } catch (e) { t.why = why(e); t.answer = null; t.plan = null; }
  t.asked = question;
  t.busy = false;
  remember(t.db, question);
  keepTabs();
  draw();
}

/** Shows how the database would answer the question. With `run` it really does, and measures each step. */
export async function showPlan(run = false) {
  const t = tab();
  if (t.kind !== "question" || t.busy || !t.text.trim()) return;
  // Measured is what was shown, also if the cursor stands somewhere else by now.
  const question = run && t.plan ? t.asked : meantText(t);
  t.busy = true;
  draw();
  try { t.plan = (await ask<{ plan: Plan }>("plan", { database: t.db, question, run })).plan; t.why = ""; } catch (e) { t.why = why(e); t.plan = null; }
  t.asked = question; t.answer = null; t.busy = false;
  draw();
}
export async function takeCheckpoint(name = current()) {
  if (!name || !db(name)?.remembers) return tell("Checkpoints are for local and development databases");
  tell(`Taking a checkpoint of ${name}…`);
  try {
    await ask("checkpoint", { database: name });
    delete state.since[name];
    await refreshStart();
    await loadChanges(name);
    tell(`${name} is remembered as it is now`);
  } catch (e) { tell(why(e)); }
}

const plural = (n: number, one: string) => `${n.toLocaleString("en")} ${one}${n === 1 ? "" : "s"}`;
/** Asks before rolling back: one row, a table or everything. */
/** The changes of a table that its tab shows. */
/** Ticks a row, or takes the tick away. */
export function tick(t: Extract<Tab, { kind: "changes" }>, id: string) {
  if (!shownChanges(t).some((r) => r.id === id)) return tell("This row has changed again since you chose it. Look at it once more", { bad: true });
  t.lastTick = id;
  t.ticks = t.ticks?.includes(id) ? t.ticks.filter((x) => x !== id) : [...(t.ticks ?? []), id];
  draw();
}
export function shownChanges(t: Extract<Tab, { kind: "changes" }>): Change[] {
  return (changesOf(t.db, t.table, t.other)?.rows ?? []).filter((r) => !t.without?.includes(!r.before ? "new" : !r.now ? "gone" : "changed"));
}
/** Those that are ticked and still there as they were ticked. A tick belongs to the content of a change. */
export function ticked(t: Extract<Tab, { kind: "changes" }>): Change[] {
  return t.ticks?.length ? shownChanges(t).filter((r) => t.ticks!.includes(r.id)) : [];
}
/** What a key about rows means now: the ticked ones, the selected ones, or the one with the cursor. */
export function meantChanges(): Change[] {
  const t = tab(), one = currentChange();
  if (t.kind === "changes" && ticked(t).length) return ticked(t);
  if (t.kind === "table" && t.grid.from) {
    const g = t.grid, all = changesOf(t.db, t.table), keys = new Set(g.rows.slice(Math.min(g.from!.row, g.row), Math.max(g.from!.row, g.row) + 1).map((r) => JSON.stringify(keyOf(g, r))));
    return all?.key.length ? all.rows.filter((r) => r.now && keys.has(JSON.stringify(r.key))) : [];
  }
  return one ? [one] : [];
}
/** What names a changed row, also after its values have changed again. Without a key, only all of them do. */
export const rowName = (r?: Change) => r && JSON.stringify(r.key.length ? r.key : r.now ?? r.before);
/** Asks for the name of a checkpoint. */
export function askForName(name: string, id: string) {
  state.naming = { db: name, id }; state.overlay = "name"; state.overlayText = db(name)?.checkpoints.find((p) => p.id === id)?.name ?? "";
  draw();
}
export async function nameCheckpoint(name: string, id: string, called: string) {
  try { await ask("name", { database: name, checkpoint: id, name: called }); } catch (e) { return tell(why(e), { bad: true }); }
  state.overlay = null; state.naming = null;
  await refreshStart();
  tell(`It is called ${called} now, and stays`);
}
export function compareSince(name: string, id: string) {
  state.since[name] = id;
  void loadChanges(name);
}
/** Whether somebody is in the middle of something, so that a key that they press now is meant for that. */
const isBusy = () => !!(state.menu || state.confirm || state.overlay || state.form) || !!document.activeElement?.matches("input, textarea, select, [contenteditable]");
/** Compares with a checkpoint and then asks whether to roll back to it, so that the question says what will happen. In a large table that takes
 *  a while, and meanwhile the user may have gone on to something else. */
export async function rollBackTo(name: string, id: string) {
  state.since[name] = id;
  const to = db(name)?.checkpoints.find((p) => p.id === id), when = to ? time(to.taken) : "this checkpoint";
  tell(`Comparing ${name} with ${when}…`);
  const mine = state.told;
  await loadChanges(name);
  const c = state.changes[name];
  if (state.since[name] !== id) return tell(`Another checkpoint of ${name} was chosen meanwhile, so nothing is rolled back to ${when}`);
  if (typeof c !== "object" || c.since.id !== id) return tell(typeof c === "string" ? c : `${name} couldn't be compared with ${when}`, { bad: true });
  if (state.told === mine) state.told = null;
  // A question that opens under somebody's hands could get an answer that was meant for something else.
  if (isBusy()) return tell(`${name} is compared with ${when}`, { action: { name: "Roll back…", run: () => void rollBackTo(name, id) } });
  askRollBack("everything", { db: name });
}
export function askRollBack(what: "row" | "table" | "everything", which?: { db: string; other?: string; table?: string; rows?: Change[] }) {
  const t = tab();
  // A row can only be marked in the open tab.
  const where = which ?? (what === "row" && "table" in t ? { db: t.db, other: "other" in t ? t.other : undefined, table: t.table } : meant());
  if (!where) return tell("Choose a database at the left first");
  const { db: name, other, table } = where;
  const c = changesIn(name, other), to = other === undefined ? "" : ` like ${what === "everything" ? other : `${what === "row" && (which?.rows ?? meantChanges()).length > 1 ? "those" : "the one"} in ${other}`}`;
  // Nobody may be told that nothing has changed while that isn't known yet.
  const none = (text: string) => tell(other !== undefined ? `There is no difference to ${other}` : isComparing(name) ? `${name} is being compared with its checkpoint. Try again in a moment` : text);
  if (typeof c !== "object") return c ? tell(c, { bad: true }) : none(`There is nothing to roll back in ${name}`);
  if (what === "everything" && !c.tables.length && !c.others.length) return none(`Nothing has changed in ${name} since the checkpoint`);
  const one = c.tables.find((x) => x.table === table);
  let keys: Value[][] | undefined, edits: Written[] | undefined;
  const points: string[] = [];
  const doing = (gone: number, changed: number, fresh: number) => to
    ? [gone && `adds ${plural(gone, "row")}`, changed && `changes ${plural(changed, "row")}`, fresh && `removes ${plural(fresh, "row")} that ${fresh === 1 ? "is" : "are"} only here`]
    : [gone && `puts back ${plural(gone, "row")}`, changed && `changes ${plural(changed, "row")} back`, fresh && `removes ${plural(fresh, "new row")}`];
  // Another database was held against this one, and that moment has a name as well.
  const since = c.since;
  if (!since) return tell(`Only databases whose rows can be compared can be made alike`, { bad: true });
  let title = to ? `Make ${name}${to}?` : `Roll back everything in ${name} to ${time(since.taken)}?`;
  if (what !== "everything") {
    if (!one) return none("Nothing has changed in this table");
    title = to ? `Make ${one.table} in ${name}${to}?` : `Roll back ${one.table} in ${name} to ${time(since.taken)}?`;
    if (what === "row") {
      const chosen = which?.rows ?? meantChanges();
      if (!chosen.length) return none("This row hasn't changed");
      // An id is about what stands in a row. Somebody may have changed it since it was chosen, also while its menu was open.
      const rows = chosen.flatMap((r) => one.rows.find((x) => x.id === r.id) ?? []), row = rows[0];
      if (!row || rows.length < chosen.length) return tell(`${chosen.length === 1 ? "This row" : "One of these rows"} has changed again since you chose it. Look at it once more`, { bad: true });
      if (!one.key.length) return tell("This table has no key, so it can only be rolled back as a whole");
      keys = rows.map((r) => r.key);
      title = `${to ? "Make" : "Roll back"} ${rows.length === 1 ? "this row" : `these ${rows.length} rows`} of ${one.table} in ${name}${to || ` to ${time(since.taken)}`}?`;
      // Exactly these, with their values, because a cursor or a tick is easily somewhere else than one thinks.
      edits = rows.map((r) => ({ row: r.key.join(", "), remove: !r.before, back: !r.now, cells: r.before && r.now ? one.columns.flatMap((column, i) => (r.before![i] !== r.now![i] ? [{ column, was: r.now![i] ?? null, now: r.before![i] ?? null }] : [])) : [] }));
      const listed = one.rows.length < one.new + one.changed + one.gone;
      if (listed && t.kind === "table" && t.grid.from && !which?.rows) points.push("More rows of this table have changed than Rowcomb lists here. Others in your selection aren't among these.");
      if (rows.length === 1) points.push(!row.before ? (to ? `Removes the row, because it is only in ${name}.` : "Removes the row, because it is new.") : !row.now ? (to ? "Adds the row." : "Puts the row back.") : to ? `Takes the values from ${other}.` : "Puts the old values back.");
      else {
        const of = (f: (r: Change) => boolean) => rows.filter(f).length, gone = of((r) => !r.now), changed = of((r) => !!r.now && !!r.before), fresh = of((r) => !r.before);
        points.push(doing(gone, changed, fresh).filter(Boolean).join(", ").replace(/^./, (x) => x.toUpperCase()) + ".");
      }
    }
  }
  if (!keys) {
    const all = what === "everything" ? c.tables : [one!];
    const sum = (f: (t: (typeof all)[0]) => number) => all.reduce((n, t) => n + f(t), 0);
    const parts = doing(sum((t) => t.gone), sum((t) => t.changed), sum((t) => t.new)).filter(Boolean) as string[];
    if (parts.length) points.push(parts.join(", ").replace(/^./, (x) => x.toUpperCase()) + ".");
    for (const t of all) {
      if (t.made) points.push(to ? `Removes the table ${t.table}, which is only here.` : `Removes the new table ${t.table}.`);
      if (t.dropped) points.push(to ? `Makes the table ${t.table}, with its rows.` : `Makes the table ${t.table} again.`);
      if (t.structure.length) points.push(`Makes ${t.table} again as it ${to ? `is in ${other}` : "was"}: ${t.structure.join(", ").toLowerCase()}.`);
    }
    if (what === "everything" && c.others.length) points.push(`${to ? "Makes alike" : "Takes back"}: ${c.others.join(", ").toLowerCase()}.`);
  }
  if (c.careful) points.push(`${c.careful}.`);
  if (to && ["postgresql", "mysql"].includes(db(name)?.kind ?? "")) points.push("Who owns what, and who may do what, stays as it is here.");
  points.push("First takes a checkpoint of now, so this can be rolled back too.", `If any of this changed again since you looked, nothing is ${to ? "changed" : "rolled back"}.`);
  state.confirm = {
    title, edits, points, yes: to ? "Make It Alike" : "Roll Back", since: Date.now(), why: "", busy: false,
    go: async () => {
      // The database's changes as they were on the screen, all of them and not only those that are listed.
      try { await ask(to ? "make-like" : "rollback", { database: name, other, since: since.id, seen: what === "everything" ? c.seen : one!.seen, ...(what === "everything" ? {} : { table }), ...(keys ? { keys } : {}) }); } catch (e) { void (other === undefined ? loadChanges(name) : compareWith(name, other, false)); throw e; }
      await catchUpWith(name, true);
      if (other !== undefined) void compareWith(name, other, false);
      tell(to ? `Done. It is as in ${other} now` : `Rolled back in ${name}`, to ? { action: { name: "Show what changed", run: () => openTab({ kind: "overview", db: name }) } } : undefined);
    },
  };
  draw();
}

/** The change that the cursor is on, in a comparison or in a table. */
export function currentChange() {
  const t = tab();
  if (t.kind === "changes") return shownChanges(t)[t.row];
  if (t.kind === "table") {
    const row = t.grid.rows[t.grid.row];
    const c = changesOf(t.db, t.table);
    return row && c?.key.length ? c.rows.find((r) => r.now && JSON.stringify(r.key) === JSON.stringify(keyOf(t.grid, row))) : undefined;
  }
  return undefined;
}
export async function review(which?: Change[]) {
  const t = tab();
  if (t.kind !== "changes" || t.other !== undefined) return;
  const some = which ?? (ticked(t).length ? ticked(t) : currentChange() ? [currentChange()!] : []), one = some[0];
  if (!one) return;
  const on = some.some((r) => !r.reviewed);
  some.forEach((r) => { r.reviewed = on; });
  // One after the other: the cursor goes on by itself.
  if (on && !which && some.length === 1 && t.row < shownChanges(t).length - 1) t.row++;
  if (some.length > 1) t.ticks = [];
  draw();
  try { await ask("review", { database: t.db, ids: some.map((r) => r.id), on }); } catch (e) { tell(why(e)); }
}
export async function reviewTable() {
  const t = tab();
  if (t.kind !== "changes" || t.other !== undefined) return;
  const c = changesOf(t.db, t.table);
  if (!c) return;
  const on = c.rows.some((r) => !r.reviewed);
  c.rows.forEach((r) => (r.reviewed = on));
  draw();
  try { await ask("review", { database: t.db, ids: c.rows.map((r) => r.id), on }); } catch (e) { tell(why(e)); }
}
export async function stricter(name: string) {
  try { await ask("label", { database: name, label: "production" }); await refreshStart(); tell(`${name} is production now`); } catch (e) { tell(why(e)); }
}

const two = (n: number) => String(n).padStart(2, "0");
/** A time of today as 14:02, and any other with its day. */
export function time(seconds: number): string {
  const d = new Date(seconds * 1000), now = new Date();
  const clock = `${two(d.getHours())}:${two(d.getMinutes())}`;
  return d.toDateString() === now.toDateString() ? clock : `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())} ${clock}`;
}
