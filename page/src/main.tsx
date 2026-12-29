import { render } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { Details, Grid, plain } from "./grid";
import { canAdd, mayChange, openForm, pending, settle, tableOf, writeForm } from "./edit";
import { Again, ChangesTab, OverviewTab } from "./changes";
import { FilterBar, Number_, Standing } from "./filter";
import { Icon, kindOfTable, type Name } from "./icons";
import { actions, back, compare, find, grid, named, show, usable } from "./keys";
import { Count, eventName, Label, Left, openItem, showDatabase, unfold } from "./left";
import { Bring, bringIn } from "./bring";
import { AddonTab } from "./addon";
import { addressOf, Connect, openConnect, taken } from "./connect";
import { keepNow, look } from "./look";
import { menuKey, Menus, openMenuAt } from "./menu";
import { namesFor } from "./names";
import { parts, statements } from "./parts";
import { found, openPalette, Palette } from "./palette";
import { keepQuestion, QuestionTab } from "./question";
import { Button, Key, Tool } from "./small";
import { columnsMenu, databaseMenu, goneEntry, keyOfAction, mainMenu, saveMenu, tabMenu, tableEntries, themeEntries } from "./menus";
import { menuOn, middleMenu, pageMenu, sinceMenu, standingMenu, stripMenu, tabsMenu } from "./places";
import { PairTab } from "./pair";
import { Shape } from "./shaping";
import { AboutTab, StructureTab } from "./structure";
import { chosen, copyText, shown, unselect, type Source } from "./select";
import { activate, nameCheckpoint, shownChanges, begin, catchUp, changesOf, closeTabs, db, draw, keepTabs, leftItems, onDraw, openTable, state, tab, tell, time, type Tab } from "./state";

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
            <tr key={d.name} title={d.why} onClick={() => showDatabase(d.name)} onContextMenu={menuOn(() => databaseMenu(d.name))}>
              <td><b>{d.name}</b></td><td><Label d={d} /></td><td class="quiet">{d.address}</td><td class="quiet only-wide">{d.found.slice(0, 2).map((f) => f.file).join(", ")}{d.found.length > 2 ? "…" : ""}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {state.start?.person && <p><button class="btn" onClick={openConnect}><Icon name="plus" /> Add a database…</button></p>}
      <p class="quiet">{state.start?.person ? "Or in your own terminal:" : "To add another one, in your own terminal:"} <code>rowcomb connect {"<name> <address>"}</code>. With <code>--ssh {"<server>"}</code> it goes through your own ssh.</p>
      <p class="quiet keys"><Key k="↑ ↓" /> move <Key k="Enter" /> open <Key k={keyOfAction("Find Anything")!} /> find a table or an action</p>
    </div>
  );
}


