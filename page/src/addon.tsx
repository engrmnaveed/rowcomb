// Add-ons: programs that others have made, and that Rowcomb only fetches when somebody needs one and has said yes. Until then, this says what
// it is, how large it is and where it comes from. When it is here, the database that was wanted opens by itself.
import { useEffect } from "preact/hooks";
import { ask } from "./api";
import { Icon } from "./icons";
import { showDatabase } from "./left";
import { copyText } from "./select";
import { closeTabs, db, draw, openTab, refreshStart, state, tell, why, type Tab } from "./state";

export interface Addon { name: string; title: string; version: string; for: string; here: boolean; /** On the disk, as far as that is known. */ takes: number | null; package: number | null; from: string | null; going: { bytes: number; of: number } | null; why: string | null }
type AddonTab = Extract<Tab, { kind: "addon" }>;
/** What is known about it. `asked` is true while this page waits for its own request. */
const now: { all: Addon[]; asked: boolean; why: string } = { all: [], asked: false, why: "" };
const mb = (n: number) => `${Math.round(n / 1e6)} MB`;
const command = "rowcomb addon add duckdb";

export const openAddons = (name?: string) => openTab({ kind: "addon", db: name ?? "" });
/** The databases that wait for an add-on. */
const waiting = () => (state.start?.databases ?? []).filter((d) => d.addon);

async function look() {
  try { now.all = (await ask<{ addons: Addon[] }>("addons")).addons; } catch (e) { now.why = why(e); }
  draw();
}
async function get(name: string) {
  if (now.asked) return;
  now.asked = true; now.why = ""; draw();
  // The answer comes when all is done. Meanwhile the other question says how far it is.
  const steps = setInterval(() => void look(), 400);
  let done = false;
  try { now.all = (await ask<{ addons: Addon[] }>("addon", { name, do: "add" })).addons; done = now.all.some((a) => a.name === name && a.here); } catch (e) { now.why = why(e); }
  clearInterval(steps);
  now.asked = false;
  await look();
  if (!done) return;
  const open = state.tabs.filter((t): t is AddonTab => t.kind === "addon"), wanted = open.map((t) => t.db).find((n) => n && db(n));
  await refreshStart();
  closeTabs(open);
  for (const d of state.start?.databases ?? []) if (typeof state.tables[d.name] === "string") delete state.tables[d.name];
  const first = wanted ?? state.start?.databases.find((d) => d.kind === name)?.name;
  if (first) { state.open.delete(first); showDatabase(first); }
  tell(`${now.all.find((a) => a.name === name)?.title ?? name} is here${first ? `, and ${first} is open` : ""}`);
}
async function change(name: string, what: "stop" | "remove") {
  now.why = "";
  try { now.all = (await ask<{ addons: Addon[] }>("addon", { name, do: what })).addons; } catch (e) { now.why = why(e); }
  if (what === "remove") { await refreshStart(); for (const d of waiting()) { delete state.tables[d.name]; state.open.delete(d.name); } tell("DuckDB is removed. Your databases and their checkpoints stay"); }
  draw();
}
const askRemove = (a: Addon) => {
  state.confirm = { title: `Remove ${a.title}?`, points: [`Rowcomb can't open ${a.for} after that. The files themselves and their checkpoints stay`, "It can be fetched again at any time"], yes: "Remove", since: Date.now(), why: "", busy: false, go: () => change(a.name, "remove") };
  draw();
};

export function AddonTab({ t }: { t: AddonTab }) {
  useEffect(() => { void look(); }, []);
  // Another page, or a terminal, may be fetching it.
  const going = now.all.some((a) => a.going);
  useEffect(() => { if (!going || now.asked) return; const steps = setInterval(() => void look().then(() => { if (!now.all.some((a) => a.going)) void refreshStart(); }), 800); return () => clearInterval(steps); }, [going]);
  const person = !!state.start?.person, wanted = t.db && db(t.db)?.addon ? t.db : "";
  return (
    <div class="pane pad">
      <h1>{wanted ? `${wanted} needs an add-on` : "Add-ons"}</h1>
      <p class="quiet">Programs of others that only some people need. They aren't part of Rowcomb, so that it stays small, and nothing is fetched before you say so.</p>
      {now.all.map((a) => {
        const waits = waiting().filter((d) => d.addon === a.name), g = a.going;
        return (
          <div class={`box addon${a.here ? "" : " wait"}`} key={a.name}>
            <h2>{a.title} {a.version} {a.here && <span class="lab dev">here</span>}</h2>
            <p>{a.title}'s own program. With it, Rowcomb opens {a.for}: look, ask, change, and roll back.</p>
            <table class="plain facts"><tbody>
              {!a.here && a.package && <tr><th>To fetch</th><td><b>{mb(a.package)}</b></td></tr>}
              {a.takes && <tr><th>On your disk</th><td>{mb(a.takes)}, in Rowcomb's own folder</td></tr>}
              {a.from && <tr><th>From</th><td class="wrap">{a.from}</td></tr>}
              <tr><th>Checked</th><td>It has to be exactly the package that this version of Rowcomb was tested with. Anything else is thrown away</td></tr>
              <tr><th>What it may do</th><td>Open the one file that you look at. No other files, no extensions, and no network</td></tr>
              {!a.here && waits.length > 0 && <tr><th>Waiting for it</th><td>{waits.map((d) => d.name).join(", ")}</td></tr>}
            </tbody></table>
            {g && <>
              <div class="going" role="progressbar" aria-label={`Fetching ${a.title}`} aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round((100 * g.bytes) / g.of)}><i style={{ width: `${Math.min(100, (100 * g.bytes) / g.of)}%` }} /></div>
              <p class="quiet">{g.bytes >= g.of ? "Checking and unpacking it…" : `${(g.bytes / 1e6).toFixed(1)} of ${mb(g.of)}`}</p>
            </>}
            {(now.why || a.why) && !g && !now.asked && <p class="gone wrap" role="alert">{now.why || a.why}</p>}
            {person ? <>
              {!a.here && !g && a.package && <button class="btn go" disabled={now.asked} onClick={() => void get(a.name)}>{now.asked ? "Beginning…" : now.why || a.why ? "Try again" : `Get ${a.title}, ${mb(a.package)}`}</button>}
              {g && <button class="btn" onClick={() => void change(a.name, "stop")}>Stop</button>}
              {!a.here && !g && wanted && <button class="btn" onClick={() => void closeTabs([t])}>Not now</button>}
              {a.here && <button class="btn" onClick={() => askRemove(a)}><Icon name="trash" /> Remove it…</button>}
            </> : !a.here && <>
              <p class="quiet">This page was opened by an agent, so only a command in your own terminal can fetch something:</p>
              <pre class="words">{command}</pre>
              <button class="btn" onClick={() => void copyText(command, "The command for your own terminal")}><Icon name="copy" /> Copy it</button>
            </>}
          </div>
        );
      })}
      {!now.all.length && <p class={now.why ? "gone" : "quiet"}>{now.why || "Looking…"}</p>}
    </div>
  );
}
