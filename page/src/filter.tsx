// The field for conditions, in the language of the database, with what could come next.
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { ask, type Rows, type Table } from "./api";
import { tableOf } from "./edit";
import { Icon, kindOfColumn } from "./icons";
import { grid } from "./keys";
import { commonValues, languageOf } from "./lang";
import { look } from "./look";
import { openMenuAt } from "./menu";
import { filterMenu, menuOn } from "./places";
import { range, several } from "./select";
import { apply, count, db, draw, state, type Tab } from "./state";

type TableTab = Extract<Tab, { kind: "table" }>;
interface Offer { name: string; what?: string; /** What is put there in place of the name. */ text?: string }
interface Offers { from: number; all: Offer[]; at: number }

/** The values that a column holds most often. They are asked for once a minute at most, and only when somebody writes a condition about it. */
const known = new Map<string, { time: number; values: Offer[] | null }>();
function valuesOf(t: TableTab, column: string): Offer[] {
  const id = `${t.db}\n${t.table}\n${column}`, had = known.get(id);
  if (had && Date.now() - had.time < 60_000) return had.values ?? [];
  const g = t.grid, i = g.columns.indexOf(column), question = commonValues(t.db, t.table, column), l = languageOf(t.db), kind = g.kinds[i] ?? "";
  if (!question) return [];
  const offer = (v: string, n: number): Offer => ({ name: v, text: l.value(v, kind), what: `${n.toLocaleString("en")} ×` });
  // Production and large tables aren't searched through for this. The rows that are here know enough.
  if (db(t.db)?.treated_as_production !== false || (tableOf(t.db, t.table)?.about_rows ?? Infinity) > 200_000) {
    const seen = new Map<string, number>();
    for (const r of g.rows) { const v = r[i]; if (v != null && v.length < 120) seen.set(v, (seen.get(v) ?? 0) + 1); }
    return [...seen].sort((a, b) => b[1] - a[1]).slice(0, 30).map(([v]) => ({ ...offer(v, 0), what: undefined }));
  }
  known.set(id, { time: Date.now(), values: had?.values ?? null });
  void ask<Rows>("ask", { database: t.db, question }).then((r) => {
    const n = r.columns.length - 1;
    known.set(id, { time: Date.now(), values: r.rows.filter((x) => x[0] != null && x[0]!.length < 120).map((x) => offer(x[0]!, Number(x[n]))) });
    draw();
  }).catch(() => { /* Then nothing is offered. */ });
  return [];
}

