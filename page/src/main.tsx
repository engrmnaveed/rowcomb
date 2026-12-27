import { render } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import type { Change, TableChanges, Value } from "./api";
import { Details, dragEdge, Grid, plain, widths } from "./grid";
import { canAdd, mayChange, openForm, pending, tableOf, writeForm } from "./edit";
import { FilterBar, Number_, Standing } from "./filter";
import { Icon, kindOfTable, type Name } from "./icons";
import { actions, back, compare, find, grid, named, show, usable, type Action } from "./keys";
import { Count, eventName, Label, Left, openItem } from "./left";
import { keepNow, look } from "./look";
import { menuKey, Menus, openMenu, openMenuAt } from "./menu";
import { columnsMenu, goneEntry, keyOfAction, saveMenu, tabMenu } from "./menus";
import { chosen, shown, unselect, type Source } from "./select";
import { activate, begin, changesOf, closeTabs, db, documents, draw, keepTabs, leftItems, onDraw, openTable, openTab, state, tab, tell, time, type Tab } from "./state";

const Key = ({ k }: { k: string }) => <kbd>{k}</kbd>;
function Button({ a, name, go }: { a: string; name?: string; go?: boolean }) {
  const action = actions.find((x) => x.name === a)!;
  return <button class={`btn${go ? " go" : ""}`} onClick={action.run}>{action.key && <Key k={keyOfAction(a)!} />} {name ?? action.name}</button>;
}

