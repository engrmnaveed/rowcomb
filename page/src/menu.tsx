// The menu that opens where the user is: with a right click, or with the key that keyboards have for it.
import { useLayoutEffect, useRef } from "preact/hooks";
import { Icon, type Name } from "./icons";
import { mac } from "./menus";
import { draw, state } from "./state";

export interface Item { name: string; key?: string; icon?: Name; run?: () => void; items?: Entry[]; /** Why it can't be used right now. */ off?: string; checked?: boolean; strong?: boolean }
export type Entry = Item | "-" | false | null | undefined;
export interface MenuState { x: number; y: number; items: (Item | "-")[]; at: number; /** The one that is open beside it. */ sub: MenuState | null; /** Where the keys go afterwards, if that isn't the table. */ back: Element | null }

const clean = (all: Entry[]) => {
  const kept = all.filter((i): i is Item | "-" => !!i);
  // No line at an end, and never two of them.
  return kept.filter((i, n) => i !== "-" || (n > 0 && n < kept.length - 1 && kept[n - 1] !== "-" && kept.slice(n).some((x) => x !== "-")));
};
export function openMenu(x: number, y: number, items: Entry[], byKey = false) {
  const all = clean(items);
  if (!all.length) return;
  state.menu = { x, y, items: all, at: byKey ? next(all, -1, 1) : -1, sub: null, back: byKey || document.activeElement instanceof HTMLInputElement || document.activeElement instanceof HTMLTextAreaElement ? document.activeElement : null };
  draw();
}
/** Opens it below something, such as a button or the marked cell. */
export function openMenuAt(e: Element | null | undefined, items: Entry[], byKey = false) {
  const r = (e ?? document.body).getBoundingClientRect();
  openMenu(r.left, r.bottom + 1, items, byKey);
}
export function closeMenu() {
  const back = state.menu?.back;
  state.menu = null;
  if (back instanceof HTMLElement && back.isConnected) back.focus({ preventScroll: true });
  draw();
}
function next(items: (Item | "-")[], from: number, step: number): number {
  for (let n = 1; n <= items.length; n++) {
    const i = (from + step * n + items.length * 2) % items.length, x = items[i]!;
    if (x !== "-" && !x.off) return i;
  }
  return -1;
}
function choose(m: MenuState, i: number, byKey: boolean) {
  const x = m.items[i];
  if (!x || x === "-" || x.off) return;
  m.at = i;
  if (x.items) { openSub(m, i, byKey); return draw(); }
  closeMenu();
  x.run?.();
  draw();
}
function openSub(m: MenuState, i: number, byKey: boolean) {
  const x = m.items[i];
  if (!x || x === "-" || !x.items || x.off) { m.sub = null; return; }
  const all = clean(x.items), line = document.querySelector(`[data-menu="${depth(m)}-${i}"]`)?.getBoundingClientRect();
  m.sub = { x: (line?.right ?? m.x) - 2, y: (line?.top ?? m.y) - 5, items: all, at: byKey ? next(all, -1, 1) : -1, sub: null, back: null };
}
const depth = (m: MenuState) => { let n = 0; for (let x = state.menu; x && x !== m; x = x.sub) n++; return n; };

/** Keys while a menu is open. They all belong to it. */
export function menuKey(e: KeyboardEvent) {
  const path: MenuState[] = [];
  for (let m = state.menu; m; m = m.sub) path.push(m);
  const m = path[path.length - 1]!, above = path[path.length - 2];
  if (e.key === "ArrowDown") m.at = next(m.items, m.at, 1);
  else if (e.key === "ArrowUp") m.at = next(m.items, m.at < 0 ? 0 : m.at, -1);
  else if (e.key === "Home") m.at = next(m.items, -1, 1);
  else if (e.key === "End") m.at = next(m.items, 0, -1);
  else if (e.key === "ArrowRight") openSub(m, m.at, true);
  else if (e.key === "ArrowLeft" && above) above.sub = null;
  else if (e.key === "Escape" && above) above.sub = null;
  else if (e.key === "Enter" || e.key === " ") return choose(m, m.at, true);
  else if (["Escape", "Tab", "F10", "ContextMenu"].includes(e.key)) return closeMenu();
  else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey) {
    // A letter goes to the next line that begins with it.
    const l = e.key.toLowerCase();
    for (let n = 1; n <= m.items.length; n++) {
      const i = (m.at + n + m.items.length) % m.items.length, x = m.items[i]!;
      if (x !== "-" && !x.off && x.name.toLowerCase().startsWith(l)) { m.at = i; break; }
    }
  }
  draw();
}