/** What could stand at a place of a filter, and where the word begins that it would replace. */
function offers(t: TableTab, text: string, at: number, table: Table | undefined): { from: number; all: Offer[] } {
  const kind = db(t.db)?.kind, l = languageOf(t.db), before = text.slice(0, at), columns = t.grid.columns.length ? t.grid.columns : (table?.columns.map((c) => c.name) ?? []);
  const kindOf = (c: string) => t.grid.kinds[columns.indexOf(c)] || table?.columns.find((x) => x.name === c)?.kind || "";
  const fits = (all: Offer[], typed: string) => all.filter((o) => o.name.toLowerCase().includes(typed.toLowerCase()) && (o.text ?? o.name) !== typed).sort((a, b) => Number(b.name.toLowerCase().startsWith(typed.toLowerCase())) - Number(a.name.toLowerCase().startsWith(typed.toLowerCase()))).slice(0, 10);
  const names = (): Offer[] => columns.map((c) => ({ name: c, text: l.name(c), what: `${kindOf(c)}${t.grid.key.includes(c) ? ", key" : ""}` }));
  if (kind === "redis") return { from: at, all: [] };
  if (kind === "mongodb") {
    const field = before.match(/["']?([\w$.]+)["']?\s*:\s*(["']?)([^"',{}[\]]*)$/);
    if (field && columns.includes(field[1]!)) return { from: at - field[2]!.length - field[3]!.length, all: fits(valuesOf(t, field[1]!), field[3]!) };
    const word = before.match(/(^|[{,[]\s*)(["']?[\w$.]*)$/);
    if (!word) return { from: at, all: [] };
    const typed = word[2]!.replace(/^["']/, ""), all = [...names().map((n) => ({ ...n, text: `${n.text}: ` })), ...l.words.map((w) => ({ name: w, text: `${w}: ` }))];
    return { from: at - word[2]!.length, all: fits(typed.startsWith("$") ? all.filter((o) => o.name.startsWith("$")) : all, typed) };
  }
  // A value: after a column and a sign.
  const value = before.match(/([\w$]+|"[^"]+"|`[^`]+`)\s*(?:=|<>|!=|>=|<=|>|<|\bin\s*\((?:[^()]*,)?)\s*(?:'((?:[^']|'')*)|([^\s'(),]*))$/i);
  const column = value && columns.find((c) => c === value[1]!.replace(/^["`]|["`]$/g, "") || l.name(c) === value[1]);
  if (value && column) {
    const inside = value[2] !== undefined, typed = value[2] ?? value[3]!;
    return { from: at - typed.length - Number(inside), all: fits(valuesOf(t, column), typed.replace(/''/g, "'")) };
  }
  const typed = before.match(/[\w$"`]*$/)![0], rest = before.slice(0, at - typed.length).trimEnd();
  if ((rest.match(/'/g)?.length ?? 0) % 2) return { from: at, all: [] };
  const last = rest.match(/[\w$]+$|"[^"]+"$|`[^`]+`$|\S$/)?.[0] ?? "";
  // After a column, the signs. After a whole condition, how it goes on. Everywhere else, the columns.
  if (columns.some((c) => c === last || l.name(c) === last)) return { from: at - typed.length, all: fits(["= ", "<> ", "> ", "< ", "is null", "is not null", "in (", "like '%", "between "].map((name) => ({ name: name.trim(), text: name })), typed) };
  if (rest && !/(^|\s|\()(and|or|not|where|between|in|like|ilike)$|[(,=<>+*/%-]$/i.test(rest)) return { from: at - typed.length, all: fits([{ name: "and", text: "and " }, { name: "or", text: "or " }], typed) };
  return { from: at - typed.length, all: fits(names(), typed.replace(/^["`]/, "")) };
}

/** A condition that would work here, made of what is on the screen. */
function example(t: TableTab): string {
  const g = t.grid, l = languageOf(t.db), row = g.rows[0];
  if (!row) return l.hint;
  if (db(t.db)?.kind === "redis") return (row[0] ?? "").includes(":") ? `${row[0]!.split(":")[0]}:*` : l.hint;
  const fits = (i: number) => row[i] != null && row[i]!.length < 24 && !g.key.includes(g.columns[i]!) && !/json|object|array|binary|bytea|blob/i.test(g.kinds[i] ?? "");
  const all = g.columns.map((_, i) => i).filter(fits), i = all.find((x) => kindOfColumn(g.kinds[x]) === "text") ?? all[0];
  return i === undefined ? l.hint : l.is(g.columns[i]!, row[i]!, g.kinds[i] ?? "");
}

export function FilterBar({ t }: { t: TableTab }) {
  const g = t.grid, box = useRef<HTMLInputElement>(null), find = useRef<HTMLInputElement>(null), table = tableOf(t.db, t.table);
  const [open, setOpen] = useState<Offers | null>(null);
  // At once, or the first letters go elsewhere.
  useLayoutEffect(() => {
    if (t.finding === "where") { box.current?.focus(); const n = g.where.length; box.current?.setSelectionRange(n, n); setTimeout(() => suggest(false), 0); }
    if (t.finding === "find") { find.current?.focus(); find.current?.select(); }
  }, [t.finding]);
  const used = look.filters?.[`${t.db}\n${t.table}`] ?? [];
  const suggest = (always: boolean) => {
    const b = box.current;
    if (!b || document.activeElement !== b) return;
    const o = offers(t, b.value, b.selectionStart ?? 0, table);
    // Even with nothing to offer yet: values come a moment later.
    setOpen(always || b.value.length > 0 ? { ...o, at: -1 } : null);
  };
  const take = (o: Offer) => {
    const b = box.current!, text = o.text ?? o.name;
    b.setRangeText(text, open!.from, b.selectionStart ?? 0, "end");
    g.where = b.value;
    b.focus();
    draw();
    setTimeout(() => suggest(false), 0);
  };
  const now = open && box.current && document.activeElement === box.current ? { ...open, ...offers(t, box.current.value, box.current.selectionStart ?? 0, table) } : null;
  const go = () => { setOpen(null); box.current?.blur(); state.focus = "middle"; void apply(t, { filter: g.where }); };
  const key = (e: KeyboardEvent) => {
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (e.ctrlKey && e.key === " ") suggest(true);
    else if (step && now?.all.length) setOpen({ ...now, at: (now.at + step + now.all.length + (now.at < 0 && step < 0 ? 1 : 0)) % now.all.length });
    else if (e.key === "ArrowDown" && used.length) openMenuAt(box.current, used.map((f) => ({ name: f, run: () => void apply(t, { filter: f }) })), true);
    else if (e.key === "Tab" && now?.all.length && !e.shiftKey) take(now.all[Math.max(0, now.at)]!);
    else if (e.key === "Enter") { if (now && now.at >= 0) take(now.all[now.at]!); else go(); }
    else if (e.key === "Escape" && now?.all.length) setOpen(null);
    else if (e.key === "Escape") { g.where = g.filter; t.finding = false; box.current?.blur(); state.focus = "middle"; draw(); }
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const bad = !!g.why && !!g.filter, waits = g.where.trim() !== g.filter;
  const name = db(t.db)?.kind === "redis" ? "Pattern for keys" : "Filter";
  return (
    <>
      <div class={`where${g.filter ? " on" : ""}${bad ? " bad" : ""}`} onContextMenu={menuOn(() => filterMenu(t, used))}>
        <Icon name="filter" />
        <input ref={box} spellcheck={false} autocomplete="off" aria-label={`${name}, in the language of the database`} placeholder={`${name}, such as ${example(t)}`} value={g.where}
          onFocus={() => { state.focus = "middle"; if (t.finding !== "where") { t.finding = "where"; draw(); } }} onBlur={() => { setOpen(null); if (!state.menu && t.finding === "where") { t.finding = false; draw(); } }}
          onInput={(e) => { g.where = e.currentTarget.value; suggest(false); draw(); }} onClick={() => suggest(false)} onKeyDown={key} />
        {waits && <button class="only go" title="Use this filter (Enter)" aria-label="Use this filter" onMouseDown={(e) => { e.preventDefault(); go(); }}><Icon name="run" /></button>}
        {(g.where || g.filter) && <button class="only" title="Show all rows again" aria-label="Clear the filter" onMouseDown={(e) => { e.preventDefault(); g.where = ""; if (g.filter) go(); else draw(); }}><Icon name="close" /></button>}
        {used.length > 0 && <button class="only" title="Filters that you used here" aria-label="Earlier filters" onMouseDown={(e) => { e.preventDefault(); openMenuAt(e.currentTarget, used.map((f) => ({ name: f, checked: f === g.filter, run: () => void apply(t, { filter: f }) }))); }}><Icon name="clock" /></button>}
        {now && now.all.length > 0 && (
          <div class="offer" role="listbox" style={{ left: `${Math.min((box.current?.offsetLeft ?? 0) + now.from * 7.3 - (box.current?.scrollLeft ?? 0), Math.max(0, (box.current?.clientWidth ?? 300) - 220))}px` }}>
            {now.all.map((o, i) => <div role="option" aria-selected={i === now.at} class={i === now.at ? "sel" : ""} key={o.name} onMouseDown={(e) => { e.preventDefault(); take(o); }}><b>{o.name}</b><span class="quiet">{o.what}</span></div>)}
            <p class="faint">Tab takes the first, Enter filters</p>
          </div>
        )}
      </div>
      <div class={`where text${g.find ? " on" : ""}`} onContextMenu={menuOn(() => [!!g.find && { name: "Show all rows again", icon: "close", run: () => void apply(t, { find: "" }) }])}>
        <Icon name="search" />
        <input ref={find} spellcheck={false} autocomplete="off" aria-label="Show only rows that hold this text" placeholder="Text in any column" value={g.typed} onFocus={() => { state.focus = "middle"; if (t.finding !== "find") { t.finding = "find"; draw(); } }} onBlur={() => { if (!state.menu && t.finding === "find") { t.finding = false; draw(); } }}
          onInput={(e) => { g.typed = e.currentTarget.value; draw(); }}
          onKeyDown={(e) => { if (e.key !== "Enter" && e.key !== "Escape") return; e.preventDefault(); e.stopPropagation(); find.current?.blur(); state.focus = "middle"; if (e.key === "Escape") { g.typed = g.find; t.finding = false; draw(); } else void apply(t, { find: g.typed }); }} />
        {(g.typed || g.find) && <button class="only" title="Clear" aria-label="Clear the text" onMouseDown={(e) => { e.preventDefault(); g.typed = ""; if (g.find) void apply(t, { find: "" }); else draw(); }}><Icon name="close" /></button>}
      </div>
    </>
  );
}

/** Where the user is in a table, or how much is selected, with the sum of the numbers in it. */
export function Standing() {
  const h = grid();
  if (!h || !h.g.rows.length) return null;
  const { g, s, t } = h, n = (x: number, digits = 0) => x.toLocaleString("en", { maximumFractionDigits: digits }), about = t ? tableOf(t.db, t.table)?.about_rows : null;
  if (several(g)) {
    const r = range(g, s), rows = r.bottom - r.top + 1, values: number[] = [];
    let digits = 0;
    for (let i = r.top; i <= r.bottom; i++) for (const c of r.columns) {
      const v = g.rows[i]?.[c];
      // The numbers of a key say nothing when they are added up.
      if (v == null || kindOfColumn(g.kinds[c]) !== "number" || g.key.includes(g.columns[c]!) || !/^-?\d+(\.\d+)?$/.test(v)) continue;
      values.push(Number(v)); digits = Math.max(digits, v.split(".")[1]?.length ?? 0);
    }
    const sum = values.reduce((a, b) => a + b, 0);
    return <>{n(rows)} row{rows === 1 ? "" : "s"}{!r.whole && ` × ${r.columns.length} column${r.columns.length === 1 ? "" : "s"}`}{values.length > 1 && Math.abs(sum) < Number.MAX_SAFE_INTEGER && <> · sum <b>{n(sum, digits)}</b> · average <b>{n(sum / values.length, digits + 2)}</b></>}</>;
  }
  const all = !g.before && !g.after && !g.skipped ? ` of ${n(g.rows.length)}` : g.count !== null ? ` of ${n(g.count)}` : about != null && !g.filter && !g.find ? ` of about ${n(about)}` : "";
  const fromEnd = g.tail + g.rows.length - g.row;
  return <>{g.sort && <>Sorted by <b>{g.sort}</b> {g.down ? "↓" : "↑"} · </>}{!g.fromEnd ? `Row ${n(g.skipped + g.row + 1)}${all}` : fromEnd === 1 ? `Last row${all}` : `Row ${n(fromEnd)} from the end${all}`}</>;
}

/** How many rows there are. Without a filter, the database only knows about how many, until somebody asks. */
export function Number_({ t }: { t: TableTab }) {
  const g = t.grid, about = tableOf(t.db, t.table)?.about_rows, n = (x: number) => x.toLocaleString("en"), rows = (x: number) => `${n(x)} row${x === 1 ? "" : "s"}`;
  if (g.busy && !g.rows.length) return <span class="quiet">Loading…</span>;
  // The rows on the screen don't belong to a filter that failed.
  if (g.why && g.filter) return null;
  if (g.counting) return <span class="quiet">Counting…</span>;
  const all = !g.before && !g.after && !g.skipped ? g.rows.length : g.count;
  if (all !== null) return <span class="quiet">{rows(all)}</span>;
  return <button class="link quiet" title="Count them exactly" onClick={() => void count(t)}>{about != null && !g.find && !g.filter ? `About ${n(about)} rows` : "Many rows"}</button>;
}
