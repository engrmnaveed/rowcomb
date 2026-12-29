// The window at the left: databases, changes or the record.
import { openAddons } from "./addon";
import type { Db } from "./api";
import { Icon, kindOfColumn, kindOfTable } from "./icons";
import { tableOf } from "./edit";
import { dragEdge } from "./grid";
import { look } from "./look";
import type { Entry } from "./menu";
import { checkpointMenu, databaseMenu, tableEntries } from "./menus";
import { columnEntries, eventMenu, leftMenu, menuOn } from "./places";
import { copyText } from "./select";
import { Nothing } from "./small";
import { askRollBack, changesOf, draw, keepTabs, leftItems, loadChanges, loadTables, openTab, openTable, state, tab, takeCheckpoint, time, type Item, type Tab } from "./state";

/** Shows a database in the window at the left, with its tables. */
export function showDatabase(name: string) {
  state.left = "databases"; state.shown = true; state.focus = "left"; state.treeFind = "";
  if (!state.open.has(name)) openItem({ kind: "db", db: name });
  state.cursor.databases = Math.max(0, leftItems().findIndex((i) => i.kind === "db" && i.db === name));
  draw();
}
/** What can be done with a line of the window at the left. */
export function itemMenu(i: Item | undefined): Entry[] {
  if (i?.kind === "entry") { const e = state.record[i.index!]; return e ? eventMenu(e) : []; }
  if (!i?.db) return [];
  return i.kind === "point" ? checkpointMenu(i.db, i.id!) : i.kind === "column" ? columnEntries(i.db, i.table!, i.text!) : i.table ? tableEntries(i.db, i.table) : databaseMenu(i.db);
}
const again = (name: string) => { delete state.tables[name]; draw(); void loadTables(name); };
export function openItem(i: Item | undefined): Promise<void> | void {
  if (!i) return;
  if (i.kind === "db" && i.db && state.start?.databases.some((d) => d.name === i.db && d.addon)) return openAddons(i.db);
  if (i.kind === "db" && i.db) {
    if (state.open.has(i.db)) state.open.delete(i.db);
    else { state.open.add(i.db); if (!Array.isArray(state.tables[i.db])) { delete state.tables[i.db]; void loadTables(i.db); } }
    keepTabs();
  }
  if (i.kind === "table") return void openTable(i.db!, i.table!);
  if (i.kind === "column") {
    const { db, table, text } = i;
    return openTable(db!, table!).then(() => { const t = tab(); if (t.kind === "table" && t.db === db && t.table === table) { const at = t.grid.columns.indexOf(text!); if (at >= 0) { t.grid.column = at; draw(); } } });
  }
  if (i.kind === "change") return openTab({ kind: "changes", db: i.db!, table: i.table!, row: 0, wide: null });
  if (i.kind === "point") { state.since[i.db!] = i.id!; void loadChanges(i.db!); }
  if (i.kind === "entry") { const entry = state.record[i.index!]; if (entry) return openTab({ kind: "event", entry } as Tab); }
  draw();
}

/** Shows the columns of a table below it, or hides them. */
export function unfold(i: Item) {
  const id = `${i.db}\n${i.table}`;
  if (!state.unfolded.delete(id)) state.unfolded.add(id);
  draw();
}
/** A number that takes little room: 12k for 12,034. */
const short_ = (n: number) => (n < 1000 ? String(n) : n < 1e6 ? `${(n / 1e3).toFixed(n < 1e4 ? 1 : 0)}k` : n < 1e9 ? `${(n / 1e6).toFixed(n < 1e7 ? 1 : 0)}M` : `${(n / 1e9).toFixed(1)}B`);

export const Label = ({ d }: { d: Db }) =>
  d.label === "production" ? <span class="lab prod">■ production</span> : d.label === "staging" ? <span class="lab stage">staging</span> : d.label === "development" ? <span class="lab dev">development</span> : d.label ? <span class="lab">local</span> : <span class="lab none">? no label</span>;
const short: Record<string, string> = { postgresql: "PG", mysql: "MY", sqlite: "SL", redis: "RD", mongodb: "MG", sqlserver: "MS", clickhouse: "CH", duckdb: "DU", unknown: "?" };

export const Count = ({ n, c, g, words }: { n: number; c: number; g: number; words?: true | readonly [string, string, string] }) => {
  const [a, b, d] = words === true ? ["new", "changed", "gone"] : words ?? [];
  return <span class="cnt">{n > 0 && <span class="n">+{n.toLocaleString("en")}{a && ` ${a}`} </span>}{c > 0 && <span class="c">~{c.toLocaleString("en")}{b && ` ${b}`} </span>}{g > 0 && <span class="g">−{g.toLocaleString("en")}{d && ` ${d}`}</span>}</span>;
};
const what: Record<string, [string, string]> = {
  stopped: ["■", "Stopped"], asked: ["!", "You were asked"], "let through": ["✓", "Ran after a checkpoint"], checkpoint: ["●", "Checkpoint"], "rolled back": ["✓", "Rolled back"], label: ["◆", "Label"],
  "allowed rows": ["◆", "Allowed rows"], "refused rows": ["◆", "No more rows"], forgot: ["○", "Deleted checkpoints"],
};
export const eventName = (w: string) => what[w] ?? ["○", w];

