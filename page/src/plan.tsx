// How a database answers a question: its steps, the costly ones first to see, and what it says itself.
import type { Plan, Step } from "./api";
import { menuOn } from "./places";
import { copyText } from "./select";
import { db, draw, showPlan, type Tab } from "./state";
import { keep, look } from "./look";

const n = (x: number) => x.toLocaleString("en", { maximumFractionDigits: x < 10 && x % 1 ? 1 : 0 });
const ms = (x: number) => `${x.toLocaleString("en", { maximumFractionDigits: x < 10 ? 2 : 0 })} ms`;
/** The server took a wrong way because it expected far more or far less. */
const wrong = (s: Step) => s.rows !== null && s.guess !== null && Math.max(s.rows, s.guess) >= 100 && Math.max(s.rows, 1) / Math.max(s.guess, 1) >= 10 || s.rows !== null && s.guess !== null && Math.max(s.rows, s.guess) >= 100 && Math.max(s.guess, 1) / Math.max(s.rows, 1) >= 10;

export function PlanView({ t, p }: { t: Extract<Tab, { kind: "question" }>; p: Plan }) {
  const lines: { s: Step; deep: number }[] = [], add = (s: Step, deep: number) => { lines.push({ s, deep }); s.steps.forEach((x) => add(x, deep + 1)); };
  p.steps.forEach((s) => add(s, 0));
  const share = lines.some((l) => l.s.share !== null), rows = lines.some((l) => l.s.rows !== null || l.s.guess !== null), time = lines.some((l) => l.s.time !== null);
  const measures = db(t.db)?.kind !== "sqlite";
  return (
    <>
      <div class="bar quiet answer"><span>{p.measured ? <>It took <b>{p.time === null ? "a moment" : ms(p.time)}</b></> : "How it would run. Nothing was run"}</span>
        <span class="push">{!p.measured && measures && <button class="btn" disabled={t.busy} onClick={() => void showPlan(true)}>{t.busy ? "Running…" : "Run it and measure"}</button>}
          <button class={`btn${look.planAsText ? " on" : ""}`} aria-pressed={!!look.planAsText} onClick={() => { look.planAsText = !look.planAsText; keep(); draw(); }}>In its own words</button></span></div>
      <div class="pane pad" onContextMenu={menuOn(() => [{ name: "Copy the plan as the database says it", icon: "copy", run: () => void copyText(p.text, "The plan") }, !p.measured && measures && { name: "Run it and measure", icon: "run", run: () => void showPlan(true) }])}>
        {look.planAsText ? <pre class="words">{p.text}</pre> : (
          <table class="plain plan"><thead><tr><th>Step</th>{rows && <th class="num">Rows</th>}{time && <th class="num">Time</th>}{share && <th>Its part</th>}</tr></thead><tbody>
            {lines.map(({ s, deep }, i) => (
              <tr key={i}>
                <td style={{ paddingLeft: `${deep * 18 + 4}px` }}><b>{s.what}</b>{s.on && <> <code>{s.on}</code></>}{s.whole && <span class="lab stage" title="It reads the table from beginning to end. An index can save that, if only few of its rows are wanted">reads all of it</span>}
                  {s.more.map(([k, v]) => <div class="quiet small" key={k}>{k}: <code>{v}</code></div>)}</td>
                {rows && <td class="num">{s.rows !== null ? n(s.rows) : s.guess !== null ? <span class="quiet">about {n(s.guess)}</span> : ""}{s.rows !== null && s.guess !== null && <div class={wrong(s) ? "honey small" : "quiet small"} title={wrong(s) ? "The database expected something very different. Fresh statistics help it to choose better" : undefined}>{n(s.guess)} expected</div>}</td>}
                {time && <td class="num">{s.time !== null && ms(s.time)}</td>}
                {share && <td>{s.share !== null && <span class="part-bar" title={`${Math.round(s.share * 100)}% of the whole`}><i style={{ width: `${Math.max(1, s.share * 100)}%` }} class={s.share >= 0.5 ? "much" : ""} /></span>}</td>}
              </tr>
            ))}
          </tbody></table>
        )}
      </div>
    </>
  );
}
