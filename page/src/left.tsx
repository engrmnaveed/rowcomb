// The window at the left: databases, changes or the record.
import type { Db } from "./api";
import { Icon, kindOfTable } from "./icons";
import { dragEdge } from "./grid";
import { look } from "./look";
import { openMenu } from "./menu";
import { databaseMenu, tableEntries } from "./menus";
import { changesOf, draw, keepTabs, leftItems, loadChanges, loadTables, openTab, openTable, state, time, type Item, type Tab } from "./state";

export function openItem(i: Item | undefined) {
  if (!i) return;
  if (i.kind === "db" && i.db) {
    if (state.open.has(i.db)) state.open.delete(i.db);
    else { state.open.add(i.db); if (!Array.isArray(state.tables[i.db])) { delete state.tables[i.db]; void loadTables(i.db); } }
    keepTabs();
  }
  if (i.kind === "table") return void openTable(i.db!, i.table!);
  if (i.kind === "change") return openTab({ kind: "changes", db: i.db!, table: i.table!, row: 0, wide: null });
  if (i.kind === "point") { state.since[i.db!] = i.id!; void loadChanges(i.db!); }
  if (i.kind === "entry") { const entry = state.record[i.index!]; if (entry) return openTab({ kind: "event", entry } as Tab); }
  draw();
}

export const Label = ({ d }: { d: Db }) =>
  d.label === "production" ? <span class="lab prod">■ production</span> : d.label === "staging" ? <span class="lab stage">staging</span> : d.label === "development" ? <span class="lab dev">development</span> : d.label ? <span class="lab">local</span> : <span class="lab none">? no label</span>;
const short: Record<string, string> = { postgresql: "PG", mysql: "MY", sqlite: "SL", redis: "RD", mongodb: "MG", sqlserver: "MS", clickhouse: "CH", unknown: "?" };

export const Count = ({ n, c, g, words }: { n: number; c: number; g: number; words?: boolean }) => (
  <span class="cnt">{n > 0 && <span class="n">+{n.toLocaleString("en")}{words && " new"} </span>}{c > 0 && <span class="c">~{c.toLocaleString("en")}{words && " changed"} </span>}{g > 0 && <span class="g">−{g.toLocaleString("en")}{words && " gone"}</span>}</span>
);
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
      onContextMenu: (e: MouseEvent) => { e.preventDefault(); state.cursor[state.left] = n; state.focus = "left"; if (i.db) openMenu(e.clientX, e.clientY, i.table ? tableEntries(i.db, i.table) : databaseMenu(i.db)); } };
  };
  const cls = (i: Item, level: string) => `${level}${items.indexOf(i) === at ? (state.focus === "left" ? " sel" : " sel dim") : ""}`;
  const dbs = state.start?.databases ?? [];
  const title = { databases: "Databases", changes: "Changes", record: "Record" }[state.left];
  return (
    <aside class="tool" aria-label={title} style={{ width: state.narrow ? undefined : `${look.left ?? 290}px` }}>
      {!state.narrow && <span class="handle" title="Drag to resize" onPointerDown={(e) => dragEdge(e, look.left ?? 290, 1, (n) => { look.left = Math.max(180, Math.min(innerWidth - 420, n)); })} />}
      <div class="head"><span>{title}</span><kbd>{{ databases: "Alt+1", changes: "Alt+0", record: "Alt+9" }[state.left]}</kbd></div>
      <div class="body tree" role="tree" aria-label={title} aria-activedescendant={`item-${at}`}>
        {state.left === "databases" && (dbs.length === 0 ? <p class="pad quiet">This project's settings lead to no database. Rowcomb reads .env and compose files, and the settings of common frameworks.</p> : !dbs[0]!.added && <div class="grp">Found in this project</div>)}
        {state.left === "databases" && items.map((i) => {
          if (i.kind === "note") return <div class="l2 quiet wrap" key={i.text}>{i.text}</div>;
          if (i.kind === "db") {
            const d = dbs.find((d) => d.name === i.db)!;
            const first = d.added && !dbs[dbs.indexOf(d) - 1]?.added;
            const line = <div {...props(i)} class={cls(i, "l0")} key={d.name} title={d.address} aria-expanded={state.open.has(d.name)}><Icon name={state.open.has(d.name) ? "opened" : "open"} /><span class="kind">{short[d.kind] ?? "?"}</span><span class="name">{d.name}</span><span class="end"><Label d={d} /></span></div>;
            return first ? <><div class="grp">Added by you</div>{line}</> : line;
          }
          const c = changesOf(i.db!, i.table!);
          return <div {...props(i)} class={cls(i, "l2")} key={`${i.db} ${i.table}`}><Icon name={kindOfTable(Array.isArray(state.tables[i.db!]) ? (state.tables[i.db!] as { name: string; kind: string }[]).find((x) => x.name === i.table)?.kind : undefined)} /><span class="name">{i.table}</span><span class="end">{c?.made ? <span class="cnt"><span class="n">new</span></span> : c && <Count n={c.new} c={c.changed} g={c.gone} />}{c?.unknown && <span class="honey" title="Too large to copy, so it isn't known what changed">?</span>}{c && c.structure.length > 0 && <span class="honey" title={c.structure.join(", ")}>±</span>}</span></div>;
        })}
        {state.left === "changes" && dbs.filter((d) => d.remembers).map((d) => {
          const c = state.changes[d.name];
          return (
            <div class="part" key={d.name}>
              <div class="grp">{d.name}{typeof c === "object" ? ` since ${time(c.since.taken)}` : ""}</div>
              {typeof c === "string" && <div class="l1 quiet wrap">{c}</div>}
              {typeof c === "object" && !c.tables.length && !c.others.length && <div class="l1 quiet">Nothing has changed</div>}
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
                return <div {...props(i)} class={cls(i, "l1")} key={p.id} title={p.why}><span class={on ? "honey" : "faint"}>{on ? "●" : "○"}</span><span>{time(p.taken)}</span><span class="end quiet cut">{p.why.toLowerCase()}</span></div>;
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
