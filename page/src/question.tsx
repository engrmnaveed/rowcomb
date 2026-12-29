// Questions: an editor that knows the language, what was asked before, and the answer below it.
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { mayChange } from "./edit";
import { dragEdge, Grid } from "./grid";
import { Icon } from "./icons";
import { actions } from "./keys";
import { keep, look } from "./look";
import { columnsMenu, keyOfAction, saveMenu } from "./menus";
import { languageOf } from "./lang";
import { namesFor, type Named } from "./names";
import { meantPart, parts, statements } from "./parts";
import type { Source } from "./select";
import { PlanView } from "./plan";
import { documents, db, draw, keepTabs, showPlan, state, type Tab } from "./state";
import { Button, Tool } from "./small";

type Question = Extract<Tab, { kind: "question" }>;

/** What could be meant in front of the cursor. In MongoDB's language, collections stand after `db.`, and after one of them what can be asked. */
function offered(name: string, text: string, at: number, cursor: [number, number]): { from: number; names: Named[]; sure?: boolean } {
  const tables = state.tables[name], kind = db(name)?.kind ?? "";
  if (!Array.isArray(tables)) return { from: at, names: [] };
  if (!documents()) {
    // Only the statement that the cursor is in.
    const p = meantPart(text, kind, ...cursor), own = at >= p.from && at <= p.to ? p : { from: 0, to: text.length }, n = namesFor(tables, kind, text.slice(own.from, own.to), at - own.from, languageOf(name).name);
    return { ...n, from: n.from + own.from };
  }
  const from = at - (text.slice(0, at).match(/[\w$]*$/)?.[0].length ?? 0), typed = text.slice(from, at).toLowerCase(), words = new Set(text.toLowerCase().match(/[\w$]+/g));
  const front = text.slice(0, from).match(/([\w$]+)\.$/)?.[1]?.toLowerCase();
  const fields = tables.filter((t) => words.has(t.name.toLowerCase())).flatMap((t) => t.columns.map((c) => ({ name: c.name, what: `${c.kind}${t.key.includes(c.name) ? ", key" : ""}` })));
  const asks = ["find", "findOne", "aggregate", "countDocuments", "distinct", "getIndexes"].map((n) => ({ name: n, what: "question" })), names = tables.map((t) => ({ name: t.name, what: t.kind }));
  const seen = new Set<string>();
  return { from, names: (front ? (front === "db" ? names : asks) : [...fields, ...names]).filter((n) => n.name.toLowerCase().startsWith(typed) && n.name.toLowerCase() !== typed && !seen.has(n.name) && seen.add(n.name)).slice(0, 8) };
}

/** The text in colours, line by line, below the field in which it is typed. */
export function Painted({ text, kind, from, to }: { text: string; kind: string; from: number; to: number }) {
  // Colours would slow the typing down in a very long text.
  const all = text.length > 60_000 ? [{ from: 0, to: text.length, kind: "word" as const }] : parts(text, kind), many = statements(text, kind).length > 1;
  const lines: preact.ComponentChildren[][] = [[]], starts = [0];
  for (const p of all) {
    let at = p.from;
    for (const piece of text.slice(p.from, p.to).split("\n")) {
      if (at > p.from) { lines.push([]); starts.push(at); }
      if (piece) lines[lines.length - 1]!.push(p.kind === "space" || p.kind === "word" || p.kind === "sign" ? piece : <i class={p.kind}>{piece}</i>);
      at += piece.length + 1;
    }
  }
  return <>{lines.map((l, i) => { const end = starts[i + 1] ?? text.length + 1; return <div key={i} class={many && starts[i]! < to && end > from ? "meant" : ""}>{l}{"\u200b"}</div>; })}</>;
}