export function Left() {
  const items = leftItems();
  const at = Math.min(state.cursor[state.left], items.length - 1);
  const props = (i: Item) => {
    const n = items.indexOf(i);
    return { role: "treeitem" as const, id: `item-${n}`, "aria-selected": n === at, "data-n": n, onClick: () => { state.cursor[state.left] = n; state.focus = "left"; openItem(i); },
      onContextMenu: menuOn(() => { state.cursor[state.left] = n; return itemMenu(i); }) };
  };
  const cls = (i: Item, level: string) => `${level}${items.indexOf(i) === at ? (state.focus === "left" ? " sel" : " sel dim") : ""}`;
  const dbs = state.start?.databases ?? [];
  const now = tab();
  const title = { databases: "Databases", changes: "Changes", record: "Record" }[state.left];
  return (
    <aside class="tool" aria-label={title} style={{ width: state.narrow ? undefined : `${look.left ?? 290}px` }} onContextMenuCapture={() => { state.focus = "left"; }} onContextMenu={menuOn(leftMenu)}>
      {!state.narrow && <span class="handle" title="Drag to resize" onPointerDown={(e) => dragEdge(e, look.left ?? 290, 1, (n) => { look.left = Math.max(180, Math.min(innerWidth - 420, n)); })} />}
      <div class="head"><span>{title}</span><kbd>{{ databases: "Alt+1", changes: "Alt+0", record: "Alt+9" }[state.left]}</kbd></div>
      {state.left === "databases" && dbs.length > 0 && (
        <div class="treefind"><Icon name="search" /><input spellcheck={false} autocomplete="off" aria-label="Find a table in the databases that are open" placeholder="Find a table" value={state.treeFind}
          onInput={(e) => { state.treeFind = e.currentTarget.value; const all = leftItems(); state.cursor.databases = Math.max(0, all.findIndex((i) => i.kind === "table")); draw(); }}
          onKeyDown={(e) => {
            const all = leftItems(), step = { ArrowDown: 1, ArrowUp: -1 }[e.key], n = all.length;
            if (step) state.cursor.databases = Math.max(0, Math.min(n - 1, state.cursor.databases + step));
            else if (e.key === "Enter") { e.currentTarget.blur(); openItem(all[state.cursor.databases]); }
            else if (e.key === "Escape") { state.treeFind = ""; e.currentTarget.blur(); }
            else return;
            e.preventDefault(); e.stopPropagation(); draw();
          }} />{state.treeFind && <button class="only" aria-label="Show all tables" onClick={() => { state.treeFind = ""; draw(); }}><Icon name="close" /></button>}</div>
      )}
      <div class="body tree" role="tree" aria-label={title} aria-activedescendant={`item-${at}`}>
        {state.left === "databases" && (dbs.length === 0 ? <p class="pad quiet">This project's settings lead to no database. Rowcomb reads .env and compose files, and the settings of common frameworks.</p> : !dbs[0]!.added && <div class="grp">Found in this project</div>)}
        {state.left === "databases" && items.map((i) => {
          if (i.kind === "note") return <div class="l2 quiet wrap" key={`${i.db} ${i.text}`} onContextMenu={menuOn(() => (i.db ? [{ name: "Try again", icon: "refresh", strong: true, run: () => again(i.db!) }, { name: "Copy this message", icon: "copy", run: () => void copyText(i.text!, "The message") }, "-", ...databaseMenu(i.db)] : []))}>{i.text}{i.db && <> <button class="link" onClick={() => again(i.db!)}>Try again</button></>}</div>;
          if (i.kind === "db") {
            const d = dbs.find((d) => d.name === i.db)!;
            const first = d.added && !dbs[dbs.indexOf(d) - 1]?.added;
            const line = <div {...props(i)} class={cls(i, "l0")} key={d.name} title={d.address} aria-expanded={state.open.has(d.name)}><Icon name={state.open.has(d.name) ? "opened" : "open"} /><span class="kind">{short[d.kind] ?? "?"}</span><span class="name">{d.name}</span><span class="end"><Label d={d} /></span></div>;
            return first ? <><div class="grp">Added by you</div>{line}</> : line;
          }
          const t = tableOf(i.db!, i.table!);
          if (i.kind === "column") {
            const c = t?.columns.find((x) => x.name === i.text);
            return <div {...props(i)} class={cls(i, "l3")} key={`${i.db} ${i.table} ${i.text}`} title={c?.kind}><Icon name={t?.key.includes(i.text!) ? "key" : kindOfColumn(c?.kind)} /><span class="name">{i.text}</span><span class="end faint cut">{c?.kind}</span></div>;
          }
          const c = changesOf(i.db!, i.table!), id = `${i.db}\n${i.table}`, here = "table" in now && now.db === i.db && now.table === i.table;
          return <div {...props(i)} class={`${cls(i, "l2")}${here ? " here" : ""}`} aria-expanded={state.unfolded.has(id)} key={`${i.db} ${i.table}`}><button class="fold" tabIndex={-1} aria-label={`Columns of ${i.table}`} onClick={(e) => { e.stopPropagation(); unfold(i); }}><Icon name={state.unfolded.has(id) ? "opened" : "open"} /></button><Icon name={kindOfTable(t?.kind)} /><span class="name">{i.table}</span><span class="end">{c?.made ? <span class="cnt"><span class="n">new</span></span> : c && <Count n={c.new} c={c.changed} g={c.gone} />}{c?.unknown && <span class="honey" title="Too large to copy, so it isn't known what changed">?</span>}{c && c.structure.length > 0 && <span class="honey" title={c.structure.join(", ")}>±</span>}{!c && t?.about_rows != null && <span class="faint" title={`About ${t.about_rows.toLocaleString("en")} rows`}>{short_(t.about_rows)}</span>}</span></div>;
        })}
        {state.left === "changes" && dbs.filter((d) => d.remembers).map((d) => {
          const c = state.changes[d.name];
          return (
            <div class="part" key={d.name} onContextMenu={menuOn(() => databaseMenu(d.name))}>
              <div class="grp two"><span class="cut">{d.name}{typeof c === "object" ? ` since ${time(c.since.taken)}` : ""}</span>
                <button class="only" title={`Remember ${d.name} as it is now`} aria-label={`Remember ${d.name} as it is now`} onClick={() => void takeCheckpoint(d.name)}><Icon name="clock" /></button>
                {typeof c === "object" && (c.tables.length > 0 || c.others.length > 0) && <button class="only" title={`Roll back everything in ${d.name}…`} aria-label={`Roll back everything in ${d.name}`} onClick={() => askRollBack("everything", { db: d.name })}><Icon name="undo" /></button>}
              </div>
              {typeof c === "string" && <div class="l1 quiet wrap">{c}</div>}
              {typeof c === "object" && !c.tables.length && !c.others.length && <div class="l1 quiet"><Nothing name={d.name}>Nothing has changed</Nothing></div>}
              {items.filter((i) => i.kind === "change" && i.db === d.name).map((i) => {
                const t = changesOf(d.name, i.table!)!;
                const done = t.rows.length > 0 && t.rows.every((r) => r.reviewed);
                const line = <div {...props(i)} class={cls(i, "l1")} key={i.table}><span title={done ? "Reviewed" : "Not reviewed"}>{done ? "☑" : "☐"}</span><span class="name">{i.table}</span><span class="end">{t.dropped ? <span class="g">gone</span> : t.made ? <span class="n">new</span> : <Count n={t.new} c={t.changed} g={t.gone} />}{t.unknown && <span class="honey" title="Too large to copy, so it isn't known what changed">?</span>}</span></div>;
                return <>{line}{t.structure.map((s) => <div class="l2 quiet wrap" key={s}>{s}</div>)}</>;
              })}
              {typeof c === "object" && c.others.map((o) => <div class="l1 quiet wrap" key={o}>{o}</div>)}
              {d.checkpoints.length > 0 && <div class="grp">Checkpoints of {d.name}</div>}
              {items.filter((i) => i.kind === "point" && i.db === d.name).map((i) => {
                const p = d.checkpoints.find((p) => p.id === i.id)!;
                const on = typeof c === "object" && c.since.id === p.id;
                return <div {...props(i)} class={cls(i, "l1")} key={p.id} title={p.why}><span class={on ? "honey" : "faint"}>{on ? "●" : "○"}</span>{p.name && <b class="cut">{p.name}</b>}<span>{time(p.taken)}</span>{!p.name && <span class="end quiet cut">{p.why.toLowerCase()}</span>}</div>;
              })}
              {d.space > 0 && <div class="l1 faint">{d.checkpoints.length} kept, {d.space < 1e6 ? `${Math.ceil(d.space / 1e3)} KB` : `${(d.space / 1e6).toFixed(1)} MB`} on disk</div>}
            </div>
          );
        })}
        {state.left === "changes" && !dbs.some((d) => d.remembers) && <p class="pad quiet">Checkpoints are for local and development databases, and there is none here that Rowcomb can remember.</p>}
        {state.left === "record" && items.map((i) => {
          const e = state.record[i.index!]!;
          const [sign, name] = eventName(e.what);
          return <div {...props(i)} class={cls(i, "ev")} key={i.index}><span class="t">{time(e.time)}</span><span class={e.what === "stopped" ? "gone" : e.what === "asked" ? "honey" : "quiet"}>{sign}</span><span class="what">{name}{e.database ? ` · ${e.database}` : ""}<br /><code class="quiet">{e.command ?? e.more}</code></span></div>;
        })}
        {state.left === "record" && !items.length && <p class="pad quiet">Nothing yet. What agents wanted to destroy, checkpoints and roll backs show up here.</p>}
      </div>
    </aside>
  );
}
