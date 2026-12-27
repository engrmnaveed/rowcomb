// Takes the text of a question apart: to colour it, and to know where one statement ends and the next begins. The database never relies on it.
export type Kind = "comment" | "text" | "name" | "number" | "key" | "word" | "sign" | "space" | "end";
export interface Part { from: number; to: number; kind: Kind }
export interface Span { from: number; to: number }

const KEYS = new Set("add all alter analyze and any as asc begin between by case cast check collate column commit constraint create cross current database default delete desc describe distinct drop else end escape except exists explain false fetch filter first following for foreign from full function group having if ilike in index inner insert intersect interval into is join key lateral left like limit materialized natural not null nulls offset on only or order outer over partition pragma primary procedure recursive references regexp rename replace returning right rollback row rows select set show table temporary then to transaction trigger true truncate union unique update using values view when where window with".split(" "));
const MONGO = new Set(["db", "true", "false", "null", "new", "ObjectId", "ISODate", "Date", "NumberInt", "NumberLong", "NumberDecimal", "UUID", "BinData", "RegExp", "Timestamp", "MinKey", "MaxKey"]);

/** Every part of a text, one after the other and without a gap. */
export function parts(text: string, kind: string): Part[] {
  const all: Part[] = [], mongo = kind === "mongodb", redis = kind === "redis", sql = !mongo && !redis;
  let at = 0, fresh = true;
  const until = (end: string, from: number) => { const i = text.indexOf(end, from); return i < 0 ? text.length : i + end.length; };
  /** To the end of something in quotes. A quote that is doubled, or has a backslash before it, belongs to it. */
  const quoted = (q: string, slash: boolean, from: number) => {
    let i = from + 1;
    for (; i < text.length; i++) {
      if (slash && text[i] === "\\") i++;
      else if (text[i] === q) { if (sql && text[i + 1] === q) i++; else return i + 1; }
    }
    return text.length;
  };
  while (at < text.length) {
    const c = text[at]!, two = text.slice(at, at + 2), rest = text.slice(at, at + 80);
    let to = at + 1, what: Kind = "sign", m: RegExpMatchArray | null;
    if ((m = rest.match(redis ? /^[^\S\n]+/ : /^\s+/))) { to = at + m[0].length; what = "space"; }
    else if (redis && c === "\n") what = "end";
    // MySQL runs what stands in these. They only look like a comment.
    else if (kind === "mysql" && (m = rest.match(/^\/\*M?!/))) { to = until("*/", at); what = "word"; }
    // There, two minus signs are only a comment with a space behind them. Without one, `3--1` is four.
    else if ((sql && two === "--" && (kind !== "mysql" || !/\S/.test(text[at + 2] ?? " "))) || (kind === "mysql" && c === "#") || (mongo && two === "//")) { to = until("\n", at); what = "comment"; }
    else if (!redis && two === "/*") {
      what = "comment"; to = at + 2;
      // PostgreSQL lets one comment stand in another one.
      for (let deep = 1; deep && to < text.length; ) { const now = text.slice(to, to + 2); if (now === "*/") { deep--; to += 2; } else if (kind === "postgresql" && now === "/*") { deep++; to += 2; } else to++; }
    }
    else if (kind === "postgresql" && (m = rest.match(/^\$([A-Za-z_]\w*)?\$/))) { to = until(m[0], at + m[0].length); what = "text"; }
    else if (kind === "postgresql" && /^[eE]'/.test(two)) { to = quoted("'", true, at + 1); what = "text"; }
    else if (c === "'" || (c === '"' && !(sql && kind !== "mysql"))) { to = quoted(c, !sql || kind === "mysql", at); what = "text"; }
    else if (c === '"' || c === "`") { to = quoted(c, mongo, at); what = mongo ? "text" : "name"; }
    else if (mongo && c === "/" && /[:(,[]\s*$/.test(text.slice(Math.max(0, at - 20), at)) && (m = text.slice(at).match(/^\/(?:\\.|[^/\\\n])+\/\w*/))) { to = at + m[0].length; what = "text"; }
    else if ((m = rest.match(/^\d[\w.]*/))) { to = at + m[0].length; what = "number"; }
    else if ((m = text.slice(at, at + 400).match(redis ? /^[^\s"']+/ : /^[\p{L}_$][\p{L}\p{N}_$]*/u))) {
      to = at + m[0].length;
      what = redis ? (fresh ? "key" : "word") : mongo ? (MONGO.has(m[0]) || m[0].startsWith("$") ? "key" : "word") : KEYS.has(m[0].toLowerCase()) && text[at - 1] !== "." ? "key" : "word";
    }
    else if (c === ";" && !redis) what = "end";
    all.push({ from: at, to, kind: what });
    if (what !== "space" && what !== "comment") fresh = what === "end";
    at = to;
  }
  return all;
}

/** Whether a text can hold a `;` that doesn't end a statement, as in a trigger. Then nobody can say for certain where one ends. */
function unclear(text: string, kind: string, all: Part[]): boolean {
  const words: string[] = [];
  let first = true;
  for (const p of all) {
    if (p.kind === "end") { first = true; continue; }
    // A block can have a name in front.
    if (kind === "mysql" && words.length === 1 && text[p.from] === ":") first = true;
    if (p.kind !== "key" && p.kind !== "word") continue;
    const w = text.slice(p.from, p.to).toLowerCase();
    if (kind === "mysql" && w === "delimiter" && first) return true;
    if (first) words.length = 0;
    first = false;
    words.push(w);
    // In MySQL and MariaDB, these begin a block with statements in it.
    if (kind === "mysql" && words.length === 1 && ["if", "case", "loop", "while", "repeat", "for", "declare"].includes(w)) return true;
    if (kind === "mysql" && w === "not" && words[words.length - 2] === "begin") return true;
    // Once it says what is made, whatever comes later is only a name, such as a column that is called `event`.
    const plain = words.some((x) => ["table", "index", "database", "schema"].includes(x));
    if ((words[0] === "create" || words[0] === "alter") && words.length < 12 && !plain && (kind === "postgresql" ? w === "rule" : ["trigger", "function", "procedure", "event", "package"].includes(w))) return true;
    if (kind === "postgresql" && w === "atomic" && words[words.length - 2] === "begin") return true;
  }
  return false;
}
/** The statements of a text. Nothing is ever taken out of one, and if it isn't certain where it ends, the whole text is one. In Redis, each
 *  line is one. */
export function statements(text: string, kind: string): Span[] {
  const all: Span[] = [], every = parts(text, kind);
  let own: Part[] = [];
  const empty = (p: Part) => p.kind === "space" || p.kind === "comment";
  const close = () => {
    // Only what stands in front of a statement or behind all of it can go, and only what is certainly a comment.
    const first = own.findIndex((p) => !empty(p));
    if (first >= 0) { const last = [...own].reverse().find((p) => p.kind !== "space")!; all.push({ from: own[first]!.from, to: last.to }); }
    own = [];
  };
  if (kind !== "redis" && unclear(text, kind, every)) {
    own = every;
    close();
    return all;
  }
  for (const p of every) { if (p.kind === "end") close(); else own.push(p); }
  close();
  return all;
}
/** What is meant when somebody runs a question: what is selected, or else the statement in which the cursor stands. */
export function meantPart(text: string, kind: string, from: number, to: number): Span {
  if (text.slice(from, to).trim()) return { from, to };
  const all = statements(text, kind);
  // Behind the end of one is still that one, until the next begins.
  return [...all].reverse().find((s) => s.from <= from) ?? all[0] ?? { from: 0, to: text.length };
}
