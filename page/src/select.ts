// Cells and rows that the user has selected, and how they leave the page.
import type { Value } from "./api";
import { cellOf, tableOf } from "./edit";
import { ask, type Rows } from "./api";
import { languageOf, tableName } from "./lang";
import { columnsLook } from "./look";
import { db, draw, tell, type GridState } from "./state";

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
/** The cursor never stands in a column that isn't shown. Otherwise a key would change what nobody sees. */
export function within(g: GridState, s: Source) {
  const all = shown(g, s);
  if (all.length && !all.includes(g.column)) { g.column = all[0]!; g.typing = null; }
}
export function unselect(g: GridState) { g.from = null; g.whole = false; }

export type Form = "text" | "csv" | "json" | "markdown" | "sql";
const quotedCsv = (v: Value, by: string) => (v === null ? "" : v.includes(by) || /["\r\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v);
/** A value as people mean it. Only SQLite's tables have marks that say which type a single value has. */
const unmarked = (v: Value, kind: string, s: Source): Value => (v !== null && s.table !== null && kind === "sqlite" ? v.replace(/^\\[irt]/, "") : v);
/** A value as JSON. A number stays one as long as whoever reads it doesn't round it. */
function asJson(v: Value, kind: string, of: string, s: Source): string {
  if (v === null) return "null";
  const exact = (t: string) => /^-?(0|[1-9]\d*)(\.\d+)?([eE][+-]?\d+)?$/.test(t) && t.replace(/[eE].*$/, "").replace(/[-.]/g, "").replace(/^0+/, "").length <= 15;
  // A document's value says by itself what it is.
  if (of === "mongodb") return /^(true|false|null)$/.test(v) || exact(v) || (/^[{["]/.test(v) && isJson(v)) ? v : JSON.stringify(v);
  if (s.table !== null && of === "sqlite" && v.startsWith("\\t")) return JSON.stringify(v.slice(2));
  const t = unmarked(v, of, s)!;
  if (/^bool/.test(kind) && /^(t|f|true|false)$/.test(t)) return String(t.startsWith("t"));
  // In SQLite, a column without a type holds numbers and texts, and a text that looks like a number has its mark.
  if (exact(t) && (/^((small|big|medium|tiny)?int|serial|numeric|decimal|real|double|float|number)/i.test(kind) || (of === "sqlite" && s.table !== null && !/char|clob|text/i.test(kind)))) return t;
  if (/json/i.test(kind) && /^[{["]/.test(t) && isJson(t)) return t;
  return JSON.stringify(t);
}
function isJson(t: string): boolean { try { JSON.parse(t); return true; } catch { return false; } }
export function written(form: Form, columns: string[], kinds: string[], all: Value[][], s: Source): string {
  const of = db(s.db)?.kind ?? "", rows = form === "sql" || form === "json" ? all : all.map((r) => r.map((v) => unmarked(v, of, s)));
  if (form === "text") return rows.map((r) => r.map((v) => (rows.length === 1 && r.length === 1 ? v ?? "" : quotedCsv(v, "\t"))).join("\t")).join("\n");
  if (form === "csv") return [columns, ...rows].map((r) => r.map((v) => quotedCsv(v, ",")).join(",")).join("\r\n") + "\r\n";
  if (form === "json") {
    // A field that a document doesn't have isn't the same as one that is null.
    const one = (r: Value[]) => r.flatMap((v, i) => (v === null && of === "mongodb" ? [] : [`${JSON.stringify(columns[i])}: ${asJson(v, kinds[i] ?? "", of, s)}`])).join(", ");
    return `[\n${rows.map((r) => `  {${one(r)}}`).join(",\n")}\n]\n`;
  }
  if (form === "markdown") {
    const cell = (v: Value) => (v ?? "").replace(/\|/g, "\\|").replace(/\r?\n/g, "<br>");
    return [columns.map(cell), columns.map((_, i) => (/int|numeric|decimal|real|double|float|long/i.test(kinds[i] ?? "") ? "---:" : "---")), ...rows.map((r) => r.map(cell))].map((r) => `| ${r.join(" | ")} |`).join("\n") + "\n";
  }
  // What the database works out by itself, it doesn't take from anybody.
  const l = languageOf(s.db), into = s.table === null ? "answer" : tableName(s.db, s.table), made = new Set(s.table === null ? [] : tableOf(s.db, s.table)?.columns.filter((c) => c.generated).map((c) => c.name));
  const own = columns.map((_, i) => i).filter((i) => !made.has(columns[i]!));
  return rows.map((r) => `insert into ${into} (${own.map((i) => l.name(columns[i]!)).join(", ")}) values (${own.map((i) => (r[i] == null ? "null" : l.value(r[i]!, kinds[i] ?? ""))).join(", ")});`).join("\n") + "\n";
}
export function chosen(g: GridState, s: Source, form: Form): { text: string; what: string } {
  const r = range(g, s), rows = g.rows.slice(r.top, r.bottom + 1).map((row) => r.columns.map((i) => cellOf(g, row, i)));
  const text = written(form, r.columns.map((i) => g.columns[i]!), r.columns.map((i) => g.kinds[i] ?? ""), rows, s);
  const n = rows.length, many = (x: number, one: string) => `${x.toLocaleString("en")} ${one}${x === 1 ? "" : "s"}`;
  return { text, what: r.whole ? many(n, "row") : n * r.columns.length === 1 ? "One value" : `${many(n * r.columns.length, "value")}` };
}
export async function copyText(text: string, what: string) {
  try { await navigator.clipboard.writeText(text); } catch {
    // Some places keep the clipboard to themselves. The old way still works there. It needs the keys for a moment, and the answer that it is
    // needed can come late. By then somebody may type somewhere else, so they get them back, with the cursor where it was.
    const at = document.activeElement, field = at instanceof HTMLInputElement || at instanceof HTMLTextAreaElement ? at : null, from = field?.selectionStart, to = field?.selectionEnd;
    const box = document.createElement("textarea");
    box.value = text; box.style.cssText = "position:fixed;opacity:0";
    document.body.append(box); box.select();
    const done = document.execCommand("copy");
    box.remove();
    if (at instanceof HTMLElement && at !== document.body) at.focus({ preventScroll: true });
    if (field && from != null) field.setSelectionRange(from, to ?? from);
    if (!done) return tell("This place doesn't let the page copy");
  }
  tell(`${what} copied`);
}
export const copy = (g: GridState, s: Source, form: Form) => { const c = chosen(g, s, form); void copyText(c.text, c.what); };

const MOST = 100_000;
/** Saves every row that the filter shows, not only those that are on the page. */
export async function save(g: GridState, s: Source, form: "csv" | "json") {
  try { await saveAll(g, s, form); } catch (e) { tell(`It isn't saved. ${e instanceof Error ? e.message : String(e)}`, { bad: true }); }
}
async function saveAll(g: GridState, s: Source, form: "csv" | "json") {
  // What is saved is what was on the screen when it began, whatever happens to the table meanwhile.
  const { sort, down, find, filter } = g, hidden = new Set(g.columns.filter((_, i) => !shown(g, s).includes(i)));
  const columns = shown(g, s).map((i) => g.columns[i]!), kinds = shown(g, s).map((i) => g.kinds[i] ?? "");
  let rows: Value[][] = g.rows.map((r) => shown(g, s).map((i) => r[i] ?? null)), more = false, cut = false;
  if (s.table !== null) {
    rows = [];
    let after: string[] = [];
    for (;;) {
      const r: Rows = await ask<Rows>("rows", { database: s.db, table: s.table, sort, down, find, filter, after, limit: 1000 });
      // Later documents can have fields that no earlier one had.
      r.columns.forEach((c, i) => { if (!columns.includes(c) && !hidden.has(c)) { columns.push(c); kinds.push(r.kinds[i] ?? ""); } });
      const place = columns.map((c) => r.columns.indexOf(c));
      rows.push(...r.rows.map((x) => place.map((i) => (i < 0 ? null : x[i] ?? null))));
      cut ||= !!r.cut;
      const last = r.rows[r.rows.length - 1], key = r.key ?? [];
      more = r.more && rows.length >= MOST;
      if (!r.more || !last || more) break;
      after = sort ? [String(rows.length)] : key.length ? key.map((k) => last[r.columns.indexOf(k)] ?? "") : [last[last.length - 1] ?? ""];
      tell(`Saving… ${rows.length.toLocaleString("en")} rows so far`);
    }
    for (const r of rows) while (r.length < columns.length) r.push(null);
  }
  const link = document.createElement("a");
  link.href = URL.createObjectURL(new Blob([written(form, columns, kinds, rows, s)], { type: form === "csv" ? "text/csv" : "application/json" }));
  link.download = `${(s.table ?? "answer").replace(/[^\w.-]+/g, "_")}.${form}`;
  link.click();
  setTimeout(() => URL.revokeObjectURL(link.href), 10_000);
  tell(`${rows.length.toLocaleString("en")} rows saved as ${link.download}${more ? `. There are more, and a file holds ${MOST.toLocaleString("en")} at most` : ""}${cut ? ". Of very long values, only the beginning is in it" : ""}`, { bad: cut });
}
