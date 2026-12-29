// Brings the rows of a file into a table, or makes a table of it. The whole file is looked at first, and nothing is written before the user has
// seen what goes where.
import { useEffect } from "preact/hooks";
import { ask, type Value } from "./api";
import { mayChange } from "./edit";
import { back } from "./keys";
import { Key } from "./small";
import { catchUpWith, draw, openTable, openTab, state, tell, why } from "./state";

interface Look { table: string; form: string; rows: number; columns: string[]; first: Value[][]; statement: string | null; goes: (string | null)[]; why: string | null; too_large: boolean }
export interface Bringing { db: string; table: string; isNew: boolean; file: string; id: string; sent: number; size: number; leave: string[]; statement: string | null; look: Look | null; busy: boolean; why: string }

// A page that goes away can still say that nobody needs its copy any more.
addEventListener("pagehide", () => { const id = state.bringing?.id; if (id) void ask("drop-file", { file: id }, true).catch(() => {}); });

/** Lets the user choose a file. Without a table, a new one is made of it. */
export function chooseFile(name: string, table: string | null) {
  const f = document.createElement("input");
  f.type = "file"; f.accept = ".csv,.tsv,.txt,.json,.ndjson,.jsonl";
  f.addEventListener("change", () => { const one = f.files?.[0]; if (one) void bringIn(name, table, one); });
  f.click();
}
const PART = 600_000;
export async function bringIn(name: string, table: string | null, file: File) {
  if (!mayChange(name)) return tell(`${name} can't be changed here`, { bad: true });
  const b: Bringing = { db: name, table: table ?? file.name.replace(/\.[^.]*$/, "").toLowerCase().replace(/[^\p{L}\p{N}_]+/gu, "_").replace(/^_+|_+$/g, "") ?? "new", isNew: table === null, file: file.name, id: "", sent: 0, size: file.size, leave: [], statement: null, look: null, busy: true, why: "" };
  state.bringing = b; state.overlay = "bring"; draw();
  try {
    for (let at = 0; at === 0 || at < file.size; at += PART) {
      const bytes = new Uint8Array(await file.slice(at, at + PART).arrayBuffer());
      let text = "";
      for (let i = 0; i < bytes.length; i += 0x8000) text += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
      b.id = (await ask<{ file: string }>("part", { file: b.id || undefined, data: btoa(text) })).file;
      if (state.bringing !== b) return void ask("drop-file", { file: b.id });
      b.sent = Math.min(file.size, at + PART); draw();
    }
  } catch (e) { b.busy = false; b.why = why(e); return draw(); }
  b.busy = false;
  await lookAgain(b);
}
const wish = (b: Bringing) => ({ database: b.db, file: b.id, table: b.table, new: b.isNew, statement: b.statement ?? undefined, leave: b.leave });
async function lookAgain(b: Bringing) {
  if (!b.id) return;
  b.busy = true; draw();
  try { b.look = await ask<Look>("look-at-file", wish(b)); b.why = b.look.why ?? ""; if (b.isNew && b.statement === null) b.statement = b.look.statement; } catch (e) { b.why = why(e); }
  b.busy = false; draw();
}
async function write(b: Bringing) {
  if (b.busy || b.why || !b.look) return;
  b.busy = true; draw();
  try {
    const r = await ask<{ rows: number; left_out: number; table: string }>("bring", wish(b));
    b.id = ""; state.overlay = null; state.bringing = null;
    await catchUpWith(b.db, true);
    await openTable(b.db, r.table);
    tell(`${r.rows.toLocaleString("en")} rows are in ${r.table} now${r.left_out ? `. The database left ${r.left_out.toLocaleString("en")} out, as a trigger can do` : ""}`, { action: { name: "Show what changed", run: () => openTab({ kind: "overview", db: b.db }) } });
  } catch (e) { b.why = why(e); b.busy = false; draw(); }
}

export function Bring() {
  const b = state.bringing!, l = b.look;
  // The copy that the program has goes when this closes.
  useEffect(() => () => { if (b.id) void ask("drop-file", { file: b.id }).catch(() => {}); if (state.bringing === b) state.bringing = null; }, []);
  const change = (f: () => void) => { f(); b.why = ""; draw(); };
  return (
    <div class="shade"><div class="box wait dialog large" role="dialog" aria-label="Bring in a file"><form onSubmit={(e) => { e.preventDefault(); void write(b); }}>
      <h2>{b.file} into {b.isNew ? "a new table" : b.table} of {b.db}</h2>
      {!l && !b.why && <p class="quiet" role="status">{b.sent < b.size ? `Reading… ${Math.round((b.sent / b.size) * 100)}%` : "Looking at it…"}</p>}
      {l && <>
        <p>{l.rows.toLocaleString("en")} rows, {l.form}. {l.rows > l.first.length ? `The first ${l.first.length} of them:` : ""}</p>
        <div class="edits"><table class="plain"><thead><tr>{l.columns.map((c, i) => <th key={c}>{!b.isNew && <input type="checkbox" checked={!b.leave.includes(c)} aria-label={`Bring in ${c}`} onChange={() => { change(() => { b.leave = b.leave.includes(c) ? b.leave.filter((x) => x !== c) : [...b.leave, c]; }); void lookAgain(b); }} />} {c}{!b.isNew && l.goes[i] && l.goes[i] !== c && <span class="quiet"> → {l.goes[i]}</span>}</th>)}</tr></thead>
          <tbody>{l.first.slice(0, 8).map((r, i) => <tr key={i}>{r.map((v, k) => <td key={k} class={v === null ? "null" : b.leave.includes(l.columns[k]!) ? "faint" : ""}>{v === null ? "NULL" : v === "" ? <i class="faint">empty</i> : v.length > 60 ? `${v.slice(0, 60)}…` : v}</td>)}</tr>)}</tbody></table></div>
        {b.isNew && l.statement === null && <label class="line"><span>Name</span><input class="field" spellcheck={false} value={b.table} onInput={(e) => change(() => { b.table = e.currentTarget.value; })} /></label>}
        {b.isNew && b.statement !== null && <label class="block"><span class="quiet">The table is made with this. Change it if you want other types or another name:</span><textarea class="field code" spellcheck={false} rows={Math.min(14, b.statement.split("\n").length + 1)} value={b.statement} onInput={(e) => change(() => { b.statement = e.currentTarget.value; })} /></label>}
        <ul><li>{l.too_large ? `${b.table} is too large to be copied, so there is no way back with Rowcomb.` : "First takes a checkpoint, so this can be rolled back."}</li><li>All rows are written, or none if one of them doesn't fit.</li></ul>
      </>}
      {b.why && <p class="gone wrap" role="alert">{b.why}</p>}
      <button class="btn go" type="submit" disabled={b.busy || !l || !!b.why}><Key k="Enter" /> {b.busy && l ? "Writing…" : `Bring in ${l ? l.rows.toLocaleString("en") : ""} rows`}</button>
      {b.why && l && <button class="btn" type="button" disabled={b.busy} onClick={() => { b.why = ""; void lookAgain(b); }}>Look again</button>}
      <button class="btn" type="button" onClick={back}><Key k="Esc" /> Cancel</button>
    </form></div></div>
  );
}
