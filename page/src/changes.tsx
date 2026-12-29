// What changed since a checkpoint: an overview for each database, and one table with what was and what is.
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Change, TableChanges, Value } from "./api";
import { mayChange } from "./edit";
import { plain, widths } from "./grid";
import { Icon } from "./icons";
import { Count, eventName } from "./left";
import { keep, look } from "./look";
import { changeMenu, checkpointMenu, keyOfAction, tableEntries } from "./menus";
import { columnEntries, eventMenu, menuOn, middleMenu } from "./places";
import { pairWords } from "./pair";
import { Button, Nothing, Tool } from "./small";
import { askRollBack, changesIn, changesOf, compareSince, db, draw, isComparing, openTab, review, shownChanges, state, takeCheckpoint, ticked, time, type Tab } from "./state";

type ChangesTab_ = Extract<Tab, { kind: "changes" }>;
const n = (x: number) => x.toLocaleString("en"), plural = (x: number, one: string) => `${n(x)} ${one}${x === 1 ? "" : "s"}`;
export const kindOf = (r: Change) => (!r.before ? "new" : !r.now ? "gone" : "changed");

/** Says that what stands here is being looked at again, once that takes long enough to be noticed. */
export const Again = ({ name }: { name: string }) => (isComparing(name) ? <span class="again quiet" role="status">Comparing again…</span> : null);
export function OverviewTab({ t }: { t: Extract<Tab, { kind: "overview" }> }) {
  const d = db(t.db), c = state.changes[t.db];
  if (!d?.remembers) return <p class="pad quiet">Checkpoints are for local and development databases.</p>;
  if (typeof c !== "object") return <p class="pad quiet">{c ?? "Comparing…"}</p>;
  const nothing = !c.tables.length && !c.others.length, sum = (f: (x: TableChanges) => number) => c.tables.reduce((a, x) => a + f(x), 0);
  const ran = state.record.filter((e) => e.database === t.db && e.time >= c.since.taken && e.command).slice(0, 8);
  return (
    <>
      <div class="bar">
        <span class="quiet">Since <b>{time(c.since.taken)}</b>, {c.since.why.toLowerCase()}</span>
        <Again name={t.db} />
        {!nothing && <Count n={sum((x) => x.new)} c={sum((x) => x.changed)} g={sum((x) => x.gone)} words />}
        <span class="push"><button class="btn" onClick={() => void takeCheckpoint(t.db)}><Icon name="clock" /> Remember it as it is now</button>{!nothing && <button class="btn" onClick={() => askRollBack("everything", { db: t.db })}><Icon name="undo" /> Roll back everything…</button>}</span>
      </div>
      <div class="pane pad two-sides">
        <section>
          <h2>What is different</h2>
          {nothing && <p class="quiet"><Nothing name={t.db}>Nothing has changed.</Nothing></p>}
          {c.tables.map((x) => {
            const done = x.rows.filter((r) => r.reviewed).length;
            return (
              <div class="card" key={x.table} onContextMenu={menuOn(() => tableEntries(t.db, x.table))}>
                <button class="link name" onClick={() => openTab({ kind: "changes", db: t.db, table: x.table, row: 0, wide: null })}><Icon name="table" /> <b>{x.table}</b></button>
                {x.made ? <span class="n">new table</span> : x.dropped ? <span class="g">gone</span> : <Count n={x.new} c={x.changed} g={x.gone} words />}
                {x.unknown && <span class="honey">too large to copy, so it isn't known what changed</span>}
                {x.rows.length > 0 && <span class="faint">{done === x.rows.length ? "✓ reviewed" : done ? `${n(done)} of ${n(x.rows.length)} reviewed` : ""}</span>}
                <span class="push"><button class="btn" onClick={() => openTab({ kind: "changes", db: t.db, table: x.table, row: 0, wide: null })}>Compare</button>{!x.unknown && !x.made && <button class="btn" onClick={() => askRollBack("table", { db: t.db, table: x.table })}>Roll back…</button>}</span>
                {x.structure.length > 0 && <ul class="quiet">{x.structure.map((s) => <li key={s}>{s}</li>)}</ul>}
              </div>
            );
          })}
          {c.others.map((o) => <div class="card quiet" key={o}>{o}</div>)}
          {ran.length > 0 && <><h2>Commands in that time</h2><p class="quiet">Rowcomb saw these. Others may have run without it.</p>{ran.map((e) => <button class="card link command" key={`${e.time} ${e.command}`} onClick={() => openTab({ kind: "event", entry: e })} onContextMenu={menuOn(() => eventMenu(e))}><span class="faint">{time(e.time)}</span> {eventName(e.what)[0]} <code class="cut">{e.command}</code></button>)}</>}
        </section>
        <section class="line">
          <h2>Checkpoints</h2>
          <p class="quiet">Choose one to compare with it.</p>
          {d.checkpoints.map((p) => (
            <button key={p.id} class={`point${p.id === c.since.id ? " on" : ""}`} aria-pressed={p.id === c.since.id} onClick={() => compareSince(t.db, p.id)} onContextMenu={menuOn(() => checkpointMenu(t.db, p.id))}>
              <span class="dot" /><b class="cut">{p.name ?? time(p.taken)}</b><span class="quiet cut" title={p.why}>{p.name && `${time(p.taken)}, `}{p.why.toLowerCase()}</span>
            </button>
          ))}
          {d.space > 0 && <p class="faint">{plural(d.checkpoints.length, "checkpoint")}, {d.space < 1e6 ? `${Math.ceil(d.space / 1e3)} KB` : `${(d.space / 1e6).toFixed(1)} MB`} on disk</p>}
        </section>
      </div>
    </>
  );
}

export function ChangesTab({ t }: { t: ChangesTab_ }) {
  const all = changesIn(t.db, t.other), c = changesOf(t.db, t.table, t.other), other = t.other;
  const pane = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const see = new ResizeObserver(() => setRoom(pane.current?.clientWidth ?? 0));
    if (pane.current) { see.observe(pane.current); setRoom(pane.current.clientWidth); }
    return () => see.disconnect();
  }, [t.table, typeof all, !c]);
  useEffect(() => { pane.current?.querySelector(".cur")?.scrollIntoView({ block: "nearest" }); }, [t.row, t]);
  if (typeof all !== "object") return <p class="pad quiet">{all ?? "Comparing…"}</p>;
  if (!c && other !== undefined) return <p class="pad quiet">{t.table} is the same in {t.db} and {other}.</p>;
  if (!c) return <p class="pad quiet"><Nothing name={t.db}>Nothing has changed in {t.table} since {time(all.since!.taken)}.</Nothing></p>;
  const rows = shownChanges(t);
  t.row = Math.min(t.row, Math.max(0, rows.length - 1));
  // Side by side only if both sides fit, unless the user has said otherwise.
  const columns = c.columns.map((_, i) => i).filter((i) => !look.onlyDifferent || c.key.includes(c.columns[i]!) || c.rows.some((r) => r.before && r.now && r.before[i] !== r.now[i]));
  const need = 2 * (72 + widths(c.columns, c.rows.flatMap((r) => [r.before, r.now].filter(Boolean) as Value[][])).filter((_, i) => columns.includes(i)).reduce((a, b) => a + b, 0));
  const wide = t.wide ?? need <= room;
  t.shown = wide;
  const more = c.new + c.changed + c.gone - c.rows.length, some = ticked(t), left = c.columns.length - columns.length;
  const names = other === undefined ? ["new", "changed", "gone"] as const : pairWords(t), may = other === undefined || (mayChange(t.db) && !!all.since);
  const kinds = [["new", c.new, "+", "n", names[0]], ["changed", c.changed, "~", "c", names[1]], ["gone", c.gone, "−", "g", names[2]]] as const;
  const flip = (k: "new" | "changed" | "gone") => { t.without = t.without?.includes(k) ? t.without.filter((x) => x !== k) : [...(t.without ?? []), k]; t.row = 0; draw(); };
  return (
    <>
      <div class="bar">
        <span class="kinds" role="group" aria-label="Which rows are shown">{kinds.filter((k) => k[1] > 0).map(([k, x, sign, cls, name]) => <button key={k} class={`${cls}${t.without?.includes(k) ? " off" : ""}`} aria-pressed={!t.without?.includes(k)} title={t.without?.includes(k) ? `Show the rows that are ${name}` : `Hide the rows that are ${name}`} onClick={() => flip(k)}>{sign}{n(x)} {name}</button>)}</span>
        {c.changed > 0 && <label class="check"><input type="checkbox" checked={!!look.onlyDifferent} onChange={() => { look.onlyDifferent = !look.onlyDifferent; keep(); draw(); }} /> only what differs{look.onlyDifferent && left > 0 && <span class="faint"> ({plural(left, "column")} left out)</span>}</label>}
        {other === undefined && <Again name={t.db} />}
        <Tool icon="columns" name={wide ? "Show both in one table (U)" : "Show them side by side (U)"} run={() => { t.wide = !wide; draw(); }} />
        <span class="push">{c.rows.length > 0 && other === undefined && <Button a="Mark as Reviewed" name="Reviewed" />}{may && !(other !== undefined && c.made) && <button class="btn" onClick={() => askRollBack("table", { db: t.db, other, table: t.table })}><kbd>{keyOfAction("Roll Back This Table")}</kbd> {other === undefined ? "Roll back the table…" : `Make it like in ${other}…`}</button>}</span>
      </div>
      {some.length > 0 && <div class="bar waits"><b>{plural(some.length, "row")} ticked</b><span class="push"><button class="btn" onClick={() => { t.ticks = []; draw(); }}>None</button>{other === undefined && <button class="btn" onClick={() => void review(some)}>Reviewed</button>}{mayChange(t.db) && c.key.length > 0 && <button class="btn go" onClick={() => askRollBack("row", { db: t.db, other, table: t.table, rows: ticked(t) })}><Icon name="undo" /> {other === undefined ? `Roll ${some.length === 1 ? "it" : "them"} back…` : `Make ${some.length === 1 ? "it" : "them"} like in ${other}…`}</button>}</span></div>}
      {(c.structure.length > 0 || c.made || c.dropped || c.too_large) && (
        <div class="bar honey wrap">{[c.made && (other === undefined ? "This table is new" : `This table is only in ${t.db}`), c.dropped && (other === undefined ? "This table is gone" : `This table is only in ${other}`), other !== undefined && c.too_large ? "It is too large to copy, so its rows weren't compared" : c.unknown ? "It was too large to copy, so what changed in it isn't known, and it can't be rolled back" : c.too_large && "It was too large to copy, so only the numbers are known", ...c.structure].filter(Boolean).join(" · ")}</div>
      )}
      <div class="pane" ref={pane}>
        <Comparison t={t} c={c} rows={rows} columns={columns} wide={wide} titles={other === undefined ? [`At the checkpoint, ${time(all.since!.taken)}`, "Now", `Before, at ${time(all.since!.taken)}, and now`] : [other, t.db, `${other}, and then ${t.db}`]} />
        {more > 0 && !c.too_large && <p class="pad quiet">And {n(more)} more.{other === undefined && " Rolling back the table includes them."}</p>}
      </div>
    </>
  );
}

