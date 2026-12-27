// A table that draws only the rows in view, however many there are.
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Value } from "./api";
import { cellOf, editOf, setCell } from "./edit";
import { changesOf, documents, draw, keyOf, load, nothing, state, time, type Tab } from "./state";

const HIGH = 24;
type TableTab = Extract<Tab, { kind: "table" }>;

/** One line of a value. Line breaks and tabs are shown, because they are there. */
export const plain = (v: Value | undefined) => (v == null ? nothing() : v.length > 300 ? v.slice(0, 300).replace(/\n/g, "⏎").replace(/\t/g, "⇥") + "…" : v.replace(/\n/g, "⏎").replace(/\t/g, "⇥"));
/** A document or a list on several lines. Only spaces are added, because a program that reads it first would round long numbers. */
export function unfolded(v: Value | undefined): string {
  if (v == null) return nothing();
  if (!/^[{[]/.test(v) || v.length > 200_000) return v;
  try { JSON.parse(v); } catch { return v; }
  let out = "", deep = 0;
  for (const m of v.matchAll(/"(?:[^"\\]|\\.)*"|[{[]\s*[}\]]|[{}[\],:]|[^\s"{}[\],:]+|\s+/g)) {
    const t = m[0], line = () => "\n" + "  ".repeat(Math.max(0, deep));
    if (/^\s/.test(t)) continue;
    if (t.length > 1) out += /^[{[]\s+[}\]]$/.test(t) ? t[0]! + t[t.length - 1] : t;
    else if (t === "{" || t === "[") { deep++; out += t + line(); }
    else if (t === "}" || t === "]") { deep--; out += line() + t; }
    else out += t === "," ? t + line() : t === ":" ? ": " : t;
  }
  return out;
}
export const isNumber = (kind: string | undefined) => /^(small|big)?int|^long|^integer|^numeric|^decimal|^real|^double|^float|^money|^oid/.test(kind ?? "");
/** As wide as the longest of the first rows, within limits. */
export function widths(columns: string[], rows: Value[][], key: string[] = []): number[] {
  return columns.map((c, i) => Math.min(42, Math.max(c.length + (key.includes(c) ? 6 : 2), 4, ...rows.slice(0, 100).map((r) => plain(r[i]).length))) * 7.4 + 22);
}

