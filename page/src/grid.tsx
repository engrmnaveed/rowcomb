// A table that draws only the rows in view, however many there are.
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Value } from "./api";
import { canChange, cellOf, editOf, setCell, settle, startTyping, tableOf } from "./edit";
import { Icon, kindOfColumn } from "./icons";
import { columnsLook, keep, look } from "./look";
import { cellMenu, followLink, headerMenu } from "./menus";
import { openMenu } from "./menu";
import { detailsMenu, goneMenu, menuOn, spaceMenu, typingMenu } from "./places";
import { copyText, heldIn, lookId, range, several, shown, unselect, within, type Source } from "./select";
import { changesOf, draw, keyOf, load, nothing, sortBy, state, time, type GridState, type Tab } from "./state";

const HIGH = 24;
/** The place at the left for a sign and the number of the row. */
const EDGE = 54;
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
export const isNumber = (kind: string | undefined) => kindOfColumn(kind) === "number";
// What a text takes on the screen, in the letters of the page. A guess by the number of letters cut off dates while half of the page was empty.
let ruler: CanvasRenderingContext2D | null = null;
function wide(text: string, bold = false): number {
  ruler ??= document.createElement("canvas").getContext("2d")!;
  const b = getComputedStyle(document.body);
  ruler.font = `${bold ? "600 " : ""}${b.fontSize} ${b.fontFamily}`;
  // In the table all digits are equally wide, and the canvas doesn't know that.
  return ruler.measureText(text.replace(/\d/g, "0")).width;
}
const LEAST = 48, MOST = 360;
/** As wide as the longest of the first rows needs, within limits. */
export function fit(column: string, values: (Value | undefined)[], most = MOST): number {
  const head = wide(column, true) + 62;
  const longest = [...new Set(values.map((v) => plain(v).slice(0, 200)))].reduce((n, v) => Math.max(n, wide(v)), 0) + 24;
  return Math.ceil(Math.min(most, Math.max(LEAST, head, longest)));
}
export const widths = (columns: string[], rows: Value[][]): number[] => columns.map((c, i) => fit(c, rows.slice(0, 100).map((r) => r[i])));

const measured = new WeakMap<GridState, Map<string, number>>();
export function widthOf(g: GridState, s: Source, i: number): number {
  const name = g.columns[i]!, own = lookId(s) ? columnsLook(lookId(s)!).widths : g.own.widths;
  if (own?.[name]) return own[name]!;
  let all = measured.get(g);
  if (!all) measured.set(g, (all = new Map()));
  const had = all.get(name);
  if (had) return had;
  const now = fit(name, g.rows.slice(0, 100).map((r) => r[i]));
  if (g.rows.length) all.set(name, now);
  return now;
}
export function setWidth(g: GridState, s: Source, i: number, to: number | "fit") {
  const l = lookId(s) ? columnsLook(lookId(s)!) : g.own;
  (l.widths ??= {})[g.columns[i]!] = to === "fit" ? fit(g.columns[i]!, g.rows.map((r) => r[i]), 1200) : Math.max(LEAST, Math.round(to));
  keep();
  draw();
}

/** Rows that are gone have no place among those that are there, so a few of them stand in front. The comparison has all. */
const FEW = 5;