function Comparison({ t, c, rows, columns, wide, titles }: { t: ChangesTab_; c: TableChanges; rows: Change[]; columns: number[]; wide: boolean; /** Of the left side, of the right one, and of both in one. */ titles: [string, string, string] }) {
  const w = widths(c.columns, c.rows.flatMap((r) => [r.before, r.now].filter(Boolean) as Value[][]));
  const numbers = c.columns.map((_, i) => c.rows.every((r) => [r.before?.[i], r.now?.[i]].every((v) => v == null || /^-?\d+(\.\d+)?$/.test(v))));
  const differs = (r: Change, i: number) => !!r.before && !!r.now && r.before[i] !== r.now[i], twice = c.columns.map((_, i) => c.rows.some((r) => differs(r, i)));
  const sign = { new: "+", gone: "−", changed: "~" }, cls = { new: "new", gone: "gone", changed: "chg" };
  const size = (i: number, side: string) => `${(w[i] ?? 80) * (side === "both" && twice[i] ? 1.8 : 1)}px`;
  const may = mayChange(t.db) && c.key.length > 0;
  /** With Shift, everything between the last tick and this one. */
  const tick = (i: number, range: boolean) => {
    const id = rows[i]!.id, on = !t.ticks?.includes(id), last = rows.findIndex((r) => r.id === t.lastTick), from = range && last >= 0 ? last : i;
    const ids = rows.slice(Math.min(from, i), Math.max(from, i) + 1).map((r) => r.id), rest = (t.ticks ?? []).filter((x) => !ids.includes(x));
    t.ticks = on ? [...rest, ...ids] : rest;
    t.lastTick = id;
    draw();
  };
  const line = (r: Change, i: number, side: "before" | "now" | "both") => {
    const there = side === "both" ? true : r[side] !== null, first = side !== "now", at = i === t.row, on = !!t.ticks?.includes(r.id), kind = kindOf(r);
    return (
      <div role="row" aria-selected={at} class={`row flow ${there ? cls[kind] : "empty"}${at ? (state.focus === "middle" ? " cur" : " cur dim") : ""}${r.reviewed ? " seen" : ""}`} key={r.id} onMouseDown={() => { t.row = i; state.focus = "middle"; draw(); }}
        onContextMenu={menuOn((e) => { t.row = i; return changeMenu(t, r, (e.target as Element).closest<HTMLElement>("[data-column]")?.dataset.column); })}>
        <div class="mark">
          {first && may && <input type="checkbox" tabIndex={-1} checked={on} aria-label="Tick this row" title="Tick this row. With Shift, all in between" onClick={(e) => tick(i, e.shiftKey)} />}
          <b>{there ? sign[kind] : ""}</b>
          {first && may && <button class="only" tabIndex={-1} title={t.other === undefined ? "Roll back this row…" : `Make this row like in ${t.other}…`} aria-label={t.other === undefined ? "Roll back this row" : "Make this row alike"} onClick={() => { t.row = i; askRollBack("row", { db: t.db, other: t.other, table: t.table, rows: [r] }); }}><Icon name="undo" /></button>}
        </div>
        {columns.map((k, m) => {
          const d = differs(r, k), one = side === "before" ? r.before?.[k] : side === "now" ? r.now?.[k] : (r.now ?? r.before)?.[k];
          return <div role="gridcell" data-column={c.columns[k]} class={`cell${m === 0 ? " first" : ""}${numbers[k] ? " num" : ""}${there && one == null ? " null" : ""}${d ? (side === "before" ? " was" : " now") : ""}`} style={{ width: size(k, side) }} title={there && one && one.length > 40 ? one.slice(0, 1000) : undefined} key={k}>{!there ? "" : side === "both" && d ? <><s>{plain(r.before![k])}</s> <b>{plain(one)}</b></> : plain(one)}</div>;
        })}
        {side !== "before" && t.other === undefined && <button class="cell seen" tabIndex={-1} onClick={(e) => { e.stopPropagation(); t.row = i; void review([r]); }}>{r.reviewed ? "✓ reviewed" : <span class="offerseen">mark as reviewed</span>}</button>}
      </div>
    );
  };
  const table = (side: "before" | "now" | "both", title: string) => (
    <div class="half" role="grid" aria-label={title}>
      <div class="bar quiet">{title}</div>
      <div class="row flow headline" role="row">
        <div class="mark">{side !== "now" && may && <input type="checkbox" tabIndex={-1} aria-label="Tick all rows that are shown" checked={rows.length > 0 && rows.every((r) => t.ticks?.includes(r.id))} onChange={() => { const every = rows.every((r) => t.ticks?.includes(r.id)); t.ticks = every ? [] : rows.map((r) => r.id); draw(); }} />}</div>
        {columns.map((k, m) => <div role="columnheader" class={`cell${m === 0 ? " first" : ""}${numbers[k] ? " num" : ""}`} style={{ width: size(k, side) }} key={k} onContextMenu={menuOn(() => [...columnEntries(t.db, t.table, c.columns[k]!), "-", ...middleMenu()])}><span class="name">{c.columns[k]}</span>{c.key.includes(c.columns[k]!) && <small> key</small>}</div>)}
      </div>
      {rows.map((r, i) => line(r, i, side))}
    </div>
  );
  if (!c.rows.length) return null;
  if (!rows.length) return <p class="pad quiet">None of these rows is shown. The switches above bring them back.</p>;
  return wide ? <div class="halves">{table("before", titles[0])}{table("now", titles[1])}</div> : table("both", titles[2]);
}
