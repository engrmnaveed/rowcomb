// Changing rows by hand. Nothing is written until the user has seen all of it once more.
import { meantText, remember } from "./question";
import { ask, type Table, type Value } from "./api";
import { db, draw, keyOf, loadChanges, loadTables, nothing, refreshStart, reload, state, tab, tell, type GridState } from "./state";

export interface Edit { key: string[]; was: Record<string, Value>; now: Record<string, Value>; remove: boolean }

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
/** Only local and development databases can be changed here. For the others there is the user's own terminal. */
// These are functions and no constants, because the list of actions takes them while the modules are still being put together.
export function mayChange(name: string) { const d = db(name); return !!d && (d.label === "local" || d.label === "development") && d.remembers; }

function here() {
  const t = tab();
  if (t.kind !== "table" || !mayChange(t.db)) return undefined;
  const row = t.grid.rows[t.grid.row], column = t.grid.columns[t.grid.column];
  return { t, g: t.grid, row, column, table: tableOf(t.db, t.table) };
}
export function tableOf(name: string, table: string): Table | undefined {
  const all = state.tables[name];
  return Array.isArray(all) ? all.find((x) => x.name === table) : undefined;
}
export function canChange() { const h = here(); return !!h && !!h.g.key.length && !!h.row && state.focus === "middle"; }
export function canAdd() { const h = here(); return !!h && ["table", "keys", "collection"].includes(h.table?.kind ?? ""); }
export const pending = (g: GridState) => Object.values(g.edits);
export function hasPending() { const t = tab(); return t.kind === "table" && pending(t.grid).length > 0; }
export const editOf = (g: GridState, row: Value[]): Edit | undefined => (g.key.length ? g.edits[JSON.stringify(keyOf(g, row))] : undefined);

/** The value of a cell as it will be. */
export function cellOf(g: GridState, row: Value[], i: number): Value {
  const e = editOf(g, row), name = g.columns[i]!;
  return e && name in e.now ? e.now[name]! : row[i] ?? null;
}

export function startTyping() {
  const h = here();
  if (!h?.row || !h.column) return;
  if (h.table?.columns.find((c) => c.name === h.column)?.generated) return tell("The database works out this value itself");
  h.g.typing = cellOf(h.g, h.row, h.g.column) ?? "";
  draw();
}
/** Ends typing because the user does something else. What was typed waits with the other changes, and nothing is lost. */
export function settle() {
  const h = here(), typed = h?.g.typing;
  if (!h || typed == null) return;
  if (h.row && h.column && typed !== (cellOf(h.g, h.row, h.g.column) ?? "")) setCell(typed);
  h.g.typing = null;
}
export function setCell(value: Value) {
  const h = here();
  if (!h?.row || !h.column) return;
  const { g, row, column } = h, id = JSON.stringify(keyOf(g, row)), old = row[g.column] ?? null;
  const e = g.edits[id] ?? { key: keyOf(g, row), was: {}, now: {}, remove: false };
  if (value === old) { delete e.now[column]; delete e.was[column]; } else { e.was[column] = old; e.now[column] = value; e.remove = false; }
  if (Object.keys(e.now).length || e.remove) g.edits[id] = e; else delete g.edits[id];
  g.typing = null;
  draw();
}
export function removeRow() {
  const h = here();
  if (!h?.row) return;
  const { g } = h, last = g.whole && g.from ? g.from.row : g.row, some = g.rows.slice(Math.min(last, g.row), Math.max(last, g.row) + 1);
  const ids = some.map((row) => JSON.stringify(keyOf(g, row))), back = ids.every((id) => g.edits[id]?.remove);
  some.forEach((row, n) => {
    if (back) delete g.edits[ids[n]!];
    // Every value that is on the screen counts, so nobody removes a row that has changed in the meantime.
    else g.edits[ids[n]!] = { key: keyOf(g, row), was: Object.fromEntries(g.columns.map((c, i) => [c, row[i] ?? null])), now: {}, remove: true };
  });
  draw();
}
export function dropEdits() {
  const t = tab();
  if (t.kind !== "table") return;
  const n = pending(t.grid).length;
  t.grid.edits = {};
  tell(`${plural(n, "change")} dropped`);
}

const short = (v: Value | undefined) => (v == null ? nothing() : v.length > 60 ? `“${v.slice(0, 60)}…”` : v === "" ? "empty text" : v);
async function send(name: string, table: string, edits: object[], keys: Value[][]) {
  const done = await ask<{ before: { id: string }; written: object }>("edit", { database: name, table, edits });
  const lost = tableOf(name, table)?.too_large;
  state.last = lost ? null : { db: name, table, since: done.before.id, keys, written: done.written };
  await Promise.all([refreshStart(), loadChanges(name)]);
  for (const o of state.tabs) if (o.kind === "table" && o.db === name) void reload(o);
  tell("Written", lost ? {} : { action: { name: "Take back", run: takeBack } });
}
const first = (name: string, table: string) => (tableOf(name, table)?.too_large ? `${table} is too large to copy, so this can't be taken back.` : FIRST);
const FIRST = "First takes a checkpoint, so this can be taken back.", SAME = "If somebody has changed one of these rows since you looked, nothing is written.";