function StartTab() {
  const dbs = state.start?.databases ?? [];
  const open = dbs.filter((d) => !d.label);
  return (
    <div class="pane pad">
      <h1>{dbs.length ? `Rowcomb found ${dbs.length} database${dbs.length === 1 ? "" : "s"} in this project` : "Rowcomb found no database in this project"}</h1>
      <p class="quiet">Read from the project's own files. Nothing in the project was run.</p>
      {open.length > 0 && (
        <div class="box wait">
          <h2 class="honey">! {open.length === 1 ? "One database has no label" : `${open.length} databases have no label`}</h2>
          <p>{open[0]!.why}. Until you say what it is, <b>{open[0]!.name}</b> is treated as production.</p>
          <p class="quiet">You say so in your own terminal, because an agent can press buttons here too:</p>
          <pre class="words">rowcomb label {open[0]!.name} staging</pre>
        </div>
      )}
      <table class="plain">
        <thead><tr><th>Name</th><th>Label</th><th>Address</th><th class="only-wide">Found in</th></tr></thead>
        <tbody>
          {dbs.map((d) => (
            <tr key={d.name} title={d.why} onClick={() => { state.left = "databases"; state.shown = true; state.focus = "left"; state.cursor.databases = leftItems().findIndex((i) => i.kind === "db" && i.db === d.name); if (!state.open.has(d.name)) openItem({ kind: "db", db: d.name }); draw(); }}>
              <td><b>{d.name}</b></td><td><Label d={d} /></td><td class="quiet">{d.address}</td><td class="quiet only-wide">{d.found.slice(0, 2).map((f) => f.file).join(", ")}{d.found.length > 2 ? "…" : ""}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p class="quiet">To add another one, in your own terminal: <code>rowcomb connect {"<name> <address>"}</code>. With <code>--ssh {"<server>"}</code> it goes through your own ssh.</p>
      <p class="quiet keys"><Key k="↑ ↓" /> move <Key k="Enter" /> open <Key k="Ctrl+Shift+A" /> find any action</p>
    </div>
  );
}

const Tool = ({ icon, name, run, children }: { icon: Name; name: string; run: (e: MouseEvent) => void; children?: preact.ComponentChildren }) => <button class="tool-btn" title={name} aria-label={name} onClick={run}><Icon name={icon} />{children}</button>;

function TableTab({ t }: { t: Extract<Tab, { kind: "table" }> }) {
  const g = t.grid, c = changesOf(t.db, t.table), d = db(t.db), since = state.changes[t.db], s: Source = { db: t.db, table: t.table };
  const hidden = g.columns.length - shown(g, s).length, n = (x: number) => x.toLocaleString("en"), waits = pending(g).length;
  return (
    <>
      {d?.treated_as_production && <div class="bar alarm"><Icon name="warning" /> This is {d.label ?? "treated as production, because it has no label"}. You can look, and nothing here can change it.</div>}
      <div class="bar table-bar">
        <FilterBar t={t} />
        <Number_ t={t} />
        <span class="tools">
          {canAdd() && <Tool icon="plus" name={`Add a row (${keyOfAction("Add a Row")})`} run={openForm} />}
          <Tool icon="columns" name="Columns" run={(e) => openMenuAt(e.currentTarget as Element, columnsMenu(g, s, true))}>{hidden > 0 && <small>{hidden} hidden</small>}</Tool>
          <Tool icon="save" name="Save the rows" run={(e) => openMenuAt(e.currentTarget as Element, saveMenu(g, s))} />
          <Tool icon="refresh" name={`Refresh (${keyOfAction("Refresh")})`} run={() => actions.find((a) => a.name === "Refresh")!.run()} />
        </span>
      </div>
      {g.why && g.filter && <div class="bar bad" role="alert"><Icon name="warning" /> <span class="wrap">{g.why}</span></div>}
      {waits > 0 && <div class="bar waits"><b>{waits} row{waits === 1 ? "" : "s"} changed here and not written yet</b><span class="push"><Button a="Drop What Isn't Written" name="Drop" /><Button a="Write What You Changed" name="Look and write…" go /></span></div>}
      {c && (
        <div class="bar since">
          <span class="quiet">Since {typeof since === "object" ? time(since.since.taken) : "the checkpoint"}</span>
          <Count n={c.new} c={c.changed} g={c.gone} words /> {c.structure.length > 0 && <span class="honey" title={c.structure.join(", ")}>its structure</span>}
          {c.gone > 0 && !g.filter && !g.find && <label class="check"><input type="checkbox" checked={!look.noGone} onChange={() => goneEntry().run!()} /> show the {n(c.gone)} gone</label>}
          <span class="push"><button class="btn" onClick={compare}><Icon name="changes" /> Compare</button><Button a="Roll Back This Table" name="Roll back…" /></span>
        </div>
      )}
      <div class="split"><Grid t={t} g={g} s={s} key={`${t.db} ${t.table}`} />{t.details && <Details t={t} />}</div>
    </>
  );
}

function ChangesTab({ t }: { t: Extract<Tab, { kind: "changes" }> }) {
  const all = state.changes[t.db], c = changesOf(t.db, t.table);
  const pane = useRef<HTMLDivElement>(null);
  const [room, setRoom] = useState(0);
  useLayoutEffect(() => {
    const see = new ResizeObserver(() => setRoom(pane.current?.clientWidth ?? 0));
    if (pane.current) { see.observe(pane.current); setRoom(pane.current.clientWidth); }
    return () => see.disconnect();
  }, [t.table, typeof all]);
  useEffect(() => { pane.current?.querySelector(".cur")?.scrollIntoView({ block: "nearest" }); }, [t.row, t]);
  if (typeof all !== "object") return <p class="pad quiet">{all ?? "Comparing…"}</p>;
  if (!c) return <p class="pad quiet">Nothing has changed in {t.table} since {time(all.since.taken)}.</p>;
  t.row = Math.min(t.row, Math.max(0, c.rows.length - 1));
  // Side by side only if both sides fit, unless the user has said otherwise.
  const need = 2 * (26 + widths(c.columns, c.rows.flatMap((r) => [r.before, r.now].filter(Boolean) as Value[][])).reduce((a, b) => a + b, 0));
  const wide = t.wide ?? need <= room;
  t.shown = wide;
  const more = c.new + c.changed + c.gone - c.rows.length;
  return (
    <>
      <div class="bar">
        <span class="cnt">{c.new > 0 && <span class="n">+{c.new.toLocaleString("en")} new&nbsp; </span>}{c.changed > 0 && <span class="c">~{c.changed.toLocaleString("en")} changed&nbsp; </span>}{c.gone > 0 && <span class="g">−{c.gone.toLocaleString("en")} gone&nbsp; </span>}</span>
        <span class="push">{c.rows.length > 0 && <Button a="Mark as Reviewed" name="Reviewed" />}<Button a="Roll Back This Table" name="Roll back…" /></span>
      </div>
      {(c.structure.length > 0 || c.made || c.dropped || c.too_large) && (
        <div class="bar honey wrap">{[c.made && "This table is new", c.dropped && "This table is gone", c.unknown ? "It was too large to copy, so what changed in it isn't known, and it can't be rolled back" : c.too_large && "It was too large to copy, so only the numbers are known", ...c.structure].filter(Boolean).join(" · ")}</div>
      )}
      <div class="pane" ref={pane}>
        <Comparison c={c} at={t.row} wide={wide} since={time(all.since.taken)} pick={(i) => { t.row = i; state.focus = "middle"; draw(); }} />
        {more > 0 && !c.too_large && <p class="pad quiet">And {more.toLocaleString("en")} more. Rolling back the table includes them.</p>}
      </div>
    </>
  );
}

function Comparison({ c, at, wide, since, pick }: { c: TableChanges; at: number; wide: boolean; since: string; pick: (i: number) => void }) {
  const w = widths(c.columns, c.rows.flatMap((r) => [r.before, r.now].filter(Boolean) as Value[][]));
  const numbers = c.columns.map((_, i) => c.rows.every((r) => [r.before?.[i], r.now?.[i]].every((v) => v == null || /^-?\d+(\.\d+)?$/.test(v))));
  const differs = (r: Change, i: number) => !!r.before && !!r.now && r.before[i] !== r.now[i];
  const sign = (r: Change) => (!r.before ? "+" : !r.now ? "−" : "~"), kind = (r: Change) => (!r.before ? "new" : !r.now ? "gone" : "chg");
  const line = (r: Change, n: number, side: "before" | "now" | "both") => {
    const there = side === "both" ? true : r[side] !== null;
    const own = `row flow ${there ? kind(r) : "empty"}${n === at ? (state.focus === "middle" ? " cur" : " cur dim") : ""}${r.reviewed ? " seen" : ""}`;
    return (
      <div role="row" aria-selected={n === at} class={own} key={n} onMouseDown={() => pick(n)}>
        <div class="mark">{there ? sign(r) : ""}</div>
        {c.columns.map((name, i) => {
          const d = differs(r, i), one = side === "before" ? r.before?.[i] : side === "now" ? r.now?.[i] : (r.now ?? r.before)?.[i];
          return <div role="gridcell" class={`cell${i === 0 ? " first" : ""}${numbers[i] ? " num" : ""}${there && one == null ? " null" : ""}${d ? (side === "before" ? " was" : " now") : ""}`} style={{ width: `${(w[i] ?? 80) * (side === "both" && c.rows.some((r) => differs(r, i)) ? 1.8 : 1)}px` }} key={name}>{!there ? "" : side === "both" && d ? <><s>{plain(r.before![i])}</s> <b>{plain(one)}</b></> : plain(one)}</div>;
        })}
        {side !== "before" && <div class="cell seen">{r.reviewed ? "✓ reviewed" : ""}</div>}
      </div>
    );
  };
  const table = (side: "before" | "now" | "both", title: string) => (
    <div class="half" role="grid" aria-label={title}>
      <div class="bar quiet">{title}</div>
      <div class="row flow headline" role="row"><div class="mark" />{c.columns.map((name, i) => <div role="columnheader" class={`cell${i === 0 ? " first" : ""}${numbers[i] ? " num" : ""}`} style={{ width: `${(w[i] ?? 80) * (side === "both" && c.rows.some((r) => differs(r, i)) ? 1.8 : 1)}px` }} key={name}>{name}{c.key.includes(name) && <small> key</small>}</div>)}</div>
      {c.rows.map((r, n) => line(r, n, side))}
    </div>
  );
  if (!c.rows.length) return null;
  return wide ? <div class="halves">{table("before", `At the checkpoint, ${since}`)}{table("now", "Now")}</div> : table("both", `Before, at ${since}, and now`);
}

/** The names of tables and columns that fit what is being typed. */
function namesFor(name: string, text: string, at: number): { from: number; names: { name: string; what: string }[] } {
  const from = at - (text.slice(0, at).match(/[\w$]*$/)?.[0].length ?? 0), typed = text.slice(from, at).toLowerCase();
  const tables = state.tables[name];
  if (!Array.isArray(tables)) return { from, names: [] };
  const words = new Set(text.toLowerCase().match(/[\w$]+/g));
  // After `t.`, only the columns of the table that `t` stands for.
  const front = text.slice(0, from).match(/([\w$]+)\.$/)?.[1]?.toLowerCase();
  const meant = front && (text.toLowerCase().match(new RegExp(`(?:from|join|,)\\s+"?([\\w$.]+)"?\\s+(?:as\\s+)?${front.replace(/\$/g, "\\$")}\\b`))?.[1] ?? front);
  const used = tables.filter((t) => (meant ? t.name.toLowerCase() === meant : words.has(t.name.toLowerCase())));
  const columns = used.flatMap((t) => t.columns.map((c) => ({ name: c.name, what: `${c.kind}${t.key.includes(c.name) ? ", key" : ""}` })));
  // After `db.` stand the collections, and after one of them what can be asked.
  const asks = ["find", "findOne", "aggregate", "countDocuments", "distinct", "getIndexes"].map((n) => ({ name: n, what: "question" }));
  const names = tables.map((t) => ({ name: t.name, what: t.kind }));
  const all = documents() && front ? (front === "db" ? names : asks) : front ? columns : [...columns, ...names];
  const seen = new Set<string>();
  return { from, names: all.filter((n) => n.name.toLowerCase().startsWith(typed) && n.name.toLowerCase() !== typed && !seen.has(n.name) && seen.add(n.name)).slice(0, 8) };
}

function QuestionTab({ t }: { t: Extract<Tab, { kind: "question" }> }) {
  const box = useRef<HTMLTextAreaElement>(null), ghost = useRef<HTMLPreElement>(null);
  const [offer, setOffer] = useState<{ from: number; names: { name: string; what: string }[]; at: number; x: number; y: number } | null>(null);
  // At once, or the first letters go elsewhere.
  useLayoutEffect(() => { if (state.focus === "middle" && !state.overlay) box.current?.focus(); }, [t.number, state.focus, state.overlay]);
  const suggest = (always: boolean) => {
    const b = box.current!, n = namesFor(t.db, b.value, b.selectionStart);
    if (!n.names.length || (!always && b.selectionStart - n.from < 2 && b.value[n.from - 1] !== ".")) return setOffer(null);
    // Where the cursor is on the screen: the same text in an element that can be measured.
    const g = ghost.current!;
    g.textContent = b.value.slice(0, n.from);
    const mark = document.createElement("span");
    mark.textContent = ".";
    g.append(mark);
    setOffer({ ...n, at: 0, x: Math.min(mark.offsetLeft, b.clientWidth - 240), y: mark.offsetTop + 20 - b.scrollTop });
  };
  const take = (name: string) => {
    const b = box.current!, quoted = (documents() ? /^[a-z_$][\w$]*$/i : /^[a-z_][a-z0-9_$]*$/).test(name) ? name : `"${name.replace(/"/g, '""')}"`;
    b.setRangeText(quoted, offer!.from, b.selectionStart, "end");
    t.text = b.value;
    setOffer(null);
    draw();
  };
  const key = (e: KeyboardEvent) => {
    if (e.ctrlKey && e.key === " ") { e.preventDefault(); e.stopPropagation(); return suggest(true); }
    if (!offer) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (step) setOffer({ ...offer, at: (offer.at + step + offer.names.length) % offer.names.length });
    else if ((e.key === "Enter" || e.key === "Tab") && !e.ctrlKey && !e.metaKey) take(offer.names[offer.at]!.name);
    else if (e.key === "Escape") setOffer(null);
    else return;
    e.preventDefault();
    e.stopPropagation();
  };
  const a = t.answer, s: Source = { db: t.db, table: null };
  return (
    <>
      <div class="bar"><span class="quiet">Asks <b>{t.db}</b></span><Button a="Run the Question" name={t.busy ? "Running…" : "Run"} go /><span class="quiet push">It can only read. The database itself takes care of that.</span></div>
      <div class="editor" style={{ height: `${look.editor ?? 220}px` }}>
        <textarea ref={box} spellcheck={false} autocomplete="off" aria-label={`A question to ${t.db}`} placeholder={{ mongodb: 'db.trees.find({kind: "Apple"})', redis: "GET …" }[db(t.db)?.kind ?? ""] ?? "select …"} value={t.text} onKeyDown={key} onInput={(e) => { t.text = e.currentTarget.value; suggest(false); keepTabs(); }} onBlur={() => setOffer(null)} onFocus={() => { state.focus = "middle"; }} />
        <pre ref={ghost} class="ghost" aria-hidden="true" />
        {offer && <div class="offer" role="listbox" style={{ left: `${offer.x}px`, top: `${offer.y}px` }}>{offer.names.map((n, i) => <div role="option" aria-selected={i === offer.at} class={i === offer.at ? "sel" : ""} key={n.name} onMouseDown={(e) => { e.preventDefault(); take(n.name); }}><b>{n.name}</b><span class="quiet">{n.what}</span></div>)}</div>}
      </div>
      <div class="seam" title="Drag to resize" onPointerDown={(e) => dragEdge(e, look.editor ?? 220, 1, (n) => { look.editor = Math.max(80, Math.min(innerHeight - 260, n)); }, true)} />
      {t.why && <p class="pad gone wrap">{t.why}</p>}
      {t.why && mayChange(t.db) && <p class="pad quiet">Is it meant to change data? <Button a="Run It as a Change" name="Look at what it changes…" /></p>}
      {a && <div class="bar quiet">{a.rows.length.toLocaleString("en")} row{a.rows.length === 1 ? "" : "s"}{t.more ? ", and there are more" : ""} in {t.milliseconds} ms
        <span class="tools"><Tool icon="columns" name="Columns" run={(e) => openMenuAt(e.currentTarget as Element, columnsMenu(a, s, true))} /><Tool icon="save" name="Save the answer" run={(e) => openMenuAt(e.currentTarget as Element, saveMenu(a, s))} /></span></div>}
      {a && <div class="split"><Grid t={null} g={a} s={s} key={`${t.number} ${a.columns.join()}`} /></div>}
    </>
  );
}

function StructureTab({ t }: { t: Extract<Tab, { kind: "structure" }> }) {
  const all = state.tables[t.db], table = Array.isArray(all) ? all.find((x) => x.name === t.table) : undefined, c = changesOf(t.db, t.table);
  if (!table) return <p class="pad quiet">{typeof all === "string" ? all : "This table isn't there any more."}</p>;
  return (
    <div class="pane pad">
      <h1>{table.name}</h1>
      <p class="quiet">{table.kind === "keys" ? "All keys of this database" : `A ${table.kind}`}{table.about_rows != null && ` with about ${table.about_rows.toLocaleString("en")} ${table.kind === "keys" ? "keys" : "rows"}`}, {(table.bytes / 1e6).toFixed(1)} MB</p>
      {c && c.structure.length > 0 && <div class="box wait"><h2 class="honey">Since the checkpoint</h2><ul>{c.structure.map((s) => <li key={s}>{s}</li>)}</ul></div>}
      <table class="plain"><thead><tr><th>Column</th><th>Type</th><th></th><th>Default</th></tr></thead><tbody>
        {table.columns.map((c) => <tr key={c.name}><td><b>{c.name}</b>{table.key.includes(c.name) && <small class="honey"> key</small>}</td><td><code>{c.kind}</code></td><td class="quiet">{c.nullable ? "may be empty" : ""}{c.generated ? "worked out by the database" : ""}</td><td class="quiet"><code>{c.default}</code></td></tr>)}
      </tbody></table>
      {table.links.map((l) => <p key={l.columns.join()}>{l.columns.join(", ")} <span class="quiet">points to</span> <button class="link" onClick={() => openTab({ kind: "structure", db: t.db, table: l.to })}>{l.to}</button> <span class="quiet">({l.to_columns.join(", ")})</span></p>)}
      <p><Button a="Open the Table" /></p>
    </div>
  );
}

function EventTab({ t }: { t: Extract<Tab, { kind: "event" }> }) {
  const e = t.entry, stopped = e.what === "stopped";
  return (
    <div class="pane pad">
      <div class={`box${stopped ? " stop" : ""}`}>
        <h2>{stopped ? "A command was stopped before it ran" : eventName(e.what)[1]}</h2>
        {e.command && <pre class="words">{e.command}</pre>}
        <dl class="facts"><dt>When</dt><dd>{time(e.time)}</dd>{e.database && [<dt key="d">Database</dt>, <dd key="n">{e.database}</dd>]}<dt>Where</dt><dd>{e.folder}</dd>{e.more && [<dt key="w">What</dt>, <dd key="m">{e.more}</dd>]}</dl>
      </div>
      {stopped && <><h2>What you can do</h2><ul><li><b>Leave it.</b> Nothing ran, and nothing waits.</li><li><b>Run it yourself</b> in your own terminal. The guard watches agents, not you.</li><li><b>Is the label wrong?</b> You can loosen it in your own terminal, with <code>rowcomb label</code>.</li></ul><p class="quiet">Nothing on this page can let the command through, because an agent can press buttons here too.</p></>}
    </div>
  );
}

const nameOf = (t: Tab) => (t.kind === "start" ? "Start" : t.kind === "question" ? t.name ?? `Question ${t.number}` : t.kind === "event" ? eventName(t.entry.what)[1] : t.kind === "changes" ? `${t.table}: before and now` : t.kind === "structure" ? `${t.table}: structure` : t.table);
const signOf = (t: Tab): Name => (t.kind === "table" ? kindOfTable(tableOf(t.db, t.table)?.kind) : t.kind === "event" ? "record" : t.kind);
function Tabs() {
  const box = useRef<HTMLDivElement>(null), [land, setLand] = useState<number | null>(null);
  useLayoutEffect(() => { box.current?.querySelector(".on")?.scrollIntoView({ block: "nearest", inline: "nearest" }); }, [state.tab, state.tabs.length]);
  const many = (state.start?.databases.length ?? 0) > 1;
  const press = (e: PointerEvent, i: number) => {
    if (e.button === 1) { e.preventDefault(); return closeTabs([state.tabs[i]!]); }
    if (e.button !== 0 || (e.target as Element).closest(".only")) return;
    activate(i);
    const t = state.tabs[i]!, start = e.clientX;
    let at = -1;
    const move = (m: PointerEvent) => {
      if (at < 0 && Math.abs(m.clientX - start) < 8) return;
      const all = [...box.current!.children].map((x) => x.getBoundingClientRect());
      at = all.findIndex((r) => m.clientX < r.left + r.width / 2);
      if (at < 0) at = all.length;
      setLand(at);
    };
    const up = () => {
      removeEventListener("pointermove", move); removeEventListener("pointerup", up); setLand(null);
      if (at < 0) return;
      const rest = state.tabs.filter((x) => x !== t);
      rest.splice(at > i ? at - 1 : at, 0, t);
      state.tabs = rest; state.tab = rest.indexOf(t);
      keepTabs(); draw();
    };
    addEventListener("pointermove", move); addEventListener("pointerup", up);
  };
  return (
    <div class="tabs" role="tablist" ref={box} onWheel={(e) => { if (!e.deltaX) box.current!.scrollLeft += e.deltaY; }}>
      {state.tabs.map((t, i) => (
        <div role="tab" tabIndex={i === state.tab ? 0 : -1} aria-selected={i === state.tab} class={`${i === state.tab ? "on" : ""}${land === i ? " before" : ""}${land === state.tabs.length && i === land - 1 ? " after" : ""}`} key={`${t.kind} ${"db" in t ? t.db : ""} ${"table" in t ? t.table : ""} ${t.kind === "question" ? t.number : ""}`}
          title={"db" in t ? `${nameOf(t)} in ${t.db}` : nameOf(t)} onPointerDown={(e) => press(e, i)} onAuxClick={(e) => e.preventDefault()} onContextMenu={(e) => { e.preventDefault(); openMenu(e.clientX, e.clientY, tabMenu(i)); }}>
          <Icon name={signOf(t)} /><span>{nameOf(t)}</span>{many && "db" in t && <small>{t.db}</small>}{t.kind === "table" && pending(t.grid).length > 0 && <b class="honey" title="Not written yet">✎</b>}
          {t.kind !== "start" && <button class="only" tabIndex={-1} title={`Close (${keyOfAction("Close Tab")})`} aria-label={`Close ${nameOf(t)}`} onClick={() => closeTabs([t])}><Icon name="close" /></button>}
        </div>
      ))}
    </div>
  );
}
function Middle() {
  const t = tab();
  return (
    <section class="mid" aria-label={nameOf(t)}>
      <Tabs />
      {t.kind === "start" && <StartTab />}
      {t.kind === "table" && <TableTab t={t} />}
      {t.kind === "changes" && <ChangesTab t={t} />}
      {t.kind === "question" && <QuestionTab t={t} key={t.number} />}
      {t.kind === "structure" && <StructureTab t={t} />}
      {t.kind === "event" && <EventTab t={t} />}
    </section>
  );
}
function Toast() {
  const t = state.told;
  if (!t) return null;
  return (
    <div class={`toast${t.bad ? " bad" : ""}`} role="status" onMouseEnter={() => { t.until = Infinity; }} onMouseLeave={() => { t.until = Date.now() + 2500; setTimeout(() => { if (state.told === t) { state.told = null; draw(); } }, 2500); }}>
      <span class="wrap">{t.text}</span>{t.action && <button class="btn" onClick={() => { state.told = null; t.action!.run(); draw(); }}>{t.action.name}</button>}<button class="only" aria-label="Close this message" onClick={() => { state.told = null; draw(); }}><Icon name="close" /></button>
    </div>
  );
}

function matching(): Action[] {
  const typed = state.overlayText.toLowerCase().split(/\s+/).filter(Boolean);
  return usable().filter((a) => typed.every((w) => a.name.toLowerCase().includes(w)));
}
function Overlay() {
  const box = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => { box.current?.focus(); }, [state.overlay]);
  if (state.confirm) {
    const c = state.confirm;
    return (
      <div class="shade"><div class="box wait dialog" role="alertdialog" aria-label={c.title}>
        <h2>{c.title}</h2><ul>{c.points.map((p) => <li key={p}>{p}</li>)}</ul>
        {c.why && <p class="gone">{c.why}</p>}
        <button class="btn go" disabled={c.busy} onClick={() => void confirm()}><Key k="Enter" /> {c.busy ? (c.doing ?? "Rolling back…") : c.yes}</button><button class="btn" onClick={back}><Key k="Esc" /> Cancel</button>
      </div></div>
    );
  }
  if (state.form && !state.overlay) return <NewRow />;
  if (state.overlay === "production") {
    const [name, table] = state.overlayText.split("\n");
    return (
      <div class="shade"><div class="box stop dialog" role="alertdialog" aria-label="Production">
        <h2>■ {name} is treated as production</h2>
        <p>If an agent can see this page, it can read the rows that you look at here. That is so in the desktop apps of coding agents.</p>
        <button class="btn go" onClick={() => { state.overlay = null; void openTable(name!, table!); }}><Key k="Enter" /> Show the rows</button><button class="btn" onClick={back}><Key k="Esc" /> Cancel</button>
      </div></div>
    );
  }
  if (state.overlay === "navigate") {
    return (
      <div class="shade" onClick={back}><div class="box dialog letters" role="dialog" aria-label="Navigate">
        <h2>Press a letter</h2>
        <div class="columns">{(["Go to", "Table", "Change", "Changes", "Question", "Page"] as const).map((m) => { const all = usable().filter((a) => a.menu === m && a.letter); return all.length > 0 && <div key={m}><h3>{m}</h3>{all.map((a) => <button key={a.name} onClick={() => { state.overlay = null; a.run(); }}><kbd>{a.letter}</kbd> {a.name}</button>)}</div>; })}</div>
      </div></div>
    );
  }
  if (state.overlay === "menu" || state.overlay === "find") {
    const all = matching(), at = Math.min(state.overlayCursor, Math.max(0, all.length - 1));
    return (
      <div class="shade top-shade" onClick={back}><div class="box dialog list" role="dialog" aria-label="Every action" onClick={(e) => e.stopPropagation()}>
        <input ref={box} class="field" placeholder="Find an action" aria-label="Find an action" value={state.overlayText} onInput={(e) => { state.overlayText = e.currentTarget.value; state.overlayCursor = 0; draw(); }} />
        <div role="listbox" class="actions">{all.map((a, i) => <div role="option" aria-selected={i === at} key={a.name} class={i === at ? "sel" : ""} ref={(e) => { if (e && i === at) e.scrollIntoView({ block: "nearest" }); }} onClick={() => { state.overlay = null; a.run(); draw(); }}><span>{state.overlay === "menu" && <small class="faint">{a.menu} › </small>}{a.name}</span>{a.key && <kbd>{keyOfAction(a.name)}</kbd>}</div>)}{!all.length && <p class="quiet">No action has this name</p>}</div>
      </div></div>
    );
  }
  return null;
}
function NewRow() {
  const f = state.form!, table = tableOf(f.db, f.table), box = useRef<HTMLFormElement>(null);
  useLayoutEffect(() => { box.current?.querySelector("input")?.focus(); }, []);
  return (
    <div class="shade"><div class="box wait dialog" role="dialog" aria-label={`A new row for ${f.table}`}><form ref={box} onSubmit={(e) => { e.preventDefault(); writeForm(); }}>
      <h2>A new row for {f.table}</h2>
      {(table?.columns ?? []).filter((c) => !c.generated).map((c) => (
        <label class="line" key={c.name}><span>{c.name}{table!.key.includes(c.name) && <small class="honey"> key</small>}</span>
          <input class="field" autocomplete="off" spellcheck={false} value={f.values[c.name] ?? ""} placeholder={`${c.kind}${c.default ? `, otherwise ${c.default}` : c.nullable ? ", may be empty" : ""}`}
            onInput={(e) => { if (e.currentTarget.value) f.values[c.name] = e.currentTarget.value; else delete f.values[c.name]; }} /></label>
      ))}
      <button class="btn go" type="submit"><Key k="Enter" /> Look at it…</button><button class="btn" type="button" onClick={back}><Key k="Esc" /> Cancel</button>
    </form></div></div>
  );
}
async function confirm() {
  const c = state.confirm;
  // A key that was meant for something else shouldn't be a yes.
  if (!c || c.busy || Date.now() - c.since < 250) return;
  c.busy = true;
  draw();
  try { await c.go(); state.confirm = null; } catch (e) { c.busy = false; c.why = e instanceof Error ? e.message : String(e); }
  draw();
}

function App() {
  const t = tab();
  const now = "db" in t ? db(t.db) : undefined;
  const crumb = [now?.name, "table" in t ? t.table : "", t.kind === "changes" ? "before and now" : t.kind === "structure" ? "structure" : t.kind === "question" ? `Question ${t.number}` : ""].filter(Boolean).join(" › ");
  const waits = Object.values(state.changes).some((c) => typeof c === "object" && c.tables.some((x) => !x.rows.length || x.rows.some((r) => !r.reviewed)));
  const news = state.record.some((e) => e.what === "stopped" && e.time > state.heardUpTo);
  const strip = [["databases", "database", "1", false], ["changes", "changes", "0", waits], ["record", "record", "9", news]] as const;
  const hints = (t.kind === "table" ? mayChange(t.db) ? ["Change This Cell", "Whole Row", "Add a Row", "Filter Rows", "Menu of What Is Marked"] : ["Whole Row", "Filter Rows", "Structure of This Table", "Menu of What Is Marked"] : t.kind === "changes" ? ["Next Change", "Mark as Reviewed", "One or Two Columns", "Roll Back This Row"] : t.kind === "question" ? ["Run the Question"] : ["Changes", "New Question", "Find Any Action"]).map((n) => actions.find((a) => a.name === n)!);
  document.title = [t.kind === "start" ? "" : nameOf(t), now?.name, state.start?.project].filter(Boolean).join(" · ") || "Rowcomb";
  return (
    <div class={`app${now?.treated_as_production ? " live" : ""}`}>
      <header class="top">
        <button class="link" title="Menu (F10)" aria-label="Menu" onClick={() => { state.overlay = "menu"; state.overlayText = ""; draw(); }}><Icon name="menu" /></button><svg class="brand" viewBox="0 0 64 64" role="img" aria-label="Rowcomb"><path d="M4 14L14 8L24 14L24 26L14 32L4 26ZM28 14L38 8L48 14L48 26L38 32L28 26ZM16 38L26 32L36 38L36 50L26 56L16 50ZM40 38L50 32L60 38L60 50L50 56L40 50ZM50 36.66L44 40.26L44 47.74L50 51.34L56 47.74L56 40.26Z" /></svg><b>{state.start?.project ?? "Rowcomb"}</b><span class="crumb">{crumb}</span>
        <span class="right">{now && <Label d={now} />}<span class="hint"><kbd>F10</kbd> <span>Menu</span></span><span class="hint"><kbd>Ctrl+.</kbd> <span>Navigate</span></span></span>
      </header>
      <div class={`main${state.shown ? " shown" : ""}`}>
        <nav class="strip" aria-label="Windows">{strip.map(([w, sign, n, dot], i) => <>{i === 2 && <span class="gap" />}<button key={w} class={state.shown && state.left === w ? "on" : ""} title={`${w[0]!.toUpperCase()}${w.slice(1)} (Alt+${n})`} aria-label={w} onClick={() => show(w)}><Icon name={sign} /><small>{n}</small>{dot && <span class="dot" title="Something waits here" />}</button></>)}</nav>
        {state.shown && <Left />}
        {state.why ? <section class="mid"><p class="pad gone">{state.why}</p></section> : state.start ? <Middle /> : <section class="mid"><p class="pad quiet">Looking at the project…</p></section>}
      </div>
      <div class="status"><span class="hints">{hints.map((a) => <button key={a.name} class="hint" onClick={() => a.run()}><kbd>{keyOfAction(a.name)}</kbd> {a.name.toLowerCase()}</button>)}</span><span class="standing" role="status"><Standing /></span></div>
      <Toast />
      <Overlay />
      <Menus />
    </div>
  );
}

/** Moves the cursor of whatever has the keys. */
function move(pressed: string): boolean {
  const t = tab();
  const steps: Record<string, number> = { Down: 1, Up: -1, PageDown: 20, PageUp: -20 };
  const step = steps[pressed] ?? 0;
  if (state.focus === "left" && state.shown) {
    const items = leftItems(), at = state.cursor[state.left];
    if (step || pressed === "Home" || pressed === "End") {
      let next = pressed === "Home" ? 0 : pressed === "End" ? items.length - 1 : Math.max(0, Math.min(items.length - 1, at + step));
      while (items[next]?.kind === "note" && next + Math.sign(step || 1) < items.length && next > 0) next += Math.sign(step || 1);
      state.cursor[state.left] = next;
      queueMicrotask(() => document.getElementById(`item-${next}`)?.scrollIntoView({ block: "nearest" }));
    } else if (pressed === "Enter" || pressed === "F4") openItem(items[at]);
    else if (pressed === "Right") { const i = items[at]; if (i?.kind === "db" && !state.open.has(i.db!)) openItem(i); else if (i?.kind === "db") state.cursor[state.left] = Math.min(items.length - 1, at + 1); }
    else if (pressed === "Left") { const i = items[at]; if (i?.kind === "db" && state.open.has(i.db!)) openItem(i); else if (i?.db) state.cursor[state.left] = Math.max(0, items.findIndex((x) => x.kind === "db" && x.db === i.db)); }
    else if (pressed === "Tab") state.focus = "middle";
    else return false;
    draw();
    return true;
  }
  const h = grid();
  if (h) {
    const { g, s } = h, wide = pressed.startsWith("Shift+"), plainly = wide ? pressed.slice(6) : pressed, by = steps[plainly] ?? 0, all = shown(g, s), n = all.indexOf(g.column);
    const to = plainly === "Right" ? n + 1 : plainly === "Left" ? n - 1 : plainly === "Home" ? 0 : plainly === "End" ? all.length - 1 : null;
    if (by || to !== null) {
      // With Shift, what is selected grows.
      if (wide) g.from ??= { row: g.row, column: g.column }; else unselect(g);
      if (by) { g.row = Math.max(0, Math.min(g.rows.length - 1, g.row + by)); g.moved++; } else g.column = all[Math.max(0, Math.min(all.length - 1, to!))] ?? g.column;
    } else if (pressed === "Enter" && h.t) h.t.details = !h.t.details;
    else if (pressed === "Tab" && state.shown) state.focus = "left";
    else return false;
    draw();
    return true;
  }
  if (t.kind === "changes" && step) { const c = changesOf(t.db, t.table); t.row = Math.max(0, Math.min((c?.rows.length ?? 1) - 1, t.row + step)); draw(); return true; }
  if (pressed === "Tab" && state.shown && t.kind !== "question") { state.focus = "left"; draw(); return true; }
  return false;
}

/** What is selected leaves the page as text, with a tab between two cells, as every table program reads it. */
addEventListener("copy", (e) => {
  const h = grid(), at = document.activeElement;
  if (!h || state.focus !== "middle" || !h.g.rows.length || at instanceof HTMLInputElement || at instanceof HTMLTextAreaElement || getSelection()?.toString()) return;
  const c = chosen(h.g, h.s, "text");
  e.clipboardData?.setData("text/plain", c.text);
  e.preventDefault();
  tell(`${c.what} copied`);
});
addEventListener("beforeunload", keepNow);
// After a click, a button doesn't keep the keys. They belong to the table again.
addEventListener("click", (e) => { if (e.detail > 0 && document.activeElement instanceof HTMLButtonElement) document.activeElement.blur(); });

addEventListener("keydown", (e) => {
  const pressed = named(e);
  if (state.menu) { e.preventDefault(); e.stopPropagation(); if (!["Shift", "Control", "Alt", "Meta"].includes(e.key)) menuKey(e); return; }
  const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
  const done = () => { e.preventDefault(); e.stopPropagation(); };
  if (state.confirm || state.overlay === "production") {
    if (pressed === "Enter") { done(); if (state.confirm) void confirm(); else { const [name, table] = state.overlayText.split("\n"); state.overlay = null; void openTable(name!, table!); } }
    if (pressed === "Esc") { done(); back(); }
    return;
  }
  // A form is filled with the keys that a browser has for forms.
  if (state.form && !state.overlay) {
    if (pressed === "Esc") { done(); back(); }
    return;
  }
  if (state.overlay === "navigate") {
    done();
    const a = usable().find((a) => a.letter === e.key.toUpperCase());
    if (["Shift", "Control", "Alt", "Meta"].includes(e.key)) return;
    state.overlay = null;
    if (a) a.run();
    return draw();
  }
  if (state.overlay) {
    const all = matching(), step = { Down: 1, Up: -1, PageDown: 10, PageUp: -10 }[pressed];
    if (step) { done(); state.overlayCursor = Math.max(0, Math.min(all.length - 1, state.overlayCursor + step)); return draw(); }
    if (pressed === "Enter") { done(); state.overlay = null; all[Math.min(state.overlayCursor, all.length - 1)]?.run(); return draw(); }
    if (pressed === "Esc" || pressed === "F10") { done(); back(); }
    return;
  }
  // In a text field, only keys that can't be typed count.
  const plainKey = pressed.length === 1 || ["Space", "Shift+Space", "Enter", "Left", "Right", "Up", "Down", "Home", "End", "PageUp", "PageDown", "Tab", "Shift+Tab", "Ctrl+Home", "Ctrl+End", "Delete", "Backspace", "Shift+Enter", "Ctrl+A", "Cmd+A", "Shift+Left", "Shift+Right", "Shift+Up", "Shift+Down", "Shift+Home", "Shift+End", "Shift+Alt+Left", "Shift+Alt+Right", "Shift+S"].includes(pressed) || (e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && e.key.length === 1);
  if (typing && plainKey) return;
  // A button that the user has reached with the keyboard is pressed with these.
  if (e.target instanceof HTMLButtonElement && ["Enter", "Space"].includes(pressed)) return;
  const a = find(pressed);
  // In the window at the left, Enter opens the line, and Space marks nothing.
  if (a && !(state.focus === "left" && ["Enter", "Space"].includes(pressed))) {
    done();
    if (pressed === "Esc" && typing) (e.target as HTMLElement).blur();
    return a.run();
  }
  if (!typing && move(pressed)) done();
}, true);

const measure = () => { const n = innerWidth < 760; if (n !== state.narrow) { state.narrow = n; if (n && state.focus === "middle") state.shown = false; if (!n) state.shown = true; draw(); } };
addEventListener("resize", measure);
const root = document.getElementById("page")!;
onDraw(() => {
  render(<App />, root);
  // The keys go where the mark is, and not into a field that is still open in the middle.
  const at = document.activeElement;
  if (state.focus === "left" && !state.overlay && (at instanceof HTMLInputElement || at instanceof HTMLTextAreaElement)) at.blur();
});
measure();
draw();
void begin();
// For tests, which can't see what is in a module.
Object.assign(window, { rowcomb: { state, actions, draw } });
