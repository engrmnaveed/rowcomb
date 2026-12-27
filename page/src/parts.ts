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
    else if ((sql && two === "--") || (kind === "mysql" && c === "#") || (mongo && two === "//")) { to = until("\n", at); what = "comment"; }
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

/** The statements of a text, without what stands around them. In Redis, each line is one. */
export function statements(text: string, kind: string): Span[] {
  const all: Span[] = [];
  let own: Part[] = [];
  const close = () => { const real = own.filter((p) => p.kind !== "space" && p.kind !== "comment"); if (real.length) all.push({ from: real[0]!.from, to: real[real.length - 1]!.to }); own = []; };
  for (const p of parts(text, kind)) {
    if (p.kind !== "end") { own.push(p); continue; }
    // A trigger or a function holds statements of its own, up to its `end`.
    const words = own.filter((x) => x.kind === "key" || x.kind === "word").map((x) => text.slice(x.from, x.to).toLowerCase());
    if (words[0] === "create" && words.slice(1, 8).some((w) => ["trigger", "function", "procedure", "event"].includes(w)) && words.includes("begin") && words[words.length - 1] !== "end") { own.push(p); continue; }
    close();
  }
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
