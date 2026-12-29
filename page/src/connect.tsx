// Adds a database by hand. Only on a page that a person has opened from their own terminal, and what is added counts as production until they
// say what it is.
import { useEffect, useLayoutEffect, useRef } from "preact/hooks";
import { ask, type Db } from "./api";
import { back } from "./keys";
import { showDatabase } from "./left";
import { Key } from "./small";
import { draw, openTab, refreshStart, state, tell, why } from "./state";

const kinds = [["postgres", "PostgreSQL", 5432], ["mysql", "MySQL or MariaDB", 3306], ["mongodb", "MongoDB", 27017], ["mongodb+srv", "MongoDB, looked up by its name (Atlas and others)", 0], ["redis", "Redis or Valkey", 6379], ["clickhouse", "ClickHouse, over HTTP", 8123], ["sqlite", "SQLite, a file on this computer", 0], ["duckdb", "DuckDB, a file on this computer", 0]] as const;
type Name = "address" | "name" | "kind" | "host" | "port" | "database" | "user" | "password" | "ssh" | "more";
export interface Adding { v: Record<Name, string>; busy: boolean; why: string; /** It is only the database that didn't answer. */ closed: boolean }
export function openConnect() {
  state.adding = { v: { address: "", name: "", kind: "postgres", host: "", port: "", database: "", user: "", password: "", ssh: "", more: "" }, busy: false, why: "", closed: false };
  state.overlay = "connect";
  draw();
}
const isFile = (kind: string) => kind === "sqlite" || kind === "duckdb";
const plain = (t: string | undefined) => { try { return decodeURIComponent(t ?? ""); } catch { return t ?? ""; } };
/** Takes an address apart. The password goes into its own field, where nobody can read it. */
export function taken(address: string): Partial<Record<Name, string>> | null {
  const text = address.trim().replace(/^["']|["']$/g, "");
  const own = /^(sqlite|duckdb):(\/\/\/|\/\/)?(.*)$/i.exec(text);
  if (own) return { kind: own[1]!.toLowerCase(), host: "", database: plain(own[3]) };
  const m = text.match(/^([a-z0-9+]+):\/\/(?:(.*)@)?([^/?#]*)(?:\/([^?#]*))?(?:\?(.*))?$/i);
  if (!m) return null;
  const word = m[1]!.toLowerCase(), kind = word.startsWith("postgres") ? "postgres" : /^(mysql|mariadb)/.test(word) ? "mysql" : word === "rediss" || word === "valkey" ? "redis" : word;
  if (!kinds.some((k) => k[0] === kind)) return null;
  // Several servers keep their ports, because each can have its own.
  const [, user, password] = (m[2] ?? "").match(/^([^:]*):?(.*)$/)!, one = m[3]!.match(/^(\[[^\]]*\]|[^:,]*)(?::(\d+))?$/);
  return { kind, host: one ? one[1]! : m[3]!, port: one?.[2] ?? "", database: plain(m[4]), user: plain(user), password: plain(password), more: m[5] ?? "" };
}
/** The address without its password, which is sent on its own. */
export function addressOf(v: Record<Name, string>): string {
  if (isFile(v.kind)) return `${v.kind}:///${v.database.trim()}`;
  const user = v.user.trim() && `${encodeURIComponent(v.user.trim())}@`, port = v.port.trim() && v.kind !== "mongodb+srv" ? `:${v.port.trim()}` : "";
  return `${v.kind}://${user}${v.host.trim()}${port}/${encodeURIComponent(v.database.trim())}${v.more.trim() && `?${v.more.trim()}`}`;
}
const nameFrom = (v: Record<Name, string>) => (v.database.split(/[\\/]/).pop() || v.host.split(".")[0] || "").replace(/[^\p{L}\p{N}\-_.]+/gu, "-").replace(/^-+|-+$/g, "").slice(0, 40);

async function add(a: Adding, anyway: boolean) {
  if (a.busy) return;
  a.busy = true; a.why = ""; draw();
  const name = a.v.name.trim() || nameFrom(a.v);
  try {
    const r = await ask<{ database: Db; added: boolean; text: string }>("connect", { name, address: addressOf(a.v), ssh: a.v.ssh.trim(), password: a.v.password, anyway });
    if (state.adding !== a) return;
    if (!r.added) { a.busy = false; a.closed = true; a.why = r.text; return draw(); }
    state.overlay = null; state.adding = null;
    await refreshStart();
    showDatabase(name);
    openTab({ kind: "about", db: name });
    tell(r.text, { bad: anyway });
  } catch (e) { a.busy = false; a.closed = false; a.why = why(e); draw(); }
}

export function Connect() {
  const a = state.adding!, v = a.v, box = useRef<HTMLFormElement>(null), file = isFile(v.kind), port = kinds.find((k) => k[0] === v.kind)![2];
  useLayoutEffect(() => { box.current?.querySelector("input")?.focus(); }, []);
  // The password doesn't stay in the page when this closes.
  useEffect(() => () => { state.adding = null; }, []);
  const set = (n: Name, to: string) => { v[n] = to; a.closed = false; if (n === "address") { const t = taken(to); if (t) { Object.assign(v, t); v.address = ""; } } draw(); };
  const line = (n: Name, what: string, hint: string) => (
    <label class="line"><span>{what}</span><input class="field" autocomplete="off" spellcheck={false} value={v[n]} placeholder={hint} onInput={(e) => set(n, e.currentTarget.value)} /></label>
  );
  const ready = file ? !!v.database.trim() : !!v.host.trim();
  return (
    <div class="shade"><div class="box dialog" role="dialog" aria-label="Add a database"><form ref={box} autocomplete="off" onSubmit={(e) => { e.preventDefault(); if (ready) void add(a, false); }}>
      <h2>Add a database</h2>
      {line("address", "Paste an address", "postgres://ann@db.orchard.example/orchard, or fill in its parts below")}
      <label class="line"><span>Kind</span><select class="field" value={v.kind} onChange={(e) => set("kind", e.currentTarget.value)}>{kinds.map(([k, name]) => <option key={k} value={k}>{name}</option>)}</select></label>
      {file ? line("database", "File", v.kind === "duckdb" ? "/srv/orchard.duckdb" : "/srv/orchard.db") : <>
        {line("host", "Server", "db.orchard.example")}
        {v.kind !== "mongodb+srv" && line("port", "Port", String(port))}
        {line("database", "Database", v.kind === "redis" ? "0" : "orchard")}
        {line("user", "User", v.kind === "redis" ? "none, or its name" : "ann")}
        <label class="line"><span>Password</span><input class="field" type="password" autocomplete="new-password" value={v.password} placeholder="kept in the keychain of this computer" onInput={(e) => set("password", e.currentTarget.value)} /></label>
        {line("ssh", "Through ssh", "a server from your own ssh settings, such as gate.orchard.example")}
        {v.more && line("more", "More", "")}
      </>}
      {line("name", "Name here", nameFrom(v) || "orchard")}
      <p class="quiet">It is treated as production until you say what it is, in your own terminal. If an agent can see this page, it can see what you type here.</p>
      {a.why && <p class="gone wrap" role="alert">{a.why}</p>}
      <button class="btn go" type="submit" disabled={!ready || a.busy}><Key k="Enter" /> {a.busy ? "Trying…" : "Try it and add it"}</button>
      {a.closed && <button class="btn" type="button" disabled={a.busy} onClick={() => void add(a, true)}>Add it anyway</button>}
      <button class="btn" type="button" onClick={back}><Key k="Esc" /> Cancel</button>
    </form></div></div>
  );
}