/** A right click somewhere else means that place. The menu lies above the whole page, so it hands the click on. */
function elsewhere(e: MouseEvent) {
  const at = document.elementsFromPoint(e.clientX, e.clientY).find((x) => !x.closest(".menus"));
  closeMenu();
  if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
  for (const type of ["mousedown", "contextmenu"]) at?.dispatchEvent(new MouseEvent(type, { bubbles: true, cancelable: true, button: 2, clientX: e.clientX, clientY: e.clientY }));
}
export function Menus() {
  if (!state.menu) return null;
  const all: MenuState[] = [];
  for (let m: MenuState | null = state.menu; m; m = m.sub) all.push(m);
  return (
    <div class="menus" onMouseDown={(e) => { if (e.target === e.currentTarget && e.button !== 2 && !(mac && e.ctrlKey)) closeMenu(); }} onContextMenu={(e) => { e.preventDefault(); if (e.target === e.currentTarget) elsewhere(e); }}>
      {all.map((m, d) => <One m={m} depth={d} key={d} />)}
    </div>
  );
}
function One({ m, depth }: { m: MenuState; depth: number }) {
  const box = useRef<HTMLDivElement>(null);
  // It never leaves the page. A menu beside another one goes to the other side if there is no room.
  useLayoutEffect(() => {
    const b = box.current!, size = b.getBoundingClientRect(), w = Math.ceil(size.width), h = Math.ceil(size.height);
    const above = depth > 0 ? b.previousElementSibling?.getBoundingClientRect() : undefined;
    const right = m.x + w <= innerWidth - 4, down = m.y + h <= innerHeight - 4, up = !down && !above && m.y - h >= 4;
    // The first one opens away from the mouse, to the side where there is room. If it lay under it, the next click would hit it.
    const x = right ? m.x + (above ? 0 : 1) : above ? above.left - w + 2 : m.x - w >= 4 ? m.x - w : innerWidth - w - 4;
    b.style.left = `${Math.max(4, x)}px`;
    b.style.top = `${up ? m.y - h : Math.max(4, Math.min(m.y + (above ? 0 : 1), innerHeight - h - 4))}px`;
    b.style.visibility = "visible";
    // The innermost one has the keys, so that a screen reader reads its lines.
    b.focus({ preventScroll: true });
  }, [m, !!m.sub]);
  const icons = m.items.some((i) => i !== "-" && (i.icon || i.checked !== undefined));
  return (
    <div class="menu" role="menu" ref={box} tabIndex={-1} aria-activedescendant={m.at >= 0 ? `menu-${depth}-${m.at}` : undefined}>
      {m.items.map((x, i) => x === "-" ? <hr key={i} /> : (
        <div role={x.checked === undefined ? "menuitem" : "menuitemcheckbox"} aria-checked={x.checked} aria-disabled={!!x.off} aria-haspopup={x.items ? "menu" : undefined} key={i} id={`menu-${depth}-${i}`} data-menu={`${depth}-${i}`} title={x.off}
          class={`${i === m.at ? "sel" : ""}${x.off ? " off" : ""}${x.strong ? " strong" : ""}`}
          onMouseMove={() => { if (m.at !== i) { m.at = i; openSub(m, i, false); draw(); } }} onClick={() => choose(m, i, false)}>
          {icons && <span class="sign">{x.checked ? <Icon name="check" /> : x.icon && <Icon name={x.icon} />}</span>}
          <span class="what">{x.name}</span>{x.key && <kbd>{x.key}</kbd>}{x.items && <Icon name="open" />}
        </div>
      ))}
    </div>
  );
}