function TableTab({ t }: { t: Extract<Tab, { kind: "table" }> }) {
  const g = t.grid, c = changesOf(t.db, t.table), d = db(t.db), since = state.changes[t.db], s: Source = { db: t.db, table: t.table };
  const hidden = g.columns.length - shown(g, s).length, n = (x: number) => x.toLocaleString("en"), waits = pending(g).length;
  return (
    <>
      {d?.treated_as_production && <div class="bar alarm" onContextMenu={menuOn(() => databaseMenu(t.db))}><Icon name="warning" /> This is {d.label ?? "treated as production, because it has no label"}. You can look, and nothing here can change it.</div>}
      <div class="bar table-bar">
        <FilterBar t={t} />
        <Number_ t={t} />
        <span class="tools">
          {canAdd() && <Tool icon="plus" name={`Add a row (${keyOfAction("Add a Row")})`} run={openForm} />}
          <Tool icon="columns" name="Columns" menu={() => columnsMenu(g, s, true)}>{hidden > 0 && <small>{hidden} hidden</small>}</Tool>
          <Tool icon="save" name="Save the rows" menu={() => saveMenu(g, s)} />
          <Tool icon="refresh" name={`Refresh (${keyOfAction("Refresh")})`} run={() => actions.find((a) => a.name === "Refresh")!.run()} />
        </span>
      </div>
      {g.why && (g.filter || g.rows.length > 0) && <div class="bar bad" role="alert"><Icon name="warning" /> <span class="wrap">{g.filter ? g.why : `${g.why.replace(/\.$/, "")}. These rows are from before`}</span></div>}
      {waits > 0 && <div class="bar waits"><b>{waits} row{waits === 1 ? "" : "s"} changed here and not written yet</b><span class="push"><Button a="Drop What Isn't Written" name="Drop" /><Button a="Write What You Changed" name="Look and write…" go /></span></div>}
      {c && (
        <div class="bar since" onContextMenu={menuOn(() => sinceMenu(t))}>
          <span class="quiet">Since {typeof since === "object" ? time(since.since.taken) : "the checkpoint"}</span>
          <Count n={c.new} c={c.changed} g={c.gone} words /> {c.structure.length > 0 && <span class="honey" title={c.structure.join(", ")}>its structure</span>}
          {c.gone > 0 && !g.filter && !g.find && <label class="check"><input type="checkbox" checked={!look.noGone} onChange={() => goneEntry().run!()} /> show the {n(c.gone)} gone</label>}
          <Again name={t.db} /><span class="push"><button class="btn" onClick={compare}><Icon name="changes" /> Compare</button><Button a="Roll Back This Table" name="Roll back…" /></span>
        </div>
      )}
      <div class="split"><Grid t={t} g={g} s={s} key={`${t.db} ${t.table}`} />{t.details && <Details t={t} />}</div>
    </>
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

const nameOf = (t: Tab) => (t.kind === "start" ? "Start" : t.kind === "question" ? t.name ?? `Question ${t.number}` : t.kind === "event" ? eventName(t.entry.what)[1] : t.kind === "changes" ? t.other === undefined ? `${t.table}: before and now` : `${t.table}: in both` : t.kind === "overview" ? t.other === undefined ? "What changed" : `With ${t.other}` : t.kind === "structure" ? `${t.table}: structure` : t.kind === "about" ? "About it" : t.kind === "addon" ? "Add-ons" : t.table);
const signOf = (t: Tab): Name => (t.kind === "table" ? kindOfTable(tableOf(t.db, t.table)?.kind) : t.kind === "event" ? "record" : t.kind === "overview" ? "changes" : t.kind === "about" ? "database" : t.kind === "addon" ? "plus" : t.kind);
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
    <div class="tabs" role="tablist" ref={box} onContextMenu={menuOn(tabsMenu)} onWheel={(e) => { if (!e.deltaX) box.current!.scrollLeft += e.deltaY; }}>
      {state.tabs.map((t, i) => (
        <div role="tab" tabIndex={i === state.tab ? 0 : -1} aria-selected={i === state.tab} class={`${i === state.tab ? "on" : ""}${land === i ? " before" : ""}${land === state.tabs.length && i === land - 1 ? " after" : ""}`} key={`${t.kind} ${"db" in t ? t.db : ""} ${"table" in t ? t.table : ""} ${t.kind === "question" ? t.number : ""}`}
          title={"db" in t ? `${nameOf(t)} in ${t.db}` : nameOf(t)} onPointerDown={(e) => press(e, i)} onClick={(e) => { if (e.detail === 0) activate(i); }} onKeyDown={(e) => { if (e.key === "Enter" || e.key === " ") { e.preventDefault(); e.stopPropagation(); activate(i); } }} onAuxClick={(e) => e.preventDefault()} onDblClick={() => { if (t.kind === "question" && t.text.trim()) actions.find((a) => a.name === "Keep This Question")!.run(); }} onContextMenu={menuOn(() => tabMenu(i))}>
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
    <section class="mid" aria-label={nameOf(t)} onContextMenuCapture={() => { state.focus = "middle"; }} onContextMenu={menuOn(middleMenu)}>
      <Tabs />
      {t.kind === "start" && <StartTab />}
      {t.kind === "table" && <TableTab t={t} />}
      {t.kind === "changes" && <ChangesTab t={t} />}
      {t.kind === "overview" && (t.other === undefined ? <OverviewTab t={t} /> : <PairTab t={{ ...t, other: t.other }} />)}
      {t.kind === "question" && <QuestionTab t={t} key={t.number} />}
      {t.kind === "structure" && <StructureTab t={t} />}
      {t.kind === "about" && <AboutTab t={t} />}
      {t.kind === "event" && <EventTab t={t} />}
      {t.kind === "addon" && <AddonTab t={t} />}
    </section>
  );
}
function Toast() {
  const t = state.told;
  if (!t) return null;
  return (
    <div class={`toast${t.bad ? " bad" : ""}`} role="status" onContextMenu={menuOn(() => [t.action && { name: t.action.name, strong: true, run: () => { state.told = null; t.action!.run(); } }, { name: "Copy this message", icon: "copy", run: () => void copyText(t.text, "The message") }, "-", { name: "Close", icon: "close", run: () => { state.told = null; draw(); } }])} onMouseEnter={() => { t.until = Infinity; }} onMouseLeave={() => { t.until = Date.now() + 2500; setTimeout(() => { if (state.told === t) { state.told = null; draw(); } }, 2500); }}>
      <span class="wrap">{t.text}</span>{t.action && <button class="btn" onClick={() => { state.told = null; t.action!.run(); draw(); }}>{t.action.name}</button>}<button class="only" aria-label="Close this message" onClick={() => { state.told = null; draw(); }}><Icon name="close" /></button>
    </div>
  );
}

function Overlay() {
  const box = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => { box.current?.focus(); }, [state.overlay]);
  if (state.confirm) {
    const c = state.confirm;
    return (
      <div class="shade"><div class="box wait dialog" role="alertdialog" aria-label={c.title}>
        <h2>{c.title}</h2>{c.text && <pre class="words">{c.text}</pre>}
        {c.edits && <div class="edits"><table class="plain"><thead><tr><th>Row</th><th>Column</th><th>Now</th><th>Becomes</th></tr></thead><tbody>
          {c.edits.slice(0, 200).flatMap((e) => e.remove || e.back ? [<tr key={e.row} class={e.remove ? "g" : "n"}><td>{e.row}</td><td colSpan={3}>{e.remove ? "the row is removed" : "the row is put back"}</td></tr>] : e.cells.map((x, i) => <tr key={`${e.row} ${x.column}`}><td>{i ? "" : e.row}</td><td>{x.column}</td><td class={x.was === null ? "null" : ""}>{x.was === undefined ? "" : x.was === "" ? <i class="faint">empty text</i> : plain(x.was)}</td><td class={x.now === null ? "null" : ""}>{x.now === "" ? <i class="faint">empty text</i> : <b>{plain(x.now)}</b>}</td></tr>))}
        </tbody></table>{c.edits.length > 200 && <p class="quiet">And {(c.edits.length - 200).toLocaleString("en")} more rows.</p>}</div>}<ul>{c.points.map((p) => <li key={p}>{p}</li>)}</ul>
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
  if (state.overlay === "connect" && state.adding) return <Connect />;
  if (state.overlay === "shape" && state.shaping) return <Shape />;
  if (state.overlay === "bring" && state.bringing) return <Bring key={state.bringing.file} />;
  if (state.overlay === "name") {
    const t = tab(), p = state.naming;
    return (
      <div class="shade" onClick={back}><form class="box dialog" aria-label={p ? "A name for this checkpoint" : "Keep this question"} onClick={(e) => e.stopPropagation()}
          onSubmit={(e) => { e.preventDefault(); const n = state.overlayText.trim(); if (!n) return; if (p) return void nameCheckpoint(p.db, p.id, n); if (t.kind !== "question") return; state.overlay = null; keepQuestion(t, n); }}>
        <h2>{p ? "A name for this checkpoint" : "Keep this question"}</h2>
        <p class="quiet">{p ? "With a name it stays, while others make room for newer ones after a while. Only you can delete it, in your own terminal." : "Under a name you find it again with one search, and in the list of earlier questions."}</p>
        <input ref={box} class="field" spellcheck={false} autocomplete="off" maxLength={60} aria-label="Its name" placeholder={p ? "Before the harvest" : "Kilos by picker"} value={state.overlayText} onInput={(e) => { state.overlayText = e.currentTarget.value; draw(); }} />
        <p><button class="btn go" type="submit" disabled={!state.overlayText.trim()}><Key k="Enter" /> Keep</button><button class="btn" type="button" onClick={back}><Key k="Esc" /> Cancel</button></p>
      </form></div>
    );
  }
  if (state.overlay === "find" || state.overlay === "asked") return <Palette />;
  return null;
}
/** What an enum of MySQL lists: `enum('a','it''s')`. */
const choices = (kind: string) => (/^(enum)\(/i.test(kind) ? [...kind.matchAll(/'((?:[^']|'')*)'/g)].map((m) => m[1]!.replace(/''/g, "'")) : /^bool/i.test(kind) || /^tinyint\(1\)/i.test(kind) ? (/^bool/i.test(kind) ? ["true", "false"] : ["1", "0"]) : null);
function NewRow() {
  const f = state.form!, table = tableOf(f.db, f.table), box = useRef<HTMLFormElement>(null);
  useLayoutEffect(() => { box.current?.querySelector<HTMLElement>("input, select, textarea")?.focus(); }, []);
  const set = (name: string, v: string) => { if (v) f.values[name] = v; else delete f.values[name]; };
  return (
    <div class="shade"><div class="box wait dialog" role="dialog" aria-label={`A new row for ${f.table}`}><form ref={box} onSubmit={(e) => { e.preventDefault(); writeForm(); }}>
      <h2>A new row for {f.table}</h2>
      {(table?.columns ?? []).filter((c) => !c.generated).map((c) => {
        const list = f.choices?.[c.name] ?? choices(c.kind), otherwise = c.default ? `otherwise ${c.default}` : c.nullable ? "may be empty" : "", hint = [c.kind, otherwise].filter(Boolean).join(", "), v = f.values[c.name] ?? "", day = /^date$/i.test(c.kind);
        return (
          <label class="line" key={c.name}><span>{c.name}{table!.key.includes(c.name) && <small class="honey"> key</small>}</span>
            {list ? <select class="field" value={v} onChange={(e) => set(c.name, e.currentTarget.value)}><option value="">{hint}</option>{list.map((x) => <option key={x} value={x}>{x}</option>)}</select>
              : /json|text$|^object|^array/i.test(c.kind) && !/tiny/i.test(c.kind) ? <textarea class="field" rows={1} spellcheck={false} value={v} placeholder={hint} onInput={(e) => { set(c.name, e.currentTarget.value); e.currentTarget.rows = Math.min(8, e.currentTarget.value.split("\n").length); }} onKeyDown={(e) => { if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); box.current?.requestSubmit(); } }} />
              : <span class="with"><input class="field" autocomplete="off" spellcheck={false} inputMode={/int|numeric|decimal|real|double|float/i.test(c.kind) ? "decimal" : undefined} value={v} placeholder={hint} onInput={(e) => set(c.name, e.currentTarget.value)} />
                {day && <><button type="button" class="only" tabIndex={-1} title="Choose a day" aria-label={`Choose a day for ${c.name}`} onClick={(e) => (e.currentTarget.nextElementSibling as HTMLInputElement).showPicker()}><Icon name="time" /></button><input type="date" class="hiddenday" tabIndex={-1} aria-hidden="true" onChange={(e) => { set(c.name, e.currentTarget.value); draw(); }} /></>}</span>}
          </label>
        );
      })}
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
  const crumb = [now?.name, "table" in t ? t.table : "", (t.kind === "changes" || t.kind === "overview") && t.other !== undefined ? `compared with ${t.other}` : t.kind === "changes" ? "before and now" : t.kind === "overview" ? "what changed" : t.kind === "structure" ? "structure" : t.kind === "about" ? "about it" : t.kind === "question" ? `Question ${t.number}` : ""].filter(Boolean).join(" › ");
  const waits = Object.values(state.changes).some((c) => typeof c === "object" && c.tables.some((x) => !x.rows.length || x.rows.some((r) => !r.reviewed)));
  const news = state.record.some((e) => e.what === "stopped" && e.time > state.heardUpTo);
  const strip = [["databases", "database", "1", false], ["changes", "changes", "0", waits], ["record", "record", "9", news]] as const;
  const hints = (t.kind === "table" ? mayChange(t.db) ? ["Change This Cell", "Whole Row", "Add a Row", "Filter Rows", "Menu of What Is Marked"] : ["Whole Row", "Filter Rows", "Structure of This Table", "Menu of What Is Marked"] : t.kind === "changes" ? t.other !== undefined ? ["Next Change", "One or Two Columns", "Only What Differs"] : ["Next Change", "Mark as Reviewed", "One or Two Columns", "Roll Back This Row"] : t.kind === "question" ? ["Run the Question"] : ["Changes", "New Question", "Find Anything"]).map((n) => actions.find((a) => a.name === n)!);
  document.title = [t.kind === "start" ? "" : nameOf(t), now?.name, state.start?.project].filter(Boolean).join(" · ") || "Rowcomb";
  return (
    <div class={`app${now?.treated_as_production ? " live" : ""}`} onContextMenu={menuOn(pageMenu)}>
      <header class="top">
        <button class="link" title="Menu (F10)" aria-label="Menu" onClick={(e) => openMenuAt(e.currentTarget, mainMenu())}><Icon name="menu" /></button><svg class="brand" viewBox="0 0 64 64" role="img" aria-label="Rowcomb"><path d="M4 14L14 8L24 14L24 26L14 32L4 26ZM28 14L38 8L48 14L48 26L38 32L28 26ZM16 38L26 32L36 38L36 50L26 56L16 50ZM40 38L50 32L60 38L60 50L50 56L40 50ZM50 36.66L44 40.26L44 47.74L50 51.34L56 47.74L56 40.26Z" /></svg><b>{state.start?.project ?? "Rowcomb"}</b><span class="crumb" onContextMenu={menuOn(() => ("table" in t ? tableEntries(t.db, t.table) : now ? databaseMenu(now.name) : []))}>{crumb}</span>
        <button class="seek" title="Find a table, a question or an action" onClick={() => openPalette("find")}><Icon name="search" /><span>Find a table or an action</span><kbd>{keyOfAction("Find Anything")}</kbd></button><span class="right">{now && <span onContextMenu={menuOn(() => databaseMenu(now.name))}><Label d={now} /></span>}<Tool icon={look.theme === "light" ? "sun" : look.theme === "dark" ? "moon" : "screen"} name="Light or dark" menu={themeEntries} /></span>
      </header>
      <div class={`main${state.shown ? " shown" : ""}`}>
        <nav class="strip" aria-label="Windows" onContextMenu={menuOn(stripMenu)}>{strip.map(([w, sign, n, dot], i) => <>{i === 2 && <span class="gap" />}<button key={w} class={state.shown && state.left === w ? "on" : ""} title={`${w[0]!.toUpperCase()}${w.slice(1)} (Alt+${n})`} aria-label={w} onClick={() => show(w)}><Icon name={sign} /><small>{n}</small>{dot && <span class="dot" title="Something waits here" />}</button></>)}</nav>
        {state.shown && <Left />}
        {state.why ? <section class="mid"><p class="pad gone">{state.why}</p></section> : state.start ? <Middle /> : <section class="mid"><p class="pad quiet">Looking at the project…</p></section>}
      </div>
      <div class="status"><span class="hints">{hints.map((a) => <button key={a.name} class="hint" onClick={() => a.run()}><kbd>{keyOfAction(a.name)}</kbd> {a.name.toLowerCase()}</button>)}</span><span class="standing" role="status" onContextMenu={menuOn(standingMenu)}><Standing /></span></div>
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
    else if (pressed === "Right") { const i = items[at]; if (i?.kind === "db" && !state.open.has(i.db!)) openItem(i); else if (i?.kind === "table" && !state.unfolded.has(`${i.db}\n${i.table}`)) unfold(i); else if (i?.kind === "db" || i?.kind === "table") state.cursor[state.left] = Math.min(items.length - 1, at + 1); }
    else if (pressed === "Left") {
      const i = items[at];
      if (i?.kind === "db" && state.open.has(i.db!)) openItem(i);
      else if (i?.kind === "table" && state.unfolded.has(`${i.db}\n${i.table}`)) unfold(i);
      else if (i?.kind === "column") state.cursor[state.left] = Math.max(0, items.findIndex((x) => x.kind === "table" && x.db === i.db && x.table === i.table));
      else if (i?.db) state.cursor[state.left] = Math.max(0, items.findIndex((x) => x.kind === "db" && x.db === i.db));
    }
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
  if (t.kind === "changes" && step) { t.row = Math.max(0, Math.min(shownChanges(t).length - 1, t.row + step)); draw(); return true; }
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
// A file that is dropped on a table is meant for it. Elsewhere it would make the browser leave this page.
for (const what of ["dragover", "drop"]) addEventListener(what, (e) => {
  const d = (e as DragEvent).dataTransfer;
  if (!d?.types.includes("Files")) return;
  e.preventDefault();
  const t = tab(), one = d.files[0], may = !state.overlay && !state.confirm && !state.form && "db" in t && mayChange(t.db);
  d.dropEffect = may ? "copy" : "none";
  if (what === "drop" && one && "db" in t) { if (may) void bringIn(t.db, t.kind === "table" ? t.table : null, one); else if (!state.overlay) tell(`${t.db} can't be changed here`); }
});
// After a click, a button doesn't keep the keys. They belong to the table again.
addEventListener("click", (e) => { if (e.detail > 0 && document.activeElement instanceof HTMLButtonElement) document.activeElement.blur(); });

addEventListener("keydown", (e) => {
  const pressed = named(e);
  if (state.menu) { e.preventDefault(); e.stopPropagation(); if (!["Shift", "Control", "Alt", "Meta"].includes(e.key)) menuKey(e); return; }
  const typing = e.target instanceof HTMLInputElement || e.target instanceof HTMLTextAreaElement;
  const done = () => { e.preventDefault(); e.stopPropagation(); };
  // A key that is held down says the same again and again. That is no answer to a question that has just come up.
  if (e.repeat && ["Enter", "Space"].includes(pressed) && (state.confirm || state.overlay || state.form)) return done();
  if (state.confirm || state.overlay === "production") {
    if (pressed === "Enter") { done(); if (state.confirm) void confirm(); else { const [name, table] = state.overlayText.split("\n"); state.overlay = null; void openTable(name!, table!); } }
    if (pressed === "Esc") { done(); back(); }
    return;
  }
  // A name is typed like in every form.
  if (state.overlay === "name" || ["connect", "bring", "shape"].includes(state.overlay ?? "")) {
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
    const all = found(), step = { Down: 1, Up: -1, PageDown: 10, PageUp: -10 }[pressed];
    if (step) { done(); state.overlayCursor = Math.max(0, Math.min(all.length - 1, state.overlayCursor + step)); return draw(); }
    if (pressed === "Enter") {
      done();
      const f = all[Math.min(state.overlayCursor, all.length - 1)];
      // Tables may still be on their way, so nothing found is no reason to close.
      if (f) { state.overlay = null; f.run(); }
      return draw();
    }
    if (pressed === "Esc") { done(); back(); }
    return;
  }
  // These fields know by themselves what Esc means in them.
  if (pressed === "Esc" && e.target instanceof HTMLElement && e.target.closest(".where, .treefind")) return;
  // In a text field, only keys that can't be typed count.
  const plainKey = pressed.length === 1 || ["Space", "Shift+Space", "Enter", "Left", "Right", "Up", "Down", "Home", "End", "PageUp", "PageDown", "Tab", "Shift+Tab", "Ctrl+Home", "Ctrl+End", "Delete", "Backspace", "Shift+Enter", "Ctrl+A", "Cmd+A", "Shift+Left", "Shift+Right", "Shift+Up", "Shift+Down", "Shift+Home", "Shift+End", "Shift+Alt+Left", "Shift+Alt+Right"].includes(pressed) || (e.shiftKey && !e.ctrlKey && !e.metaKey && !e.altKey && e.key.length === 1);
  if (typing && plainKey) return;
  // A button that the user has reached with the keyboard is pressed with these.
  if (e.target instanceof HTMLElement && e.target.closest("button, [role=tab]") && ["Enter", "Space"].includes(pressed)) return;
  const a = find(pressed);
  // In the window at the left, Enter opens the line, and Space marks nothing.
  if (a && !(state.focus === "left" && ["Enter", "Space"].includes(pressed))) {
    done();
    // What is being typed in a cell counts, unless somebody steps out of it.
    if (pressed !== "Esc") settle();
    a.run();
    if (pressed === "Esc" && typing && document.activeElement === e.target) (e.target as HTMLElement).blur();
    return;
  }
  if (!typing && move(pressed)) done();
}, true);

const measure = () => { const n = innerWidth < 760; if (n !== state.narrow) { state.narrow = n; if (n && state.focus === "middle") state.shown = false; if (!n) state.shown = true; draw(); } };
addEventListener("resize", measure);
const root = document.getElementById("page")!;
onDraw(() => {
  render(<App />, root);
  catchUp();
  // The keys go where the mark is, and not into a field that is still open in the middle.
  const at = document.activeElement;
  if (state.focus === "left" && !state.overlay && (at instanceof HTMLInputElement || at instanceof HTMLTextAreaElement) && !at.closest(".tool")) at.blur();
});
measure();
draw();
void begin();
// For tests, which can't see what is in a module.
Object.assign(window, { rowcomb: { state, actions, draw, statements, parts, taken, addressOf, namesFor } });