export function Grid({ g, s, t }: { g: GridState; s: Source; t: TableTab | null }) {
  const box = useRef<HTMLDivElement>(null);
  const [top, setTop] = useState(0);
  const [high, setHigh] = useState(600);
  /** Where a header that is being dragged would land. */
  const [land, setLand] = useState<{ from: number; at: number } | null>(null);
  within(g, s);
  const all = shown(g, s), held = heldIn(g, s), w = all.map((i) => widthOf(g, s, i));
  // Where each column that is held in place stands.
  const lefts = all.map((i, n) => (held.has(g.columns[i]!) ? EDGE + w.slice(0, n).reduce((a, b) => a + b, 0) : null));
  const lastHeld = lefts.reduce<number>((n, l, i) => (l === null ? n : i), -1), fixed = EDGE + w.slice(0, lastHeld + 1).reduce((a, b) => a + b, 0);

  const c = t ? changesOf(t.db, t.table) : undefined;
  const marks = new Map(c?.rows.filter((r) => r.now).map((r) => [JSON.stringify(r.key), r]));
  const lostAll = c && !look.noGone && !g.find && !g.filter && !g.before ? c.rows.filter((r) => !r.now && r.before) : [];
  const gone = lostAll.slice(0, FEW), more = c && lostAll.length ? c.gone - gone.length : 0, front = gone.length + (more > 0 ? 1 : 0);
  const count = g.rows.length + front;

  useLayoutEffect(() => {
    const b = box.current;
    if (!b) return;
    const see = new ResizeObserver(() => setHigh(b.clientHeight));
    see.observe(b);
    setHigh(b.clientHeight);
    return () => see.disconnect();
  }, []);
  // When rows come or go in front, everything on the screen stays where it is.
  const had = useRef(g.front);
  useLayoutEffect(() => {
    const by = had.current - g.front;
    had.current = g.front;
    if (by && box.current) { box.current.scrollTop += by * HIGH; setTop(box.current.scrollTop); }
  }, [g.front]);
  // The grid follows the cursor when it was moved, and not when the user scrolls away from it. In the same step in which the rows are drawn:
  // later, rows could have come in front, and the cursor would be looked for at a place that is right for other rows.
  useLayoutEffect(() => {
    const b = box.current;
    if (!b || !g.rows.length) return;
    const y = (g.row + front) * HIGH, n = all.indexOf(g.column);
    if (y < b.scrollTop) b.scrollTop = g.row === 0 ? 0 : y;
    else if (y + HIGH > b.scrollTop + b.clientHeight - HIGH) b.scrollTop = y + 2 * HIGH - b.clientHeight;
    const left = EDGE + w.slice(0, n).reduce((a, b) => a + b, 0), own = w[n] ?? 0;
    if (n > lastHeld && left - fixed < b.scrollLeft) b.scrollLeft = left - fixed;
    else if (n > lastHeld && left + own > b.scrollLeft + b.clientWidth) b.scrollLeft = Math.min(left - fixed, left + own - b.clientWidth);
    setTop(b.scrollTop);
  }, [g.moved, g.column, all.length, g]);

  g.look = Math.max(0, Math.floor(top / HIGH) - front);
  const from = Math.max(0, Math.floor(top / HIGH) - 10), to = Math.min(count, Math.ceil((top + high) / HIGH) + 10);
  useEffect(() => {
    if (!t) return;
    if (!g.busy && !g.why && g.after && to > count - 60) void load(t, "more");
    if (!g.busy && !g.why && g.before && from < 60) void load(t, "back");
  }, [from, to, g.busy, g.rows]);

  /** The row and the column under the mouse. Beside the cells there is only a row. */
  const under = (e: Element | null) => {
    const row = e?.closest<HTMLElement>("[data-r]"), cell = e?.closest<HTMLElement>("[data-c]");
    return row && box.current?.contains(row) ? { row: Number(row.dataset.r), column: cell ? Number(cell.dataset.c) : null } : null;
  };
  const press = (e: MouseEvent) => {
    const at = under(e.target as Element);
    if (!at || (e.target as Element).closest(".typing")) return;
    settle(); state.focus = "middle";
    const mark = e.button === 2 ? range(g, s) : null;
    // A right click inside of what is selected is about all of it.
    if (mark && several(g) && at.row >= mark.top && at.row <= mark.bottom && (at.column === null || mark.columns.includes(at.column))) return draw();
    if (e.shiftKey && e.button === 0) { g.from ??= { row: g.row, column: g.column }; if (at.column === null) g.whole = true; } else { unselect(g); if (at.column === null) { g.whole = true; g.from = { row: at.row, column: g.column }; } }
    g.row = at.row;
    if (at.column !== null) g.column = at.column;
    draw();
    if (e.button !== 0) return;
    e.preventDefault();
    if (document.activeElement instanceof HTMLElement && document.activeElement !== document.body) document.activeElement.blur();
    const first = g.from ?? { row: at.row, column: at.column ?? g.column };
    const move = (m: MouseEvent) => {
      const b = box.current!, r = b.getBoundingClientRect();
      // At an edge the table goes on.
      if (m.clientY > r.bottom - 6) b.scrollTop += HIGH; else if (m.clientY < r.top + HIGH) b.scrollTop -= HIGH;
      const x = Math.max(r.left + EDGE + 2, Math.min(m.clientX, r.right - 18)), y = Math.max(r.top + HIGH + 2, Math.min(m.clientY, r.bottom - 18));
      const now = under(document.elementFromPoint(at.column === null ? r.left + 4 : x, y));
      if (!now || (now.row === g.row && (now.column === null || now.column === g.column))) return;
      g.from = first; g.row = now.row;
      if (now.column !== null && at.column !== null) g.column = now.column;
      draw();
    };
    const up = () => { removeEventListener("mousemove", move); removeEventListener("mouseup", up); };
    addEventListener("mousemove", move);
    addEventListener("mouseup", up);
  };

  /** Drags a header to another place, or sorts by it if it wasn't moved. */
  const take = (e: PointerEvent, n: number) => {
    if (e.button !== 0 || (e.target as Element).closest(".edge, .more")) return;
    settle();
    const start = e.clientX, i = all[n]!;
    let at = -1;
    const move = (m: PointerEvent) => {
      if (at < 0 && Math.abs(m.clientX - start) < 6) return;
      const heads = [...box.current!.querySelectorAll<HTMLElement>(".headline [data-h]")].map((h) => h.getBoundingClientRect());
      at = heads.findIndex((h) => m.clientX < h.left + h.width / 2);
      if (at < 0) at = heads.length;
      setLand({ from: n, at });
    };
    const up = () => {
      removeEventListener("pointermove", move); removeEventListener("pointerup", up);
      setLand(null);
      if (at < 0) { g.column = i; const next = g.sort !== g.columns[i] ? false : g.down ? null : true; void sortBy(t, g, next === null ? null : g.columns[i]!, next === true); return; }
      if (at !== n && at !== n + 1) moveColumn(g, s, i, at);
    };
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  };
  const stretch = (e: PointerEvent, n: number) => {
    e.preventDefault(); e.stopPropagation();
    if (e.button !== 0) return;
    const start = e.clientX, was = w[n]!, i = all[n]!;
    const move = (m: PointerEvent) => setWidth(g, s, i, was + m.clientX - start);
    const up = () => { removeEventListener("pointermove", move); removeEventListener("pointerup", up); document.body.classList.remove("stretching"); };
    document.body.classList.add("stretching");
    addEventListener("pointermove", move);
    addEventListener("pointerup", up);
  };

  const some = several(g) ? range(g, s) : null;
  const cell = (v: Value | undefined, n: number, more = "") => {
    const i = all[n]!;
    return <div role="gridcell" data-c={i} class={`cell${isNumber(g.kinds[i]) ? " num" : ""}${v == null ? " null" : ""}${lefts[n] === null ? "" : ` held${n === lastHeld ? " last" : ""}`}${more}`} style={{ width: `${w[n]}px`, left: lefts[n] === null ? undefined : `${lefts[n]}px` }} key={i}>{plain(v)}</div>;
  };
  const lines = [];
  for (let n = from; n < to; n++) {
    const lost = gone[n];
    if (lost) {
      // The columns of the comparison can be fewer than those of the table.
      lines.push(<div role="row" class="row gone" key={`gone ${n}`} style={{ top: `${n * HIGH}px` }} title="Gone since the checkpoint" onContextMenu={t ? menuOn((e) => { const i = (e.target as Element).closest<HTMLElement>("[data-c]")?.dataset.c, k = i === undefined ? -1 : c!.columns.indexOf(g.columns[Number(i)]!); return goneMenu(t, lost, k < 0 ? null : lost.before![k] ?? null); }) : undefined}><div class="mark"><b>−</b></div>{all.map((i, k) => { const at = c!.columns.indexOf(g.columns[i]!); return cell(at < 0 ? "" : lost.before![at], k); })}</div>);
      continue;
    }
    if (n < front) { lines.push(<div class="row gone note" key="more gone" style={{ top: `${n * HIGH}px` }}><div class="mark" /><span>{more.toLocaleString("en")} more rows are gone. The comparison shows them all</span></div>); continue; }
    const at = n - front, row = g.rows[at]!;
    const mark = c?.key.length ? marks.get(JSON.stringify(keyOf(g, row))) : undefined;
    const on = at === g.row, edit = editOf(g, row), inside = some && at >= some.top && at <= some.bottom;
    lines.push(
      <div role="row" data-r={at} aria-selected={on || !!inside} aria-rowindex={g.skipped + at + 1} class={`row${mark ? (mark.before ? " chg" : " new") : ""}${on ? (state.focus === "middle" ? " cur" : " cur dim") : ""}${edit?.remove ? " leaves" : ""}${inside && some!.whole ? " all" : ""}`} key={at + g.front} style={{ top: `${n * HIGH}px` }}>
        <div class="mark" title={edit ? "Not written yet" : mark ? (mark.before ? "Changed since the checkpoint" : "New since the checkpoint") : undefined}>{edit ? <b class="honey">{edit.remove ? "✕" : "✎"}</b> : mark && <b>{mark.before ? "~" : "+"}</b>}<span>{g.fromEnd ? "" : (g.skipped + at + 1).toLocaleString("en")}</span></div>
        {all.map((i, k) => {
          const name = g.columns[i]!, was = mark?.before ? c!.columns.indexOf(name) : -1;
          const differs = was >= 0 && mark!.before![was] !== mark!.now![was];
          if (on && i === g.column && g.typing !== null) return <Typing g={g} s={s} width={w[k]!} left={lefts[k] ?? null} key={i} />;
          return cell(cellOf(g, row, i), k, `${differs ? " now" : ""}${edit && name in edit.now ? " pend" : ""}${on && i === g.column ? " here" : ""}${inside && some!.columns.includes(i) ? " in" : ""}`);
        })}
      </div>,
    );
  }
  const full = EDGE + w.reduce((a, b) => a + b, 0);
  return (
    <div class={`grid${g.busy && !g.rows.length ? " waiting" : ""}${g.why && (g.filter || g.rows.length) ? " old" : ""}`} ref={box} role="grid" aria-label={s.table ?? "Answer"} aria-rowcount={-1} aria-multiselectable="true" onScroll={(e) => setTop((e.currentTarget as HTMLElement).scrollTop)}
      onMouseDown={press} onDblClick={(e) => { const at = under(e.target as Element); if (!at || (e.target as Element).closest(".typing")) return; if (at.column !== null && canChange()) startTyping(); else if (t) { t.details = true; draw(); } }}
      onContextMenu={menuOn((e) => ((e.target as Element).closest(".typing") ? typingMenu(g) : under(e.target as Element) ? cellMenu(t, g, s) : spaceMenu(t, g, s)))}>
      <div class="row headline" role="row" style={{ width: `${full}px` }}>
        <button class="mark" title="Select every row that is here" aria-label="Select every row" onClick={() => { g.from = { row: 0, column: g.column }; g.row = Math.max(0, g.rows.length - 1); g.whole = true; draw(); }} />
        {all.map((i, n) => {
          const name = g.columns[i]!;
          return (
            <div role="columnheader" data-h={i} aria-sort={g.sort === name ? (g.down ? "descending" : "ascending") : "none"} class={`cell${lefts[n] === null ? "" : ` held${n === lastHeld ? " last" : ""}`}${i === g.column ? " here" : ""}${land?.from === n ? " taken" : ""}${land?.at === n ? " before" : ""}${land && land.at === all.length && n === all.length - 1 ? " after" : ""}`}
              style={{ width: `${w[n]}px`, left: lefts[n] === null ? undefined : `${lefts[n]}px` }} key={name} title={`${name}, ${g.kinds[i] || "of no kind"}${g.key.includes(name) ? ", key" : ""}`}
              onPointerDown={(e) => take(e, n)} onClick={(e) => { if (e.detail === 0 && e.target === e.currentTarget) void sortBy(t, g, name, g.sort === name && !g.down); }} onContextMenu={menuOn(() => { settle(); g.column = i; return headerMenu(t, g, s, i); })}>
              <Icon name={g.sort === name ? (g.down ? "down" : "up") : g.key.includes(name) ? "key" : kindOfColumn(g.kinds[i])} /><span class="name">{name}</span>
              <button class="more" tabIndex={-1} aria-label={`Menu of ${name}`} onClick={(e) => { settle(); g.column = i; const r = e.currentTarget.getBoundingClientRect(); openMenu(r.left, r.bottom, headerMenu(t, g, s, i)); }}><Icon name="opened" /></button>
              <span class="edge" title="Drag to resize. Double-click to fit" onPointerDown={(e) => stretch(e, n)} onDblClick={(e) => { e.stopPropagation(); setWidth(g, s, i, "fit"); }} />
            </div>
          );
        })}
      </div>
      <div class="lines" style={{ height: `${count * HIGH}px`, width: `${full}px` }}>{lines}</div>
      {g.why && !g.filter && !g.rows.length && <p class="pad gone">{g.why}</p>}
      {!g.why && g.busy && !g.rows.length && <p class="pad quiet">Loading…</p>}
      {!g.why && !g.busy && !count && <p class="pad quiet">{g.find || g.filter ? "No row fits the filter" : "There is no row in it"}</p>}
    </div>
  );
}

