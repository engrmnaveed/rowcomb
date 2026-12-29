// What stands in each menu. Everything that has a key shows it, so that the menus teach the keys.
import { openAddons } from "./addon";
import type { Change, Table } from "./api";
import { canAdd, canChange, mayChange, setCell, tableOf } from "./edit";
import { moveColumn, setWidth } from "./grid";
import { actions } from "./keys";
import { languageOf, tableName } from "./lang";
import { openItem, showDatabase } from "./left";
import { columnsLook, keep, look } from "./look";
import type { Entry, Item } from "./menu";
import { chooseFile } from "./bring";
import { copy, copyText, heldIn, lookId, range, save, several, shown, within, type Source } from "./select";
import { newTable, shapeColumn, shapeTable } from "./shaping";
import { apply, askForName, askRollBack, changesOf, closeTabs, compareWith, compareSince, db, draw, loadTables, meantChanges, newQuestion, review, rollBackTo, tick, ticked, openFiltered, openTab, openTable, setTheme, sortBy, state, takeCheckpoint, type GridState, type Tab } from "./state";

type TableTab = Extract<Tab, { kind: "table" }>;
export const mac = /Mac|iPhone|iPad/.test(navigator.platform);
/** A key as people know it on their computer. */
export function keyOfAction(name: string): string | undefined {
  const a = actions.find((x) => x.name === name), own = mac ? a?.also?.find((k) => k.startsWith("Cmd+")) : undefined;
  return own ? own.replace("Cmd+", "⌘") : a?.key;
}
/** An action as a line of a menu, if it makes sense right now. */
export function act(name: string, more: Partial<Item> = {}): Item | null {
  const a = actions.find((x) => x.name === name);
  return a && (!a.when || a.when()) ? { name, key: keyOfAction(name), run: a.run, ...more } : null;
}
export const short = (v: string) => (v.length > 24 ? `${v.slice(0, 24)}…` : v);

export function headerMenu(t: TableTab | null, g: GridState, s: Source, i: number): Entry[] {
  const name = g.columns[i]!, l = lookId(s) ? columnsLook(lookId(s)!) : g.own, held = heldIn(g, s).has(name), all = shown(g, s), n = all.indexOf(i), lang = languageOf(s.db);
  const redis = db(s.db)?.kind === "redis";
  const hide = () => { l.hidden = [...(l.hidden ?? []), name]; if (g.column === i) g.column = all[n + 1] ?? all[n - 1] ?? i; within(g, s); keep(); draw(); };
  return [
    { name: "Sort up", icon: "up", checked: g.sort === name && !g.down, run: () => void sortBy(t, g, name) },
    { name: "Sort down", icon: "down", checked: g.sort === name && g.down, run: () => void sortBy(t, g, name, true) },
    g.sort !== null && { name: "Don't sort", run: () => void sortBy(t, g, null) },
    "-",
    t && !redis && { name: `Filter by ${short(name)}…`, icon: "filter", key: keyOfAction("Filter Rows"), run: () => { t.grid.where = lang.and(t.grid.filter, lang.begin(name)); t.finding = "where"; draw(); } },
    "-",
    { name: "Fit to what is in it", key: "double-click the edge", run: () => setWidth(g, s, i, "fit") },
    { name: "Fit all columns", run: () => { for (const x of all) setWidth(g, s, x, "fit"); } },
    { name: held ? "Let it scroll" : "Hold it in place", icon: "pin", run: () => { const now = [...heldIn(g, s)]; l.pinned = held ? now.filter((c) => c !== name) : [...now, name]; keep(); draw(); } },
    n > 0 && { name: "Move left", key: keyOfAction("Move This Column Left"), run: () => moveColumn(g, s, i, n - 1) },
    n < all.length - 1 && { name: "Move right", key: keyOfAction("Move This Column Right"), run: () => moveColumn(g, s, i, n + 2) },
    all.length > 1 && { name: "Hide", run: hide },
    "-",
    ...columnsMenu(g, s),
    "-",
    t && shapeColumn(t.db, t.table, name),
    { name: "Copy its name", icon: "copy", run: () => void copyText(name, "The name") },
  ];
}
/** Which columns are shown, and the way back to how it was. */
export function columnsMenu(g: GridState, s: Source, open = false): Entry[] {
  const l = lookId(s) ? columnsLook(lookId(s)!) : g.own, hidden = new Set(l.hidden);
  const each = g.columns.map((c): Item => ({ name: c, checked: !hidden.has(c), run: () => { l.hidden = hidden.has(c) ? [...hidden].filter((x) => x !== c) : [...hidden, c]; if (l.hidden.length === g.columns.length) l.hidden = []; within(g, s); keep(); draw(); } }));
  return [
    ...(open ? [...each, "-" as const, hidden.size > 0 && { name: "Show all", run: () => { l.hidden = []; keep(); draw(); } }] : [{ name: hidden.size ? `Columns, ${hidden.size} hidden` : "Columns", icon: "columns" as const, items: each }]),
    Object.keys(l).length > 0 && { name: "Arrange columns as they were", icon: "undo", run: () => { delete l.hidden; delete l.order; delete l.widths; delete l.pinned; keep(); draw(); } },
  ];
}
export const forms = (g: GridState, s: Source): Item[] => [
  { name: "CSV", run: () => copy(g, s, "csv") }, { name: "JSON", run: () => copy(g, s, "json") }, { name: "Markdown", run: () => copy(g, s, "markdown") },
  ...(["mongodb", "redis"].includes(db(s.db)?.kind ?? "") ? [] : [{ name: "SQL insert", run: () => copy(g, s, "sql") }]),
];
export const saveMenu = (g: GridState, s: Source): Entry[] => [{ name: "Save as CSV", icon: "save", run: () => void save(g, s, "csv") }, { name: "Save as JSON", run: () => void save(g, s, "json") }];