export function write() {
  const t = tab();
  if (t.kind !== "table") return;
  const all = pending(t.grid);
  if (!all.length) return tell("There is nothing to write");
  const lines = all.slice(0, 15).map((e) => `${e.key.join(", ")}: ${e.remove ? "the row is removed" : Object.keys(e.now).map((c) => `${c} from ${short(e.was[c])} to ${short(e.now[c])}`).join(", ")}`);
  if (all.length > 15) lines.push(`And ${plural(all.length - 15, "more row")}.`);
  state.confirm = {
    title: `Write ${plural(all.length, "changed row")} to ${t.table} in ${t.db}?`, points: [...lines, first(t.db, t.table), SAME], yes: "Write", doing: "Writing…", since: Date.now(), why: "", busy: false,
    go: async () => {
      const edits = all.map((e) => (e.remove ? { what: "remove", key: e.key, was: e.was } : { what: "set", key: e.key, was: e.was, now: e.now }));
      // A key that was changed itself names another row afterwards, and both have to be taken back.
      const keys = all.flatMap((e) => { const next = t.grid.key.map((k, i) => (k in e.now ? e.now[k]! : e.key[i]!)); return JSON.stringify(next) === JSON.stringify(e.key) ? [e.key] : [e.key, next]; });
      await send(t.db, t.table, edits, keys);
      t.grid.edits = {};
    },
  };
  draw();
}

export function openForm() {
  const h = here();
  if (!h) return;
  state.form = { db: h.t.db, table: h.t.table, values: {} };
  draw();
}
export function writeForm() {
  const f = state.form;
  if (!f) return;
  const given = Object.entries(f.values).filter(([, v]) => v !== undefined);
  const table = tableOf(f.db, f.table);
  state.confirm = {
    title: `Add a row to ${f.table} in ${f.db}?`, yes: "Add", doing: "Adding…", since: Date.now(), why: "", busy: false,
    points: [...given.map(([c, v]) => `${c}: ${short(v!)}`), given.length ? "Everything else gets what the table gives by itself." : "Every column gets what the table gives by itself.", first(f.db, f.table)],
    go: async () => {
      const known = table?.key.every((k) => k in f.values);
      await send(f.db, f.table, [{ what: "add", now: f.values }], known ? [table!.key.map((k) => f.values[k]!)] : []);
      if (!known) { state.last = null; tell("Written. The database gave it a key of its own. To take it back, look at the changes", { action: { name: "Show changes", run: () => { state.left = "changes"; state.shown = true; state.focus = "left"; draw(); } } }); }
      state.form = null;
    },
  };
  draw();
}

export function takeBack() {
  const l = state.last;
  if (!l) return tell("There is nothing to take back");
  state.confirm = {
    title: `Take back your last change in ${l.table}?`, points: [`Puts ${plural(l.keys.length, "row")} back as before.`, "First takes a checkpoint of now, so this can be rolled back too.", "If somebody has changed one of these rows since, nothing is taken back."], yes: "Take Back", doing: "Taking back…", since: Date.now(), why: "", busy: false,
    go: async () => {
      await ask("take-back", { database: l.db, table: l.table, since: l.since, keys: l.keys, written: l.written });
      state.last = null;
      await Promise.all([refreshStart(), loadChanges(l.db)]);
      for (const o of state.tabs) if (o.kind === "table" && o.db === l.db) void reload(o);
      tell("Taken back");
    },
  };
  draw();
}

/** Runs what stands in a question although it changes data, after a look at how many rows it is about. */
export async function runChange() {
  const t = tab();
  if (t.kind !== "question" || t.busy || !t.text.trim() || !mayChange(t.db)) return;
  // The same text is tried, shown and written, whatever happens to the field in the meantime.
  const statement = meantText(t);
  t.busy = true;
  draw();
  let rows: number | null = null, large: string[] = [];
  try { ({ rows, too_large: large } = await ask<{ rows: number | null; too_large: string[] }>("try", { database: t.db, statement })); t.why = ""; } catch (e) { t.why = e instanceof Error ? e.message : String(e); }
  t.busy = false;
  if (t.why) return draw();
  if (rows === 0) { t.why = "It would change no row, so nothing was written."; return draw(); }
  state.confirm = {
    title: rows === null ? `Run this in ${t.db}?` : `Change ${plural(rows, "row")} in ${t.db}?`, yes: "Run", doing: "Running…", since: Date.now(), why: "", busy: false,
    text: statement,
    points: [rows === null ? "This database can't try it without doing it, so how much it changes isn't known." : "It was tried, and taken back again. If it is about another number of rows now, nothing is written.", FIRST, ...(large.length ? [`But not there, because it is too large to copy: ${large.join(", ")}.`] : [])],
    go: async () => {
      await ask("change", { database: t.db, statement, rows });
      remember(t.db, statement);
      t.answer = null;
      await Promise.all([refreshStart(), loadChanges(t.db), loadTables(t.db)]);
      for (const o of state.tabs) if (o.kind === "table" && o.db === t.db) void reload(o);
      const c = state.changes[t.db];
      tell(`Written${typeof c === "object" && c.tables.length ? ". Alt+0 shows what is different" : ""}`);
    },
  };
  draw();
}