export function QuestionTab({ t }: { t: Question }) {
  const box = useRef<HTMLTextAreaElement>(null), ghost = useRef<HTMLPreElement>(null), paint = useRef<HTMLPreElement>(null);
  const [offer, setOffer] = useState<{ from: number; names: Named[]; at: number; x: number; y: number } | null>(null);
  // At once, or the first letters go elsewhere.
  useLayoutEffect(() => { if (state.focus === "middle" && !state.overlay) { box.current?.focus(); } }, [t.number, state.focus, state.overlay]);
  useLayoutEffect(() => { const b = box.current!; b.setSelectionRange(t.cursor[0], t.cursor[1]); }, [t.number]);
  const follow = () => { if (paint.current && box.current) paint.current.scrollTop = box.current.scrollTop; };
  useLayoutEffect(follow);
  // Moving the cursor changes which statement is meant. Browsers only tell that to the whole page.
  useEffect(() => {
    const moved = () => { const b = box.current; if (!b || document.activeElement !== b || (b.selectionStart === t.cursor[0] && b.selectionEnd === t.cursor[1])) return; t.cursor = [b.selectionStart, b.selectionEnd]; draw(); };
    document.addEventListener("selectionchange", moved);
    return () => document.removeEventListener("selectionchange", moved);
  }, [t.number]);
  const suggest = (always: boolean) => {
    const b = box.current!, n = offered(t.db, b.value, b.selectionStart, [b.selectionStart, b.selectionEnd]);
    // In a comment or in quotes, nobody means a table.
    const inside = parts(b.value.slice(0, b.selectionStart), db(t.db)?.kind ?? "").pop();
    if (inside && ["comment", "text", "name"].includes(inside.kind)) return setOffer(null);
    if (!n.names.length || (!always && b.selectionStart - n.from < (n.sure ? 1 : 2) && b.value[n.from - 1] !== ".")) return setOffer(null);
    // Where the cursor is on the screen: the same text in an element that can be measured.
    const g = ghost.current!;
    g.textContent = b.value.slice(0, n.from);
    const mark = document.createElement("span");
    mark.textContent = ".";
    g.append(mark);
    setOffer({ ...n, at: 0, x: Math.min(mark.offsetLeft, b.clientWidth - 240), y: mark.offsetTop + 20 - b.scrollTop });
  };
  const changed = () => { const b = box.current!; t.text = b.value; t.cursor = [b.selectionStart, b.selectionEnd]; keepTabs(); draw(); };
  const take = (n: Named) => {
    const b = box.current!, quoted = n.text ?? (/^[a-z_$][\w$]*$/i.test(n.name) ? n.name : `"${n.name.replace(/"/g, '""')}"`);
    b.setRangeText(quoted, offer!.from, b.selectionStart, "end");
    setOffer(null);
    changed();
  };
  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey && e.key === " ") { e.preventDefault(); e.stopPropagation(); return suggest(true); }
    if (!offer) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (step) setOffer({ ...offer, at: (offer.at + step + offer.names.length) % offer.names.length });
    else if ((e.key === "Enter" || e.key === "Tab") && !e.ctrlKey && !e.metaKey) take(offer.names[offer.at]!);
    else if (e.key === "Escape") setOffer(null);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const a = t.answer, s: Source = { db: t.db, table: null }, kind = db(t.db)?.kind ?? "", part = meantPart(t.text, kind, ...t.cursor), all = statements(t.text, kind).length;
  const own = (look.asked?.[t.db] ?? []).find((x) => x.name !== undefined && x.name === t.name);
  return (
    <>
      <div class="bar">
        <Button a="Run the Question" name={t.busy ? "Running…" : t.cursor[0] !== t.cursor[1] ? "Run what is selected" : all > 1 ? "Run this one" : "Run"} go />
        {kind !== "redis" && <button class="btn" disabled={!t.text.trim() || t.busy} title={`The steps in which the database answers it (${keyOfAction("Show How It Runs")})`} onClick={() => { state.focus = "middle"; void showPlan(); }}><Icon name="structure" /> How it runs</button>}
        <button class="btn" title={`Questions that you asked ${t.db} before (${keyOfAction("Earlier Questions")})`} onClick={() => actions.find((x) => x.name === "Earlier Questions")!.run()}><Icon name="clock" /> Earlier</button>
        <button class="btn" disabled={!t.text.trim() || own?.text === t.text} onClick={() => { if (t.name) keepQuestion(t, t.name); else actions.find((x) => x.name === "Keep This Question")!.run(); }}><Icon name="mark" /> {own ? (own.text === t.text ? "Kept" : "Keep the change") : "Keep…"}</button>
        <span class="quiet push">Asks <b>{t.db}</b>. It can only read. The database itself takes care of that.</span>
      </div>
      <div class="editor" style={{ height: `${look.editor ?? 220}px` }}>
        <pre ref={paint} class="paint" aria-hidden="true"><Painted text={t.text} kind={kind} {...part} /></pre>
        <textarea ref={box} spellcheck={false} autocomplete="off" aria-label={`A question to ${t.db}`} placeholder={{ mongodb: 'db.trees.find({kind: "Apple"})', redis: "GET …" }[kind] ?? "select …"} value={t.text} onKeyDown={key} onScroll={follow}
          onInput={() => { changed(); suggest(false); }} onBlur={() => setOffer(null)} onFocus={() => { state.focus = "middle"; }} />
        <pre ref={ghost} class="ghost" aria-hidden="true" />
        {offer && <div class="offer" role="listbox" style={{ left: `${offer.x}px`, top: `${offer.y}px` }}>{offer.names.map((n, i) => <div role="option" aria-selected={i === offer.at} class={i === offer.at ? "sel" : ""} key={n.name} onMouseDown={(e) => { e.preventDefault(); take(n); }}><b>{n.name}</b><span class="quiet">{n.what}</span></div>)}</div>}
      </div>
      <div class="seam" title="Drag to resize" onPointerDown={(e) => dragEdge(e, look.editor ?? 220, 1, (n) => { look.editor = Math.max(80, Math.min(innerHeight - 260, n)); }, true)} />
      {t.why && <p class="pad gone wrap" role="alert">{t.why}</p>}
      {t.plan && <PlanView t={t} p={t.plan} />}
      {t.why && mayChange(t.db) && <p class="pad quiet">Is it meant to change data? <Button a="Run It as a Change" name="Look at what it changes…" /></p>}
      {a && <div class="bar quiet answer"><span class="cut">{a.rows.length.toLocaleString("en")} row{a.rows.length === 1 ? "" : "s"}{t.more ? ", and there are more" : ""} in {t.milliseconds} ms{t.asked && t.asked !== t.text.trim() && <> <span class="faint">from</span> <code>{t.asked.replace(/\s+/g, " ").slice(0, 160)}</code></>}</span>
        <span class="tools"><Tool icon="columns" name="Columns" menu={() => columnsMenu(a, s, true)} /><Tool icon="save" name="Save the answer" menu={() => saveMenu(a, s)} /></span></div>}
      {a && <div class="split"><Grid t={null} g={a} s={s} key={`${t.number} ${a.columns.join()}`} /></div>}
    </>
  );
}

