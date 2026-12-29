// Forms that change the structure of a database. Each one writes a statement, which stands in it for everybody to see, and nothing else runs.
import { useLayoutEffect, useRef } from "preact/hooks";
import { ask, type Part } from "./api";
import { FIRST, mayChange, tableOf } from "./edit";
import { back } from "./keys";
import { languageOf, tableName } from "./lang";
import type { Entry } from "./menu";
import { Painted } from "./question";
import { statement, types, type NewColumn, type Said, type Wish } from "./shape";
import { Key } from "./small";
import { Icon } from "./icons";
import { catchUpWith, db, draw, openTab, openTable, state, tell, why } from "./state";

export interface Shaping { db: string; table: string | null; w: Wish; parts: Part[]; busy: boolean; why: string }
const plain = (): NewColumn => ({ name: "", kind: "", nullable: true, fallback: "" });

const partsOf = async (name: string, table: string) => (await ask<{ tables: { parts: Part[] }[] }>("structure", { database: name, table })).tables[0]!.parts;
const say = (name: string, table: string | null, parts: Part[], w: Wish): Said => statement(db(name)?.kind ?? "", table === null ? null : tableOf(name, table) ?? null, parts, w, languageOf(name).name, (x) => tableName(name, x));

/** What to call it when it is done. */
const done: Record<Wish["do"], string> = { "new table": "The table is there", "rename table": "It has another name now", "remove table": "The table is gone", "new column": "The column is there", "rename column": "It has another name now", type: "Its type is another one now", "may be empty": "Done", default: "Its default is another one now", "remove column": "The column is gone", "new index": "The index is there", "remove index": "The index is gone", "new link": "The link is there", "remove link": "The link is gone", "remove rule": "The rule is gone", "remove trigger": "The trigger is gone" };
async function run(name: string, table: string | null, w: Wish, text: string) {
  await ask("change", { database: name, statement: text, rows: null });
  if (w.do === "rename table") for (const t of state.tabs) if ("table" in t && t.db === name && t.table === table) t.table = table!.includes(".") ? `${table!.slice(0, table!.lastIndexOf(".") + 1)}${w.to}` : w.to;
  await catchUpWith(name, true);
  if (w.do === "new table") await openTable(name, w.name);
  tell(done[w.do], { action: { name: "Show what changed", run: () => openTab({ kind: "overview", db: name }) } });
}

/** Opens the form for a wish. What has nothing to fill in is only asked about. */
export async function shape(name: string, table: string | null, w: Wish) {
  if (!mayChange(name)) return tell(`${name} can't be changed here`, { bad: true });
  let parts: Part[] = [];
  if (table !== null) try { parts = await partsOf(name, table); } catch (e) { return tell(why(e), { bad: true }); }
  if (!w.do.startsWith("remove") && w.do !== "may be empty") {
    state.shaping = { db: name, table, w, parts, busy: false, why: "" }; state.overlay = "shape";
    return draw();
  }
  const said = say(name, table, parts, w);
  if ("why" in said) return tell(said.why, { bad: true });
  const what = "column" in w && typeof w.column === "string" ? w.column : "name" in w ? w.name : table!;
  const large = tableOf(name, table!)?.too_large;
  state.confirm = {
    title: w.do === "may be empty" ? `${w.may ? "Let" : "Don't let"} ${what} of ${table} be empty?` : `Remove the ${w.do.slice("remove ".length)} ${what}${what === table ? "" : ` of ${table}`}?`,
    text: said.text, yes: w.do === "may be empty" ? "Run" : "Remove", doing: "Running…", since: Date.now(), why: "", busy: false,
    points: [...(w.do === "remove table" ? ["Its rows go with it."] : w.do === "remove column" ? ["What stands in it goes with it."] : []), large && w.do !== "may be empty" ? `${table} is too large to be copied, so what goes now can't be rolled back.` : FIRST],
    go: () => run(name, table, w, said.text),
  };
  draw();
}

