// Cells and rows that the user has selected, and how they leave the page.
import type { Value } from "./api";
import { cellOf } from "./edit";
import { ask, type Rows } from "./api";
import { languageOf } from "./lang";
import { columnsLook } from "./look";
import { draw, tell, type GridState } from "./state";

/** Where a grid gets its rows from. An answer to a question has no table. */
export interface Source { db: string; table: string | null }
export const lookId = (s: Source) => (s.table === null ? null : `${s.db}\n${s.table}`);

/** The columns that are shown, in the order of the user, as their places in the data. Those that are held in place stand first. */
export function shown(g: GridState, s: Source): number[] {
  const l = lookId(s) ? columnsLook(lookId(s)!) : g.own;
  const hidden = new Set(l.hidden), order = l.order ?? [], at = (c: string) => { const i = order.indexOf(c); return i < 0 ? order.length + g.columns.indexOf(c) : i; };
  const held = heldIn(g, s);
  return g.columns.map((c, i) => ({ c, i })).filter((x) => !hidden.has(x.c)).sort((a, b) => Number(held.has(b.c)) - Number(held.has(a.c)) || at(a.c) - at(b.c)).map((x) => x.i);
}
/** Columns that stay while the others scroll: those that the user has chosen, or else the key if it stands in front. */
export function heldIn(g: GridState, s: Source): Set<string> {
  const l = lookId(s) ? columnsLook(lookId(s)!) : g.own;
  return new Set(l.pinned ?? (g.key.length && g.key.length <= 2 && g.key.every((k, i) => g.columns[i] === k) ? g.key : []));
}

export interface Range { top: number; bottom: number; columns: number[]; whole: boolean }
/** What is selected, or the cell under the cursor. */
export function range(g: GridState, s: Source): Range {
  const all = shown(g, s), from = g.from ?? { row: g.row, column: g.column };
  const a = all.indexOf(from.column), b = all.indexOf(g.column);
  return { top: Math.min(from.row, g.row), bottom: Math.max(from.row, g.row), columns: g.whole ? all : all.slice(Math.max(0, Math.min(a, b)), Math.max(a, b) + 1), whole: g.whole };
}
export const several = (g: GridState) => g.whole || (!!g.from && (g.from.row !== g.row || g.from.column !== g.column));
export function selectAll(g: GridState) {
  g.from = { row: 0, column: g.column }; g.row = Math.max(0, g.rows.length - 1); g.whole = true;
  draw();
}
export function unselect(g: GridState) { g.from = null; g.whole = false; }

