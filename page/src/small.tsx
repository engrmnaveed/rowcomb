// Small things that several parts of the page use.
import { Icon, type Name } from "./icons";
import { actions } from "./keys";
import { keyOfAction } from "./menus";

export const Key = ({ k }: { k: string }) => <kbd>{k}</kbd>;
export const Button = ({ a, name, go }: { a: string; name?: string; go?: boolean }) => {
  const action = actions.find((x) => x.name === a)!;
  return <button class={`btn${go ? " go" : ""}`} onClick={action.run}>{action.key && <Key k={keyOfAction(a)!} />} {name ?? action.name}</button>;
};
export const Tool = ({ icon, name, run, children }: { icon: Name; name: string; run: (e: MouseEvent) => void; children?: preact.ComponentChildren }) => <button class="tool-btn" title={name} aria-label={name} onClick={run}><Icon name={icon} />{children}</button>;
