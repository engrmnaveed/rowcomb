// Two databases held against each other: what only one of them has, and what is different. The first one is the one that can be made like the other.
import type { TableChanges } from "./api";
import { mayChange } from "./edit";
import { Icon } from "./icons";
import { Count } from "./left";
import { tableEntries } from "./menus";
import { menuOn } from "./places";
import { askRollBack, compareWith, draw, isPairing, openTab, state, time, type Tab } from "./state";

const n = (x: number) => x.toLocaleString("en");
export const pairWords = (t: { db: string; other?: string }) => [`only in ${t.db}`, "different", `only in ${t.other}`] as const;

export function PairTab({ t }: { t: Extract<Tab, { kind: "overview" }> & { other: string } }) {
  const c = state.pairs[`${t.db}\n${t.other}`], busy = isPairing(t.db, t.other), again = () => void compareWith(t.db, t.other);
  if (typeof c !== "object") return <p class={`pad ${c ? "gone wrap" : "quiet"}`} role="status">{c ?? `Comparing ${t.db} with ${t.other}…`} {c && <button class="btn" onClick={again}>Compare again</button>}</p>;
  const all = c.tables, nothing = !all.length && !c.others.length, sum = (f: (x: TableChanges) => number) => all.reduce((a, x) => a + f(x), 0), may = !!c.since && mayChange(t.db);
  const open = (table: string) => openTab({ kind: "changes", db: t.db, other: t.other, table, row: 0, wide: null });
  return (
    <>
      <div class="bar">
        <span class="quiet"><b>{t.db}</b> compared with <b>{t.other}</b>, at {time(c.at)}</span>
        {busy && <span class="again quiet" role="status">Comparing again…</span>}
        <Count n={sum((x) => x.new)} c={sum((x) => x.changed)} g={sum((x) => x.gone)} words={pairWords(t)} />
        <span class="push"><button class="btn" disabled={busy} onClick={again}><Icon name="refresh" /> Compare again</button><button class="btn" onClick={() => { void compareWith(t.other, t.db); draw(); }}>Turn it around</button>{!nothing && may && <button class="btn go" onClick={() => askRollBack("everything", { db: t.db, other: t.other })}>Make {t.db} like {t.other}…</button>}</span>
      </div>
      <div class="pane pad">
        {c.why && <p class="honey wrap">Only how they are made is compared, and no rows. {c.why}</p>}
        {nothing && <p class="quiet">{c.since ? "They are alike." : "They are made alike."}</p>}
        {all.map((x) => (
          <div class="card" key={x.table} onContextMenu={menuOn(() => tableEntries(x.dropped ? t.other : t.db, x.table))}>
            <button class="link name" onClick={() => open(x.table)}><Icon name="table" /> <b>{x.table}</b></button>
            {x.made ? <span class="n">only in {t.db}</span> : x.dropped ? <span class="g">only in {t.other}</span> : <Count n={x.new} c={x.changed} g={x.gone} words={pairWords(t)} />}
            {(x.unknown || x.too_large) && <span class="honey">{x.new || x.gone ? `${n(x.new + x.gone)} rows more or less. ` : ""}Too large to copy, so its rows weren't compared</span>}
            <span class="push">{x.rows.length > 0 && <button class="btn" onClick={() => open(x.table)}>Show the rows</button>}{may && !x.made && !x.unknown && !x.too_large && <button class="btn" onClick={() => askRollBack("table", { db: t.db, other: t.other, table: x.table })}>Make it alike…</button>}</span>
            {x.structure.length > 0 && <ul class="quiet">{x.structure.map((s) => <li key={s}>{s}</li>)}</ul>}
          </div>
        ))}
        {c.others.map((o) => <div class="card quiet" key={o}>{o}</div>)}
      </div>
    </>
  );
}