export function Grid({ t }: { t: TableTab }) {
  const g = t.grid;
  const box = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [high, setHigh] = useState(600);
  const wide = useRef<{ of: string; all: number[] }>({ of: "", all: [] });
  const id = `${t.db} ${t.table} ${g.columns.join()}`;
  if (wide.current.of !== id && g.rows.length) wide.current = { of: id, all: widths(g.columns, g.rows, g.key) };
  const w = wide.current.all;

  const c = changesOf(t.db, t.table);
  const marks = new Map(c?.rows.filter((r) => r.now).map((r) => [JSON.stringify(r.key), r]));
  // Rows that are gone have no place among those that are there, so they stand in front.
  const gone = c && !g.hideGone && !g.find && !g.before ? c.rows.filter((r) => !r.now && r.before).slice(0, 50) : [];
  const count = g.rows.length + gone.length;

  useLayoutEffect(() => {
    const b = box.current;
    if (!b) return;
    const see = new ResizeObserver(() => setHigh(b.clientHeight));
    see.observe(b);
    setHigh(b.clientHeight);
    return () => see.disconnect();
  }, []);
  // When rows come or go in front, everything on the screen stays where it is.
  const front = useRef(g.front);
  useLayoutEffect(() => {
    const by = front.current - g.front;
    front.current = g.front;
    if (by && box.current) { box.current.scrollTop += by * HIGH; setTop(box.current.scrollTop); }
  }, [g.front]);
  // The grid follows the cursor when it was moved, and not when the user scrolls away from it.
  useEffect(() => {
    const b = box.current;
    if (!b || !g.rows.length) return;
    const y = (g.row + gone.length) * HIGH;
    if (y < b.scrollTop) b.scrollTop = g.row === 0 ? 0 : y;
    else if (y + HIGH > b.scrollTop + b.clientHeight - HIGH) b.scrollTop = y + 2 * HIGH - b.clientHeight;
    const left = 26 + w.slice(0, g.column).reduce((a, b) => a + b, 0), own = w[g.column] ?? 0, fixed = 26 + (w[0] ?? 0);
    if (g.column > 0 && left - fixed < b.scrollLeft) b.scrollLeft = left - fixed;
    else if (left + own > b.scrollLeft + b.clientWidth) b.scrollLeft = left + own - b.clientWidth;
    if (g.column === 0) b.scrollLeft = 0;
    setTop(b.scrollTop);
  }, [g.moved, g.column, w.length, t]);

  g.look = Math.max(0, Math.floor(top / HIGH) - gone.length);
  const from = Math.max(0, Math.floor(top / HIGH) - 10), to = Math.min(count, Math.ceil((top + high) / HIGH) + 10);
  useEffect(() => {
    if (!g.busy && !g.why && g.after && to > count - 60) void load(t, "more");
    if (!g.busy && !g.why && g.before && from < 60) void load(t, "back");
  }, [from, to, g.busy, g.rows]);

  const cell = (v: Value | undefined, i: number, more = "") => (
    <div role="gridcell" class={`cell${isNumber(g.kinds[i]) ? " num" : ""}${v == null ? " null" : ""}${i === 0 ? " first" : ""}${more}`} style={{ width: `${w[i] ?? 80}px` }} key={i}>{plain(v)}</div>
  );
  const lines = [];
  for (let n = from; n < to; n++) {
    const lost = gone[n];
    if (lost) {
      // The columns of the comparison can be fewer than those of the table.
      lines.push(<div role="row" class="row gone" key={`gone ${n}`} style={{ top: `${n * HIGH}px` }}><div class="mark">−</div>{g.columns.map((name, i) => { const at = c!.columns.indexOf(name); return cell(at < 0 ? (documents() ? null : "") : lost.before![at], i); })}</div>);
      continue;
    }
    const at = n - gone.length, row = g.rows[at]!;
    const mark = c?.key.length ? marks.get(JSON.stringify(keyOf(g, row))) : undefined;
    const on = at === g.row, edit = editOf(g, row);
    lines.push(
      <div role="row" aria-selected={on} aria-rowindex={g.skipped + at + 1} class={`row${mark ? (mark.before ? " chg" : " new") : ""}${on ? (state.focus === "middle" ? " cur" : " cur dim") : ""}${edit?.remove ? " leaves" : ""}`} key={at} style={{ top: `${n * HIGH}px` }}
        onMouseDown={(e) => {
          if ((e.target as HTMLElement).closest(".typing")) return;
          g.typing = null; g.row = at; state.focus = "middle";
          const i = [...(e.currentTarget as HTMLElement).querySelectorAll(".cell")].indexOf((e.target as HTMLElement).closest(".cell")!);
          if (i >= 0) g.column = i;
          draw();
        }} onDblClick={() => { t.details = true; draw(); }}>
        <div class="mark" title={edit ? "Not written yet" : mark ? (mark.before ? "Changed since the checkpoint" : "New since the checkpoint") : undefined}>{edit ? <span class="honey">{edit.remove ? "✕" : "✎"}</span> : mark ? (mark.before ? "~" : "+") : ""}</div>
        {g.columns.map((name, i) => {
          const was = mark?.before ? c!.columns.indexOf(name) : -1;
          const differs = was >= 0 && mark!.before![was] !== mark!.now![was];
          if (on && i === g.column && g.typing !== null) return <Typing g={g} width={w[i] ?? 80} first={i === 0} key={i} />;
          return cell(cellOf(g, row, i), i, `${differs ? " now" : ""}${edit && name in edit.now ? " pend" : ""}${on && i === g.column ? " here" : ""}`);
        })}
      </div>,
    );
  }
  const full = 26 + w.reduce((a, b) => a + b, 0);
  return (
    <div class="grid" ref={box} role="grid" aria-label={t.table} aria-rowcount={-1} onScroll={(e) => setTop((e.currentTarget as HTMLElement).scrollTop)}>
      <div class="row headline" role="row" style={{ width: `${full}px` }}>
        <div class="mark" />
        {g.columns.map((name, i) => (
          <div role="columnheader" aria-sort={g.sort === name ? (g.down ? "descending" : "ascending") : "none"} class={`cell${isNumber(g.kinds[i]) ? " num" : ""}${i === 0 ? " first" : ""}${i === g.column ? " here" : ""}`} style={{ width: `${w[i] ?? 80}px` }} key={name} title={g.kinds[i]}
            onClick={() => { g.column = i; if (g.sort !== name) { g.sort = name; g.down = false; } else if (!g.down) g.down = true; else { g.sort = null; g.down = false; } void load(t, "start"); }}>
            {name}{g.key.includes(name) && <small> key</small>}{g.sort === name && (g.down ? " ↓" : " ↑")}
          </div>
        ))}
      </div>
      <div class="lines" style={{ height: `${count * HIGH}px`, width: `${full}px` }}>{lines}</div>
      {g.why && <p class="pad gone">{g.why}</p>}
      {!g.why && !g.busy && !count && <p class="pad quiet">{g.find ? "No row holds this text" : "There is no row in it"}</p>}
    </div>
  );
}