export const copies = (g: GridState, s: Source): Entry[] => [
  { name: several(g) ? `Copy ${range(g, s).whole ? "rows" : "values"}` : "Copy", key: mac ? "⌘C" : "Ctrl+C", icon: "copy", run: () => copy(g, s, "text") },
  { name: "Copy as", items: forms(g, s) },
];
export function cellMenu(t: TableTab | null, g: GridState, s: Source): Entry[] {
  const row = g.rows[g.row], name = g.columns[g.column], many = several(g);
  if (!row || name === undefined) return [];
  const v = row[g.column] ?? null, kind = g.kinds[g.column] ?? "", l = languageOf(s.db), redis = db(s.db)?.kind === "redis", r = range(g, s);
  const only = (more: string) => () => { if (t) void apply(t, { filter: l.and(t.grid.filter, more) }); };
  const links = t ? (tableOf(t.db, t.table)?.links ?? []).filter((x) => x.columns.includes(name) && v !== null) : [];
  const shownValue = v === null ? "nothing" : `“${short(v)}”`, canFilter = t && !many && (!redis || name === "key") && (v === null || v.length < 200);
  return [
    !many && act("Change This Cell", { name: "Change", icon: "edit", strong: true }),
    !many && canChange() && v !== null && act("Empty This Cell (NULL)", { name: "Empty it (NULL)" }),
    !many && canChange() && v === null && /char|text|string|^$/i.test(kind) && { name: "Make it an empty text", run: () => setCell("") },
    !many && canChange() && v === null && kind.startsWith("bool") && { name: "Set to true", run: () => setCell("true") },
    "-",
    ...copies(g, s),
    "-",
    canFilter && !!l.is(name, v, kind) && { name: `Only with ${shownValue}`, icon: "filter", run: only(l.is(name, v, kind)) },
    canFilter && !!l.isNot(name, v, kind) && { name: `Without ${shownValue}`, run: only(l.isNot(name, v, kind)) },
    canFilter && v !== null && !!l.than(name, ">", v, kind) && { name: "Greater or smaller", items: ([[">", "Greater"], [">=", "Greater or the same"], ["<", "Smaller"], ["<=", "Smaller or the same"]] as const).map(([sign, what]) => ({ name: `${what}: ${sign} ${short(v)}`, run: only(l.than(name, sign, v, kind)) })) },
    ...links.map((link): Item => ({ name: `Show its row in ${link.to}`, icon: "link", run: () => followLink(t!, link) })),
    ...(t ? backLinks(t, row.map((x) => x ?? null), g) : []),
    "-",
    t && act("Whole Row", { name: "Show the whole row" }),
    t && meantChanges().length > 0 && act("Roll Back This Row", { name: meantChanges().length > 1 ? `Roll back ${meantChanges().length} changed rows…` : "Roll back this row…", icon: "undo" }),
    canAdd() && act("Add a Row", { name: "Add a row…", icon: "plus" }),
    canChange() && act("Remove This Row", { name: many && r.whole ? "Remove these rows" : "Remove this row", icon: "trash" }),
    "-",
    ...saveMenu(g, s),
  ];
}
/** Opens the row that a link points to. */
export function followLink(t: TableTab, link: Table["links"][number]) {
  const g = t.grid, row = g.rows[g.row], l = languageOf(t.db);
  if (!row) return;
  const to = tableOf(t.db, link.to);
  const filter = link.to_columns.reduce((f, c, i) => { const from = g.columns.indexOf(link.columns[i]!); return l.and(f, l.is(c, row[from] ?? null, to?.columns.find((x) => x.name === c)?.kind ?? g.kinds[from] ?? "")); }, "");
  void openFiltered(t.db, link.to, filter);
}
/** Tables whose rows point to this one. */
function backLinks(t: TableTab, row: (string | null)[], g: GridState): Entry[] {
  const all = state.tables[t.db], l = languageOf(t.db);
  if (!Array.isArray(all)) return [];
  const some = all.flatMap((x) => x.links.filter((k) => k.to === t.table).map((k) => ({ from: x, k })));
  if (!some.length) return [];
  return [{
    name: "Rows that point here", icon: "link",
    items: some.map(({ from, k }) => ({ name: `${from.name}, by ${k.columns.join(", ")}`, run: () => void openFiltered(t.db, from.name, k.columns.reduce((f, c, i) => l.and(f, l.is(c, row[g.columns.indexOf(k.to_columns[i]!)] ?? null, from.columns.find((x) => x.name === c)?.kind ?? "")), "")) })),
  }];
}

