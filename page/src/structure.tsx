// What a table is made of: its columns, and its indexes, rules, links and triggers as the database itself writes them. And what else there is
// in a database that belongs to no table.
import { useEffect } from "preact/hooks";
import { ask, type About, type Part, type PointedAt } from "./api";
import { Label } from "./left";
import { menuOn, columnEntries } from "./places";
import { tableEntries } from "./menus";
import { Painted } from "./question";
import { copyText } from "./select";
import type { Item } from "./menu";
import { shapePart, shapeTable } from "./shaping";
import { Button } from "./small";
import { changesOf, db, draw, openTab, state, why, type Tab } from "./state";

type Of<K extends Tab["kind"]> = Extract<Tab, { kind: K }>;

/** Indexes and rules are short, so they stand in a list. What holds statements needs room for itself. */
const names: Record<string, string> = { index: "Indexes", constraint: "Rules", "row security": "Rules", policy: "Who may see which rows", trigger: "Triggers", rights: "Rights", comment: "Notes", function: "Functions", procedure: "Procedures", type: "Types", sequence: "Sequences", extension: "Extensions", event: "Events", "time series": "Time series" };

async function load(t: Of<"structure"> | Of<"about">) {
  try {
    if (t.kind === "about") t.about = await ask<About>("about", { database: t.db });
    else {
      const [one] = (await ask<{ tables: { parts: Part[]; pointed_at: PointedAt[] }[] }>("structure", { database: t.db, table: t.table })).tables;
      t.parts = one!.parts; t.pointed = one!.pointed_at;
    }
    t.why = "";
  } catch (e) { t.why = why(e); }
  draw();
}

function Parts({ all, kind, own }: { all: Part[]; kind: string; /** The table that they belong to. */ own?: { db: string; table: string } }) {
  const groups = [...new Set(all.map((p) => names[p.kind] ?? p.kind))];
  return <>{groups.map((g) => <section class="parts" key={g}><h2>{g}</h2>{all.filter((p) => (names[p.kind] ?? p.kind) === g).map((p) => (
    <div class="part-of" key={`${p.kind} ${p.name}`} onContextMenu={menuOn(() => [{ name: "Copy how it is made", icon: "copy", run: () => void copyText(p.sql.trim(), "The statement") }, { name: "Copy its name", run: () => void copyText(p.name, "The name") }, "-", own && shapePart(own.db, own.table, p)])}>
      <b>{p.name}</b><pre class="words"><Painted text={p.sql.trim()} kind={kind} from={0} to={0} /></pre>
    </div>
  ))}</section>)}</>;
}