/** The cell that is being changed. Enter keeps what was typed, and Tab goes on to the next one. */
function Typing({ g, width, first }: { g: TableTab["grid"]; width: number; first: boolean }) {
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => { box.current?.focus(); box.current?.select(); }, []);
  const lines = Math.min(8, (g.typing ?? "").split("\n").length);
  return (
    <div role="gridcell" class={`cell typing${first ? " first" : ""}`} style={{ width: `${width}px` }}>
      <textarea ref={box} spellcheck={false} aria-label={`${g.columns[g.column]}, new value`} value={g.typing ?? ""} rows={lines} style={{ width: `${Math.max(width, 220)}px` }}
        onInput={(e) => { g.typing = e.currentTarget.value; draw(); }}
        onKeyDown={(e) => {
          if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
            e.preventDefault(); e.stopPropagation();
            setCell(e.currentTarget.value);
            if (e.key === "Tab" && g.column < g.columns.length - 1) { g.column++; g.typing = cellOf(g, g.rows[g.row]!, g.column) ?? ""; draw(); }
          }
        }} />
    </div>
  );
}

/** One row with all its values, and what they were. */
export function Details({ t }: { t: TableTab }) {
  const g = t.grid, row = g.rows[g.row];
  if (!row) return null;
  const c = changesOf(t.db, t.table), change = c?.key.length ? c.rows.find((r) => r.now && JSON.stringify(r.key) === JSON.stringify(keyOf(g, row))) : undefined;
  const since = state.changes[t.db];
  const table = state.tables[t.db];
  const links = Array.isArray(table) ? (table.find((x) => x.name === t.table)?.links ?? []) : [];
  return (
    <aside class="side" aria-label="Whole row">
      <h2>Row {keyOf(g, row).join(", ")} {change && <span class={`lab ${change.before ? "dev" : "fresh"}`}>{change.before ? "~ changed" : "+ new"}</span>}</h2>
      <dl class="facts">
        {g.columns.map((name, i) => {
          const at = change?.before ? c!.columns.indexOf(name) : -1;
          const was = at >= 0 ? change!.before![at] : undefined, differs = at >= 0 && was !== change!.now![at];
          const link = links.find((l) => l.columns.includes(name));
          return [
            <dt key={name}>{name}</dt>,
            <dd key={`${name} value`} class={row[i] == null ? "null" : ""}>{differs ? <b>{unfolded(row[i])}</b> : unfolded(row[i])}{differs && <span class="quiet"> was {unfolded(was)}</span>}{link && <span class="faint"> → {link.to}</span>}</dd>,
          ];
        })}
      </dl>
      {change && <p class="quiet">{change.before ? "Changed" : "Added"} since {typeof since === "object" ? time(since.since.taken) : "the checkpoint"}. Who did it can't be seen in the database. The record shows which commands ran in that time.</p>}
    </aside>
  );
}