/** What a table, a column or a part offers, for the menus. */
export function shapeTable(name: string, table: string): Entry | false {
  const t = tableOf(name, table), mongo = db(name)?.kind === "mongodb";
  if (!mayChange(name) || !t || t.kind === "keys") return false;
  const go = (w: Wish) => () => void shape(name, table, w), rows = ["table", "collection"].includes(t.kind);
  return { name: "Change its structure", icon: "structure", items: [
    ...(rows && !mongo ? [{ name: "Add a column…", icon: "plus" as const, run: go({ do: "new column", column: plain() }) }] : []),
    ...(rows ? [{ name: "Add an index…", run: go({ do: "new index", columns: [], unique: false, name: "" }) }] : []),
    ...(rows && ["postgresql", "mysql"].includes(db(name)!.kind) ? [{ name: "Link it to another table…", icon: "link" as const, run: go({ do: "new link", column: t.columns[0]?.name ?? "", to: "", toColumn: "", gone: "" }) }] : []),
    ...(rows ? [{ name: "Rename it…", run: go({ do: "rename table", to: table.split(".").pop()! }) }] : []),
    { name: "Remove it…", icon: "trash", run: go({ do: "remove table" }) },
  ] };
}
export function shapeColumn(name: string, table: string, column: string): Entry | false {
  const t = tableOf(name, table), c = t?.columns.find((x) => x.name === column), kind = db(name)?.kind ?? "";
  if (!mayChange(name) || !c || t!.kind !== "table" || !["postgresql", "mysql", "sqlite", "duckdb"].includes(kind)) return false;
  const go = (w: Wish) => () => void shape(name, table, w), all = kind !== "sqlite";
  return { name: "Change the column", icon: "edit", items: [
    { name: "Rename it…", run: go({ do: "rename column", column, to: column }) },
    ...(all ? [{ name: "Change its type…", run: go({ do: "type", column, kind: c.kind }) }, { name: "Change its default…", run: go({ do: "default", column, fallback: c.default ?? "" }) },
      { name: "May be empty", checked: c.nullable, off: t!.key.includes(column) ? "It is part of the key" : undefined, run: go({ do: "may be empty", column, may: !c.nullable }) }] : []),
    { name: "Remove it…", icon: "trash", run: go({ do: "remove column", column }) },
  ] };
}
const removes: Record<string, Wish["do"]> = { index: "remove index", link: "remove link", constraint: "remove rule", trigger: "remove trigger" };
export function shapePart(name: string, table: string, p: Part): Entry | false {
  const what = removes[p.kind];
  return mayChange(name) && !!what && { name: "Remove it…", icon: "trash", run: () => void shape(name, table, { do: what, name: p.name } as Wish) };
}
export const newTable = (name: string) => () => void shape(name, null, { do: "new table", name: "", columns: [{ name: "id", kind: db(name)?.kind === "mysql" ? "int auto_increment" : db(name)?.kind === "postgresql" ? "int generated by default as identity" : "integer", key: true, nullable: false, fallback: "" }, plain()] });

