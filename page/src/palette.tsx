// One field that finds everything: tables, databases, questions that were kept, and every action.
import { useLayoutEffect, useRef } from "preact/hooks";
import { Icon, kindOfTable, type Name } from "./icons";
import { back, usable } from "./keys";
import { openItem } from "./left";
import { keep, look } from "./look";
import { keyOfAction } from "./menus";
import { menuOn } from "./places";
import { copyText } from "./select";
import { current, draw, loadTables, newQuestion, openTable, state, tab, time } from "./state";

export interface Found { icon: Name; name: string; detail: string; key?: string; run: () => void; /** Forgets it. */ forget?: () => void }

/** How well a name fits what was typed. Smaller is better, and null is not at all. */
function rank(name: string, detail: string, words: string[]): number | null {
  if (!words.length) return 0;
  const n = name.toLowerCase(), both = `${n} ${detail.toLowerCase()}`, all = words.join(" ");
  if (n === all) return 0;
  if (n.startsWith(all)) return 1;
  if (words.every((w) => new RegExp(`(^|[^a-z0-9])${w.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}`).test(both))) return n.includes(words[0]!) ? 2 : 3;
  if (words.every((w) => both.includes(w))) return 4;
  // Letters in this order, as `hvst` for harvests.
  let i = 0;
  const letters = words.join("");
  for (const c of n) if (c === letters[i]) i++;
  return letters.length > 2 && i === letters.length ? 5 : null;
}

export function found(): Found[] {
  const words = state.overlayText.toLowerCase().split(/\s+/).filter(Boolean), all: { f: Found; order: number }[] = [];
  const add = (order: number, f: Found) => { const r = rank(f.name, f.detail, words); if (r !== null) all.push({ f, order: r * 100 + order }); };
  if (state.overlay === "asked") {
    const name = current();
    // Those with a name first, and the others as they were asked.
    (look.asked?.[name ?? ""] ?? []).forEach((q, i) => add(q.name === undefined ? 1 + i / 1000 : i / 1000, {
      icon: q.name === undefined ? "clock" : "mark", name: q.name ?? q.text.replace(/\s+/g, " ").slice(0, 200), detail: q.name === undefined ? time(q.time) : q.text.replace(/\s+/g, " ").slice(0, 120),
      run: () => reuse(name!, q.text, q.name), forget: () => { look.asked![name!] = look.asked![name!]!.filter((x) => x !== q); keep(); draw(); },
    }));
  } else {
    const opened = state.tabs.flatMap((t) => (t.kind === "table" ? [`${t.db}\n${t.table}`] : []));
    for (const d of state.start?.databases ?? []) {
      const tables = state.tables[d.name];
      if (Array.isArray(tables)) for (const t of tables) add(opened.includes(`${d.name}\n${t.name}`) ? 0 : 1, { icon: kindOfTable(t.kind), name: t.name, detail: d.name, run: () => void openTable(d.name, t.name) });
      add(2, { icon: "database", name: d.name, detail: d.label ?? "no label", run: () => { state.left = "databases"; state.shown = true; state.focus = "left"; state.treeFind = ""; if (!state.open.has(d.name)) openItem({ kind: "db", db: d.name }); state.markDatabase = d.name; } });
      for (const q of look.asked?.[d.name] ?? []) if (q.name !== undefined) add(3, { icon: "question", name: q.name, detail: `question to ${d.name}`, run: () => reuse(d.name, q.text, q.name) });
    }
    for (const a of usable()) add(4, { icon: "run", name: a.name, detail: a.menu, key: keyOfAction(a.name), run: a.run });
  }
  // The order among equals stays as it was.
  return all.map((x, i) => ({ ...x, i })).sort((a, b) => a.order - b.order || a.i - b.i).slice(0, 80).map((x) => x.f);
}
/** Puts an earlier question on the screen: into this tab if it is empty, and otherwise into a new one. */
function reuse(name: string, text: string, own?: string) {
  const open = state.tabs.findIndex((t) => t.kind === "question" && own !== undefined && t.db === name && t.name === own);
  if (open >= 0) { state.tab = open; state.focus = "middle"; return draw(); }
  const t = tab();
  if (t.kind === "question" && t.db === name && !t.text.trim()) Object.assign(t, { text, name: own, cursor: [text.length, text.length] });
  else newQuestion(text, name, own);
  draw();
}
/** Opens the field. The tables of databases on this computer are read for it. Nobody else is asked unless their database is open already. */
export function openPalette(which: "find" | "asked") {
  state.overlay = which; state.overlayText = ""; state.overlayCursor = 0;
  if (which === "find") for (const d of state.start?.databases ?? []) if (d.label === "local" && state.tables[d.name] === undefined) void loadTables(d.name);
  draw();
}

export function Palette() {
  const box = useRef<HTMLInputElement>(null);
  useLayoutEffect(() => { box.current?.focus(); }, [state.overlay]);
  const all = found(), at = Math.min(state.overlayCursor, Math.max(0, all.length - 1)), asked = state.overlay === "asked", what = asked ? `Find a question that you asked ${current() ?? ""} before` : "Find a table, a question or an action";
  const run = (f: Found) => { state.overlay = null; f.run(); draw(); };
  return (
    <div class="shade top-shade" onClick={back}><div class="box dialog list" role="dialog" aria-label={what} onClick={(e) => e.stopPropagation()}>
      <div class="seekfield"><Icon name="search" /><input ref={box} spellcheck={false} autocomplete="off" placeholder={what} aria-label={what} value={state.overlayText} onInput={(e) => { state.overlayText = e.currentTarget.value; state.overlayCursor = 0; draw(); }} /></div>
      <div role="listbox" class="actions">
        {all.map((f, i) => (
          <div role="option" aria-selected={i === at} key={`${f.icon} ${f.name} ${f.detail}`} class={i === at ? "sel" : ""} ref={(e) => { if (e && i === at) e.scrollIntoView({ block: "nearest" }); }} onClick={() => run(f)} onContextMenu={menuOn(() => [{ name: "Take it", key: "Enter", strong: true, run: () => run(f) }, { name: "Copy its name", icon: "copy", run: () => void copyText(f.name, "The name") }, f.forget && { name: "Forget it", icon: "trash", run: () => { f.forget!(); } }, "-", { name: "Close", key: "Esc", icon: "close", run: back }])}>
            <Icon name={f.icon} /><span class="cut">{f.name}</span><small class="quiet cut">{f.detail}</small>{f.key && <kbd>{f.key}</kbd>}
            {f.forget && <button class="only" title="Forget it" aria-label={`Forget ${f.name}`} onClick={(e) => { e.stopPropagation(); f.forget!(); }}><Icon name="close" /></button>}
          </div>
        ))}
        {!all.length && <p class="quiet">{asked && !state.overlayText ? "What you ask is kept here, and you can give it a name" : "Nothing has this name"}</p>}
      </div>
    </div></div>
  );
}