export function StructureTab({ t }: { t: Of<"structure"> }) {
  const all = state.tables[t.db], table = Array.isArray(all) ? all.find((x) => x.name === t.table) : undefined, c = changesOf(t.db, t.table), kind = db(t.db)?.kind ?? "";
  // Whenever the list of tables has come again, the parts can be others as well.
  useEffect(() => { if (table) void load(t); }, [t.db, t.table, all]);
  if (!table) return <p class="pad quiet">{typeof all === "string" ? all : Array.isArray(all) ? "This table isn't there any more." : "Loading…"}</p>;
  const itself = t.parts?.find((p) => ["table", "view", "materialized view"].includes(p.kind)), parts = (t.parts ?? []).filter((p) => p !== itself && p.kind !== "link");
  const s = shapeTable(t.db, t.table), shapes = s && s !== "-" ? s : null;
  const to = (name: string) => <button class="link" onClick={() => openTab({ kind: "structure", db: t.db, table: name })}>{name}</button>;
  return (
    <div class="pane pad">
      <h1>{table.name}</h1>
      <p class="quiet">{table.kind === "keys" ? "All keys of this database" : `A ${table.kind}`}{table.about_rows != null && ` with about ${table.about_rows.toLocaleString("en")} ${table.kind === "keys" ? "keys" : "rows"}`}, {(table.bytes / 1e6).toFixed(1)} MB</p>
      {c && c.structure.length > 0 && <div class="box wait"><h2 class="honey">Since the checkpoint</h2><ul>{c.structure.map((s) => <li key={s}>{s}</li>)}</ul></div>}
      <table class="plain"><thead><tr><th>Column</th><th>Type</th><th></th><th>Default</th></tr></thead><tbody>
        {table.columns.map((c) => <tr key={c.name} onContextMenu={menuOn(() => columnEntries(t.db, t.table, c.name))}><td><b>{c.name}</b>{table.key.includes(c.name) && <small class="honey"> key</small>}</td><td><code>{c.kind}</code></td><td class="quiet">{c.nullable ? "may be empty" : ""}{c.generated ? "worked out by the database" : ""}</td><td class="quiet"><code>{c.default}</code></td></tr>)}
      </tbody></table>
      <p class="buttons"><Button a="Open the Table" />{(shapes ? shapes.items ?? [] : []).filter((x): x is Item => !!x && x !== "-" && x.name.startsWith("Add")).map((x) => <button class="btn" key={x.name} onClick={x.run}>{x.name}</button>)}</p>
      {t.why && <p class="gone" role="alert">{t.why}</p>}
      {(table.links.length > 0 || !!t.pointed?.length) && <section class="parts"><h2>Links</h2>
        {table.links.map((l) => <p key={l.columns.join()} onContextMenu={menuOn(() => { const p = t.parts?.find((p) => p.kind === "link" && l.columns.every((c) => p.sql.includes(c)) && p.sql.includes(l.to.split(".").pop()!)); return [p && shapePart(t.db, t.table, p) && { name: "Remove this link…", icon: "trash", run: () => { const e = shapePart(t.db, t.table, p); if (e && e !== "-") e.run!(); } }, p && "-", ...tableEntries(t.db, l.to)]; })}>{l.columns.join(", ")} <span class="quiet">points to</span> {to(l.to)} <span class="quiet">({l.to_columns.join(", ")})</span></p>)}
        {t.pointed?.map((l) => <p key={`${l.from} ${l.columns.join()}`} onContextMenu={menuOn(() => tableEntries(t.db, l.from))}>{to(l.from)} <span class="quiet">({l.columns.join(", ")}) points here, to</span> {l.to_columns.join(", ")}</p>)}
      </section>}
      <Parts all={parts} kind={kind} own={t} />
      {itself && <section class="parts"><h2>{itself.kind === "table" ? "How it is made" : "What it shows"}</h2><Parts1 p={itself} kind={kind} /></section>}
    </div>
  );
}
const Parts1 = ({ p, kind }: { p: Part; kind: string }) => <pre class="words" onContextMenu={menuOn(() => [{ name: "Copy how it is made", icon: "copy", run: () => void copyText(p.sql.trim(), "The statement") }])}><Painted text={p.sql.trim()} kind={kind} from={0} to={0} /></pre>;

/** What a database is, what the login may do in it, and what there is in it that belongs to no table. */
export function AboutTab({ t }: { t: Of<"about"> }) {
  const d = db(t.db), a = t.about;
  useEffect(() => void load(t), [t.db, state.tables[t.db]]);
  return (
    <div class="pane pad">
      <h1>{t.db}</h1>
      {t.why && <p class="gone" role="alert">{t.why}</p>}
      {!a && !t.why && <p class="quiet">Loading…</p>}
      {a && <>
        <dl class="facts"><dt>Server</dt><dd>{a.server}</dd><dt>Address</dt><dd>{d?.address}</dd><dt>Label</dt><dd>{d && <Label d={d} />} <span class="quiet">{d?.why}</span></dd>{!!d?.found.length && <><dt>Found in</dt><dd>{d.found.map((f) => f.name ? `${f.file}: ${f.name}` : f.file).join(", ")}</dd></>}{a.may && <><dt>Login</dt><dd>{a.may}.</dd></>}</dl>
        {a.careful && <div class="box wait"><p class="honey">! {a.careful}.</p></div>}
        {a.others.length ? <Parts all={a.others} kind={d?.kind ?? ""} /> : <p class="quiet">There is nothing in it besides its tables and views.</p>}
      </>}
    </div>
  );
}