export type Form = "text" | "csv" | "json" | "markdown" | "sql";
const quotedCsv = (v: Value, by: string) => (v === null ? "" : v.includes(by) || /["\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
/** A value as JSON. Numbers and documents stay what they are, as long as nothing is rounded. */
function asJson(v: Value, kind: string): string {
  if (v === null) return "null";
  if (/^bool/.test(kind) && /^(t|f|true|false)$/.test(v)) return String(v.startsWith("t"));
  if (/^-?(0|[1-9]\d*)(\.\d+)?$/.test(v) && /int|numeric|decimal|real|double|float|long|number/i.test(kind) && String(Number(v)) === v) return v;
  if (/json|object|array|document/i.test(kind) && /^[{["]/.test(v)) { try { JSON.parse(v); return v; } catch { /* Then it is a text. */ } }
  return JSON.stringify(v);
}
export function written(form: Form, columns: string[], kinds: string[], rows: Value[][], s: Source): string {
  if (form === "text") return rows.map((r) => r.map((v) => (rows.length === 1 && r.length === 1 ? v ?? "" : quotedCsv(v, "\t"))).join("\t")).join("\n");
  if (form === "csv") return [columns, ...rows].map((r) => r.map((v) => quotedCsv(v, ",")).join(",")).join("\r\n") + "\r\n";
  if (form === "json") return `[\n${rows.map((r) => `  {${r.map((v, i) => `${JSON.stringify(columns[i])}: ${asJson(v, kinds[i] ?? "")}`).join(", ")}}`).join(",\n")}\n]\n`;
  if (form === "markdown") {
    const cell = (v: Value) => (v ?? "").replace(/\|/g, "\\|").replace(/\r?\n/g, "<br>");
    return [columns.map(cell), columns.map((_, i) => (/int|numeric|decimal|real|double|float|long/i.test(kinds[i] ?? "") ? "---:" : "---")), ...rows.map((r) => r.map(cell))].map((r) => `| ${r.join(" | ")} |`).join("\n") + "\n";
  }
  const l = languageOf(s.db), into = (s.table ?? "answer").split(".").map((p) => l.name(p)).join(".");
  return rows.map((r) => `insert into ${into} (${columns.map((c) => l.name(c)).join(", ")}) values (${r.map((v, i) => (v === null ? "null" : l.value(v, kinds[i] ?? ""))).join(", ")});`).join("\n") + "\n";
}
export function chosen(g: GridState, s: Source, form: Form): { text: string; what: string } {
  const r = range(g, s), rows = g.rows.slice(r.top, r.bottom + 1).map((row) => r.columns.map((i) => cellOf(g, row, i)));
  const text = written(form, r.columns.map((i) => g.columns[i]!), r.columns.map((i) => g.kinds[i] ?? ""), rows, s);
  const n = rows.length, many = (x: number, one: string) => `${x.toLocaleString("en")} ${one}${x === 1 ? "" : "s"}`;
  return { text, what: r.whole ? many(n, "row") : n * r.columns.length === 1 ? "One value" : `${many(n * r.columns.length, "value")}` };
}
export async function copyText(text: string, what: string) {
  try { await navigator.clipboard.writeText(text); } catch {
    // Some places keep the clipboard to themselves. The old way still works there.
    const box = document.createElement("textarea");
    box.value = text; box.style.cssText = "position:fixed;opacity:0";
    document.body.append(box); box.select();
    const done = document.execCommand("copy");
    box.remove();
    if (!done) return tell("This place doesn't let the page copy");
  }
  tell(`${what} copied`);
}
export const copy = (g: GridState, s: Source, form: Form) => { const c = chosen(g, s, form); void copyText(c.text, c.what); };

const MOST = 100_000;
/** Saves every row that the filter shows, not only those that are on the page. */
export async function save(g: GridState, s: Source, form: "csv" | "json") {
  const all = shown(g, s), columns = all.map((i) => g.columns[i]!), kinds = all.map((i) => g.kinds[i] ?? "");
  let rows = g.rows.map((r) => all.map((i) => r[i] ?? null)), more = false;
  if (s.table !== null) {
    rows = [];
    let after: string[] = [];
    for (;;) {
      const r: Rows = await ask<Rows>("rows", { database: s.db, table: s.table, sort: g.sort, down: g.down, find: g.find, filter: g.filter, after, limit: 1000 });
      const place = columns.map((c) => r.columns.indexOf(c));
      rows.push(...r.rows.map((x) => place.map((i) => (i < 0 ? null : x[i] ?? null))));
      const last = r.rows[r.rows.length - 1];
      more = r.more && rows.length >= MOST;
      if (!r.more || !last || more) break;
      after = g.sort ? [String(rows.length)] : g.key.length ? g.key.map((k) => last[r.columns.indexOf(k)] ?? "") : [last[last.length - 1] ?? ""];
      tell(`Saving… ${rows.length.toLocaleString("en")} rows so far`);
    }
  }
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([written(form, columns, kinds, rows, s)], { type: form === "csv" ? "text/csv" : "application/json" }));
  link.download = `${(s.table ?? "answer").replace(/[^\w.-]+/g, "_")}.${form}`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
  tell(`${rows.length.toLocaleString("en")} rows saved as ${link.download}${more ? `. There are more, and a file holds ${MOST.toLocaleString("en")} at most` : ""}`);
}