/** Puts a column in front of the one that stands at a place now. Over the line of those that are held, it becomes one of them or stops being one. */
export function moveColumn(g: GridState, s: Source, i: number, at: number) {
  const all = shown(g, s), l = lookId(s) ? columnsLook(lookId(s)!) : g.own, names = all.map((x) => g.columns[x]!), name = g.columns[i]!;
  const was = names.indexOf(name), rest = names.filter((n) => n !== name), to = at > was ? at - 1 : at;
  rest.splice(to, 0, name);
  const held = heldIn(g, s), n = held.size, inFront = to < n - (held.has(name) ? 1 : 0) || (held.has(name) && to < n);
  if (n && inFront !== held.has(name)) l.pinned = rest.slice(0, inFront ? n + 1 : n - 1);
  l.order = [...rest, ...(l.hidden ?? [])];
  keep();
  draw();
}

/** The cell that is being changed. Enter keeps what was typed, and Tab goes on to the next one. */
function Typing({ g, s, width, left }: { g: GridState; s: Source; width: number; left: number | null }) {
  const box = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => { box.current?.focus(); box.current?.select(); }, []);
  const lines = Math.min(8, (g.typing ?? "").split("\n").length);
  // Which cell this field is for. When it closes because the next cell is typed in already, that one isn't its business.
  const column = g.column, row = g.rows[g.row];
  return (
    <div role="gridcell" class={`cell typing${left === null ? "" : " held"}`} style={{ width: `${width}px`, left: left === null ? undefined : `${left}px` }}>
      <textarea ref={box} spellcheck={false} aria-label={`${g.columns[g.column]}, new value`} value={g.typing ?? ""} rows={lines} style={{ width: `${Math.max(width, 220)}px` }}
        onInput={(e) => { g.typing = e.currentTarget.value; draw(); }} onBlur={() => { if (!state.menu && document.hasFocus() && g.column === column && g.rows[g.row] === row) settle(); }}
        onKeyDown={(e) => {
          if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
            e.preventDefault(); e.stopPropagation();
            // Going through a cell changes nothing. NULL and an empty text look the same in this field, and only typing makes one of the other.
            if (e.currentTarget.value !== (cellOf(g, g.rows[g.row]!, g.column) ?? "")) setCell(e.currentTarget.value); else { g.typing = null; draw(); }
            if (e.key !== "Tab") return;
            // To the next cell as they stand on the screen. What the database works out can't be typed.
            const all = shown(g, s), made = new Set(s.table === null ? [] : tableOf(s.db, s.table)?.columns.filter((c) => c.generated).map((c) => c.name));
            const next = (e.shiftKey ? all.slice(0, all.indexOf(g.column)).reverse() : all.slice(all.indexOf(g.column) + 1)).find((i) => !made.has(g.columns[i]!));
            if (next !== undefined) { g.column = next; g.typing = cellOf(g, g.rows[g.row]!, next) ?? ""; draw(); }
          }
        }} />
    </div>
  );
}