/** The part of a question that a key is about now. */
export function meantText(t: Question): string {
  // Browsers tell a moment later that the cursor has moved, and a key can be faster. So the field itself is asked.
  const b = document.querySelector<HTMLTextAreaElement>(".editor textarea");
  if (b && b.value === t.text) t.cursor = [b.selectionStart, b.selectionEnd];
  const p = meantPart(t.text, db(t.db)?.kind ?? "", ...t.cursor);
  return t.text.slice(p.from, p.to).trim();
}
const MOST = 100;
/** Remembers what was asked. What has a name stays, and of the others the last hundred. */
export function remember(name: string, text: string) {
  const all = ((look.asked ??= {})[name] ??= []), had = all.find((x) => x.text === text);
  look.asked[name] = [{ ...had, text, time: Date.now() / 1000 }, ...all.filter((x) => x !== had)];
  let n = 0;
  look.asked[name] = look.asked[name]!.filter((x) => x.name !== undefined || ++n <= MOST);
  keep();
}
export function keepQuestion(t: Question, name: string) {
  const all = ((look.asked ??= {})[t.db] ??= []);
  look.asked[t.db] = [{ text: t.text, time: Date.now() / 1000, name }, ...all.filter((x) => x.name !== name && (x.name !== undefined || x.text !== t.text))];
  t.name = name;
  keep(); keepTabs(); draw();
}
