// Talks to the program that serves this page, and to nothing else.

export type Value = string | null;
export interface Point { id: string; taken: number; name: string | null; why: string; kind: "start" | "command" | "back"; tables: number; rows: number }
export interface Db {
  name: string; kind: string; address: string; label: string | null; treated_as_production: boolean; why: string; hint: string | null;
  found: { file: string; name: string }[]; added: boolean; /** The add-on that it needs and that isn't here. */ addon?: string | null; remembers: boolean; checkpoints: Point[]; space: number;
}
export interface Column { name: string; kind: string; nullable: boolean; default: string | null; generated: boolean }
export interface Table {
  name: string; /** Empty where there are none. */ schema: string; kind: string; columns: Column[]; key: string[]; links: { columns: string[]; to: string; to_columns: string[] }[]; about_rows: number | null; bytes: number; too_large: boolean;
}
/** An index, a rule, a trigger and so on, with the statement that makes it. */
export interface Part { kind: string; name: string; sql: string }
/** One step of how a database answers a question, with the steps that it needs first. */
export interface Step { what: string; on: string | null; more: [string, string][]; guess: number | null; rows: number | null; cost: number | null; time: number | null; share: number | null; whole: boolean; steps: Step[] }
export interface Plan { steps: Step[]; measured: boolean; time: number | null; text: string }
export interface About { server: string; /** What the login may do, as a sentence. */ may: string | null; careful: string | null; others: Part[] }
export interface PointedAt { from: string; columns: string[]; to_columns: string[] }
export interface Rows { columns: string[]; kinds: string[]; rows: Value[][]; more: boolean; /** Of a very long value, only the beginning is here. */ cut?: boolean; key?: string[]; milliseconds?: number }
export interface Change { id: string; key: Value[]; before: Value[] | null; now: Value[] | null; reviewed: boolean }
export interface TableChanges {
  table: string; columns: string[]; key: string[]; new: number; changed: number; gone: number; rows: Change[]; structure: string[]; made: boolean; dropped: boolean; too_large: boolean; unknown: boolean; /** Tells these changes from all others, also those that aren't listed. */ seen: string;
}
export interface Changes { database: string; since: Point; tables: TableChanges[]; others: string[]; seen: string; careful: string | null; /** What the database counted when this was compared. */ pulse: string | null }
/** Two databases compared. Without `since`, only how they are made, and `why` says why. */
export interface Pair { database: string; other: string; since: Point | null; at: number; why: string | null; tables: TableChanges[]; others: string[]; seen: string; careful: string | null }
export interface Entry { time: number; folder: string; what: string; database: string | null; command: string | null; more: string }
export interface Start { project: string; folder: string; databases: Db[]; person: boolean; now: number; version: string }

/** Only this page knows it. It came once behind the # of the address, and other pages and programs can't read it here. */
const secret = (() => {
  const given = location.hash.slice(1);
  if (given) {
    sessionStorage.setItem("rowcomb", given);
    history.replaceState(null, "", "/");
  }
  return sessionStorage.getItem("rowcomb") ?? "none";
})();

/** `last` is for a page that goes away, whose question shall still arrive. */
export async function ask<T>(what: string, body: object = {}, last = false): Promise<T> {
  let answer: Response;
  try {
    answer = await fetch(`/api/${what}`, { method: "POST", headers: { "Content-Type": "application/json", "X-Rowcomb": secret }, body: JSON.stringify(body), keepalive: last });
  } catch {
    throw new Error("Rowcomb has stopped. Start it again with: rowcomb");
  }
  const text = await answer.text();
  let said: any;
  try { said = JSON.parse(text); } catch { said = { why: text }; }
  if (!answer.ok) throw new Error(said.why ?? "Rowcomb gave no answer");
  return said as T;
}

let news: EventSource | null = null;
/** Hears when something happens in the record or in the given database. */
export function listen(database: string | null, heard: (what: "record" | "here" | "changed", pulse: string | null) => void) {
  news?.close();
  news = new EventSource(`/api/news?page=${secret}${database ? `&db=${encodeURIComponent(database)}` : ""}`);
  const pulse = (e: MessageEvent) => (JSON.parse(e.data) as { pulse: string | null }).pulse;
  // Nobody listened a moment ago, neither before the first time nor while the connection was gone.
  news.addEventListener("here", (e) => { heard("record", null); heard("here", pulse(e)); });
  news.addEventListener("record", () => heard("record", null));
  news.addEventListener("changed", (e) => heard("changed", pulse(e)));
}

/** The same for an answer that comes bit by bit. If it breaks off, this fails, so nobody takes a part for the whole. */
export async function stream(what: string, body: object, take: (part: Uint8Array) => void): Promise<void> {
  const answer = await fetch(`/api/${what}`, { method: "POST", headers: { "Content-Type": "application/json", "X-Rowcomb": secret }, body: JSON.stringify(body) });
  if (!answer.ok) throw new Error((await answer.json().catch(() => ({ why: "" }))).why || "Rowcomb doesn't answer any more");
  const from = answer.body!.getReader();
  for (;;) {
    const { done, value } = await from.read().catch(() => { throw new Error("It broke off in the middle"); });
    if (done) return;
    take(value);
  }
}