const titles: Partial<Record<Wish["do"], string>> = { "new table": "A new table", "rename table": "Another name for", "new column": "A new column for", "rename column": "Another name for", type: "Another type for", default: "Another default for", "new index": "A new index for", "new link": "Link to another table:" };
export function Shape() {
  const s = state.shaping!, w = s.w, box = useRef<HTMLFormElement>(null), kind = db(s.db)?.kind ?? "", mongo = kind === "mongodb", t = s.table === null ? null : tableOf(s.db, s.table), all = state.tables[s.db], tables = Array.isArray(all) ? all.filter((x) => x.kind === "table") : [];
  useLayoutEffect(() => { const f = box.current?.querySelector<HTMLInputElement>("input:not([type=checkbox])"); f?.focus(); f?.select(); }, []);
  const said = say(s.db, s.table, s.parts, w), change = (f: () => void) => { f(); s.why = ""; draw(); };
  const line = (what: string, value: string, hint: string, set: (v: string) => void, list?: string) => <label class="line" key={what}><span>{what}</span><input class="field" spellcheck={false} autocomplete="off" list={list} value={value} placeholder={hint} onInput={(e) => { const v = e.currentTarget.value; change(() => set(v)); }} /></label>;
  const pick = (what: string, value: string, options: [string, string][], set: (v: string) => void) => <label class="line" key={what}><span>{what}</span><select class="field" value={value} onChange={(e) => { const v = e.currentTarget.value; change(() => set(v)); }}>{options.map(([v, name]) => <option key={v} value={v}>{name}</option>)}</select></label>;
  const tick = (what: string, on: boolean, set: (on: boolean) => void) => <label class="check" key={what}><input type="checkbox" checked={on} onChange={() => change(() => set(!on))} /> {what}</label>;
  const ready = "text" in said && (w.do === "new table" ? !!w.name.trim() && (mongo || (w.columns.length > 0 && w.columns.every((c) => c.name.trim() && c.kind.trim()))) : w.do === "new column" ? !!w.column.name.trim() && !!w.column.kind.trim() : w.do === "new index" ? w.columns.length > 0 : w.do === "new link" ? !!w.to && !!w.toColumn : w.do === "type" ? !!w.kind.trim() : w.do === "rename table" || w.do === "rename column" ? !!w.to.trim() : true);
  const go = async () => {
    if (!ready || s.busy || !("text" in said)) return;
    s.busy = true; draw();
    try { await run(s.db, s.table, w, said.text); if (state.shaping === s) { state.shaping = null; state.overlay = null; } } catch (e) { s.why = why(e); }
    s.busy = false; draw();
  };
  const columnRow = (c: NewColumn, i: number, of: NewColumn[] | null) => (
    <div class="new-column" key={i}>
      <input class="field" spellcheck={false} autocomplete="off" aria-label="Name of the column" placeholder="name" value={c.name} onInput={(e) => { const v = e.currentTarget.value; change(() => { c.name = v; }); }} />
      <input class="field" spellcheck={false} autocomplete="off" aria-label="Type of the column" placeholder="type" list="types" value={c.kind} onInput={(e) => { const v = e.currentTarget.value; change(() => { c.kind = v; }); }} />
      <input class="field" spellcheck={false} autocomplete="off" aria-label="Default of the column" placeholder="default, as in SQL" value={c.fallback} onInput={(e) => { const v = e.currentTarget.value; change(() => { c.fallback = v; }); }} />
      {of && tick("key", !!c.key, (on) => { c.key = on; if (on) c.nullable = false; })}
      {tick("may be empty", c.nullable && !c.key, (on) => { c.nullable = on; })}
      {of && of.length > 1 && <button type="button" class="only" title="Leave this column out" aria-label={`Leave out ${c.name || "this column"}`} onClick={() => change(() => of.splice(i, 1))}><Icon name="close" /></button>}
    </div>
  );
  const on = "column" in w && typeof w.column === "string" && w.do !== "new link" ? `${w.column} of ${s.table}` : s.table ?? "";
  return (
    <div class="shade"><div class="box wait dialog large" role="dialog" aria-label={titles[w.do]}><form ref={box} onSubmit={(e) => { e.preventDefault(); void go(); }}>
      <h2>{titles[w.do]} {s.table === null ? `in ${s.db}` : on}</h2>
      <datalist id="types">{(types[kind] ?? []).map((x) => <option key={x} value={x} />)}</datalist>
      {w.do === "new table" && <>{line("Name", w.name, "pickers", (v) => { w.name = v; })}
        {!mongo && <>{w.columns.map((c, i) => columnRow(c, i, w.columns))}<p><button type="button" class="btn" onClick={() => change(() => w.columns.push(plain()))}><Icon name="plus" /> One more column</button></p></>}</>}
      {(w.do === "rename table" || w.do === "rename column") && line("Name", w.to, "", (v) => { w.to = v; })}
      {w.do === "new column" && columnRow(w.column, 0, null)}
      {w.do === "type" && line("Type", w.kind, "", (v) => { w.kind = v; }, "types")}
      {w.do === "default" && <>{line("Default", w.fallback, "none", (v) => { w.fallback = v; })}<p class="quiet">As it stands in SQL, such as 0, 'new' or now(). Rows that are there keep what they have.</p></>}
      {w.do === "new index" && <>
        <p class="quiet">Which {mongo ? "fields" : "columns"}, in this order: {w.columns.length ? w.columns.join(", ") : "none yet"}</p>
        <p class="ticks">{t?.columns.map((c) => tick(c.name, w.columns.includes(c.name), (yes) => { w.columns = yes ? [...w.columns, c.name] : w.columns.filter((x) => x !== c.name); }))}</p>
        <p>{tick("No two rows may have the same", w.unique, (yes) => { w.unique = yes; })}</p>{line("Name", w.name, "one is made for it", (v) => { w.name = v; })}</>}
      {w.do === "new link" && <>
        {pick("Column", w.column, (t?.columns ?? []).map((c) => [c.name, c.name]), (v) => { w.column = v; })}
        {pick("Points to", w.to, [["", "choose a table"], ...tables.map((x): [string, string] => [x.name, x.name])], (v) => { w.to = v; w.toColumn = tableOf(s.db, v)?.key[0] ?? tableOf(s.db, v)?.columns[0]?.name ?? ""; })}
        {w.to && pick("There", w.toColumn, (tableOf(s.db, w.to)?.columns ?? []).map((c) => [c.name, c.name]), (v) => { w.toColumn = v; })}
        {pick("If the row there goes", w.gone, [["", "it is refused as long as something points to it"], ["cascade", "the rows here go with it"], ["set null", "the column here becomes empty"]], (v) => { w.gone = v as typeof w.gone; })}</>}
      {"text" in said ? <pre class="words"><Painted text={said.text} kind={kind} from={0} to={0} /></pre> : <p class="honey wrap">{said.why}</p>}
      <ul><li>{FIRST}</li></ul>
      {s.why && <p class="gone wrap" role="alert">{s.why}</p>}
      <button class="btn go" type="submit" disabled={!ready || s.busy}><Key k="Enter" /> {s.busy ? "Running…" : "Run it"}</button><button class="btn" type="button" onClick={back}><Key k="Esc" /> Cancel</button>
    </form></div></div>
  );
}