/** Drags the edge between two parts of the page. */
export function dragEdge(e: PointerEvent, was: number, way: 1 | -1, set: (to: number) => void, up = false) {
  e.preventDefault();
  const start = up ? e.clientY : e.clientX;
  const move = (m: PointerEvent) => { set(Math.round(was + way * ((up ? m.clientY : m.clientX) - start))); keep(); draw(); };
  const end = () => { removeEventListener("pointermove", move); removeEventListener("pointerup", end); document.body.classList.remove("stretching", "up"); };
  document.body.classList.add("stretching", ...(up ? ["up"] : []));
  addEventListener("pointermove", move);
  addEventListener("pointerup", end);
}

/** One row with all its values, and what they were. */
export function Details({ t }: { t: TableTab }) {
  const g = t.grid, row = g.rows[g.row];
  if (!row) return null;
  const c = changesOf(t.db, t.table), change = c?.key.length ? c.rows.find((r) => r.now && JSON.stringify(r.key) === JSON.stringify(keyOf(g, row))) : undefined;
  const since = state.changes[t.db];
  const links = tableOf(t.db, t.table)?.links ?? [], s: Source = { db: t.db, table: t.table };
  /** A field here is a cell of the table. One whose column is hidden can only be copied, or shown again. */
  const field = (i: number) => menuOn(() => {
    if (shown(g, s).includes(i)) { unselect(g); g.column = i; return cellMenu(t, g, s); }
    const name = g.columns[i]!;
    return [{ name: "Show this column in the table", icon: "columns", run: () => { const l = columnsLook(lookId(s)!); l.hidden = l.hidden?.filter((x) => x !== name); keep(); draw(); } }, row[i] != null && { name: "Copy", icon: "copy", run: () => void copyText(row[i]!, "One value") }, "-", ...detailsMenu(t, s)];
  });
  return (
    <aside class="side" aria-label="Whole row" style={{ width: state.narrow ? undefined : `${look.side ?? 320}px` }} onContextMenu={menuOn(() => detailsMenu(t, s))}>
      <span class="handle" onPointerDown={(e) => dragEdge(e, look.side ?? 320, -1, (n) => { look.side = Math.max(220, Math.min(innerWidth - 400, n)); })} />
      <button class="only close" aria-label="Close" onClick={() => { t.details = false; draw(); }}><Icon name="close" /></button>
      <h2>Row {keyOf(g, row).join(", ")} {change && <span class={`lab ${change.before ? "dev" : "fresh"}`}>{change.before ? "~ changed" : "+ new"}</span>}</h2>
      <dl class="facts">
        {g.columns.map((name, i) => {
          const at = change?.before ? c!.columns.indexOf(name) : -1;
          const was = at >= 0 ? change!.before![at] : undefined, differs = at >= 0 && was !== change!.now![at];
          const link = links.find((l) => l.columns.includes(name));
          return [
            <dt key={name} onContextMenu={field(i)}>{name}</dt>,
            <dd key={`${name} value`} class={row[i] == null ? "null" : ""} onContextMenu={field(i)}>{differs ? <b>{unfolded(row[i])}</b> : unfolded(row[i])}{differs && <span class="quiet"> was {unfolded(was)}</span>}{link && row[i] != null && <button class="go" title={`Show this row of ${link.to}`} onClick={() => followLink(t, link)}><Icon name="link" /> {link.to}</button>}</dd>,
          ];
        })}
      </dl>
      {change && <p class="quiet">{change.before ? "Changed" : "Added"} since {typeof since === "object" ? time(since.since.taken) : "the checkpoint"}. Who did it can't be seen in the database. The record shows which commands ran in that time.</p>}
    </aside>
  );
}