export function tabMenu(i: number): Entry[] {
  const t = state.tabs[i]!, rest = state.tabs.filter((o) => o !== t);
  return [
    t.kind !== "start" && { name: "Close", icon: "close", key: keyOfAction("Close Tab"), run: () => closeTabs([t]) },
    rest.length > 1 && { name: "Close the others", run: () => closeTabs(rest) },
    i < state.tabs.length - 1 && { name: "Close those to the right", run: () => closeTabs(state.tabs.slice(i + 1)) },
    state.tabs.length > 1 && { name: "Close all", run: () => closeTabs(state.tabs) },
    "-",
    ..."table" in t ? tableEntries(t.db, t.table) : [],
  ];
}
/** What can be done with a table, wherever it stands. */
export function tableEntries(name: string, table: string): Entry[] {
  const c = state.changes[name], changed = typeof c === "object" && c.tables.some((x) => x.table === table), kind = db(name)?.kind;
  const question = kind === "mongodb" ? `db.getCollection(${JSON.stringify(table)}).find({})` : kind === "redis" ? "" : `select * from ${tableName(name, table)}\nwhere `;
  return [
    { name: "Open", icon: "table", run: () => void openTable(name, table) },
    { name: "Structure", icon: "structure", run: () => { if (!Array.isArray(state.tables[name])) void loadTables(name); openTab({ kind: "structure", db: name, table }); } },
    { name: "Ask about it", icon: "question", run: () => newQuestion(question, name) },
    mayChange(name) && kind !== "redis" && ["table", "collection"].includes(tableOf(name, table)?.kind ?? "") && { name: "Bring in a file…", icon: "save", run: () => chooseFile(name, table) },
    shapeTable(name, table),
    changed && "-",
    changed && { name: "Compare with the checkpoint", icon: "changes", run: () => openTab({ kind: "changes", db: name, table, row: 0, wide: null }) },
    changed && { name: "Roll back this table…", icon: "undo", run: () => askRollBack("table", { db: name, table }) },
    "-",
    { name: "Copy its name", icon: "copy", run: () => void copyText(table, "The name") },
  ];
}
export function databaseMenu(name: string): Entry[] {
  const d = db(name), c = state.changes[name], changed = typeof c === "object" && (c.tables.length > 0 || c.others.length > 0);
  const open = state.focus === "left" && state.shown && state.left === "databases" && state.open.has(name);
  if (d?.addon) return [
    { name: "Open it with an add-on…", icon: "plus", strong: true, run: () => openAddons(name) },
    "-",
    { name: "Copy its name", icon: "copy", run: () => void copyText(name, "The name") },
    { name: "Copy its address, without the password", run: () => void copyText(d.address, "The address") },
  ];
  // Of Redis and ClickHouse nothing is known but the rows.
  const others = (state.start?.databases ?? []).filter((o) => o.kind === d?.kind && o.name !== name && (!["redis", "clickhouse"].includes(o.kind) || (o.remembers && !!d?.remembers)));
  return [
    { name: open ? "Fold it up" : "Show its tables", icon: "table", run: () => (open ? openItem({ kind: "db", db: name }) : showDatabase(name)) },
    { name: "New question", icon: "question", key: keyOfAction("New Question"), run: () => newQuestion("", name) },
    { name: "About it", icon: "database", run: () => openTab({ kind: "about", db: name }) },
    { name: "Refresh", icon: "refresh", run: () => void loadTables(name) },
    mayChange(name) && d?.kind !== "redis" && { name: "New table…", icon: "table", run: newTable(name) },
    mayChange(name) && d?.kind !== "redis" && { name: "Make a table of a file…", icon: "plus", run: () => chooseFile(name, null) },
    (d?.remembers || others.length > 0) && "-",
    others.length > 0 && { name: "Compare it with", icon: "changes", items: others.map((o) => ({ name: o.name, run: () => void compareWith(name, o.name) })) },
    d?.remembers && { name: "What changed", icon: "changes", key: keyOfAction("What Changed in This Database"), run: () => openTab({ kind: "overview", db: name }) },
    d?.remembers && { name: "Remember it as it is now", icon: "clock", key: keyOfAction("Remember This State"), run: () => void takeCheckpoint(name) },
    changed && { name: "Roll back everything…", icon: "undo", key: keyOfAction("Roll Back Everything"), run: () => askRollBack("everything", { db: name }) },
    "-",
    { name: "Copy its name", icon: "copy", run: () => void copyText(name, "The name") },
    { name: "Copy its address, without the password", run: () => void copyText(d?.address ?? "", "The address") },
    d?.added && { name: "Copy the command that removes it", run: () => void copyText(`rowcomb disconnect ${name}`, "The command for your own terminal") },
    d && !d.label && { name: "Copy the command that gives it a label", run: () => void copyText(`rowcomb label ${name} staging`, "The command for your own terminal") },
  ];
}
/** What can be done with one row of a comparison, or with all that are ticked if it is one of them. `column` is the one under the mouse. */
export function changeMenu(t: Extract<Tab, { kind: "changes" }>, r: Change, column?: string): Entry[] {
  const c = changesOf(t.db, t.table, t.other), marked = ticked(t), some = marked.some((x) => x.id === r.id) ? marked : [r], n = some.length, l = languageOf(t.db);
  const i = column === undefined || !c ? -1 : c.columns.indexOf(column), was = r.before?.[i], is = r.now?.[i], kind = (k: string) => tableOf(t.db, t.table)?.columns.find((x) => x.name === k)?.kind ?? "";
  return [
    mayChange(t.db) && !!c?.key.length && { name: `${t.other === undefined ? "Roll back" : "Make"} ${n > 1 ? `these ${n} rows` : "this row"}${t.other === undefined ? "" : ` like in ${t.other}`}…`, icon: "undo", key: keyOfAction("Roll Back This Row"), strong: true, run: () => askRollBack("row", { db: t.db, other: t.other, table: t.table, rows: some }) },
    act("Mark as Reviewed", { name: some.every((x) => x.reviewed) ? "Not reviewed" : "Reviewed", icon: "check", run: () => void review(some) }),
    act("Tick This Row", { name: t.ticks?.includes(r.id) ? "Take the tick away" : "Tick it", run: () => tick(t, r.id) }),
    "-",
    was != null && { name: t.other === undefined ? "Copy the value as it was" : `Copy the value in ${t.other}`, icon: "copy", run: () => void copyText(was, "The old value") },
    is != null && is !== was && { name: t.other === undefined ? "Copy the value as it is" : `Copy the value in ${t.db}`, icon: was == null ? "copy" : undefined, run: () => void copyText(is, "The new value") },
    "-",
    !!r.now && !!c?.key.length && { name: "Show it in the table", icon: "table", run: () => void openFiltered(t.db, t.table, c.key.reduce((f, k, j) => l.and(f, l.is(k, r.key[j] ?? null, kind(k))), "")) },
    act("Only What Differs", { checked: !!look.onlyDifferent }),
  ];
}
export function checkpointMenu(name: string, id: string): Entry[] {
  const c = state.changes[name], on = typeof c === "object" && c.since.id === id, p = db(name)?.checkpoints.find((x) => x.id === id);
  return [
    { name: "Compare with it", icon: "changes", checked: on, run: () => { compareSince(name, id); openTab({ kind: "overview", db: name }); } },
    // The question comes after the comparison, so that it says what will happen.
    { name: "Roll back everything to it…", icon: "undo", run: () => void rollBackTo(name, id) },
    "-",
    !p?.name && { name: "Keep it under a name…", icon: "mark", run: () => askForName(name, id) },
    !!p?.name && { name: "Copy the command that gives it another name", icon: "mark", run: () => void copyText(`rowcomb keep ${name} ${id} "${p.name}"`, "The command for your own terminal") },
    // An agent can press what is on this page, and it must never take away the way back.
    { name: "Copy the command that deletes it", run: () => void copyText(`rowcomb forget ${name} ${id}`, "The command for your own terminal") },
  ];
}
export const goneEntry = (): Item => ({ name: "Show rows that are gone", checked: !look.noGone, key: keyOfAction("Hide or Show Gone Rows"), run: () => { look.noGone = !look.noGone; keep(); draw(); } });

export const themeEntries = (): Entry[] => ([["Light", "sun", "light"], ["Dark", "moon", "dark"], ["As the system", "screen", undefined]] as const).map(([name, icon, theme]) => ({ name, icon, checked: look.theme === theme, run: () => setTheme(theme) }));
/** Everything that can be done now, in groups. */
export function mainMenu(): Entry[] {
  const icons = { "Go to": "open", Table: "table", Change: "edit", Changes: "changes", Question: "question", Database: "database", Page: "columns" } as const;
  return [
    act("Find Anything", { icon: "search" }),
    "-",
    ...(Object.keys(icons) as (keyof typeof icons)[]).map((menu): Entry => {
      const all = actions.filter((a) => a.menu === menu && (!a.when || a.when()) && !["Menu", "Find Anything", "Light Look", "Dark Look", "Look of the System"].includes(a.name));
      return all.length > 0 && { name: menu, icon: icons[menu], items: all.map((a) => ({ name: a.name, key: keyOfAction(a.name), run: a.run })) };
    }),
    "-",
    { name: "Light or dark", icon: "sun", items: themeEntries() },
  ];
}
