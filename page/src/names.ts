// What could be meant by the letters in front of the cursor of a question in SQL: tables where a table stands, the columns of the tables that
// this question is about, and how two tables are linked. It reads the text only to help, so what it doesn't understand it leaves out.
import type { Table } from "./api";
import { parts } from "./parts";

export interface Named { name: string; what: string; /** What is put there, if that isn't the name alone. */ text?: string }
interface Used { table: Table; as: string }

const plain = (t: string) => t.replace(/^["`[]|["`\]]$/g, "").replace(/""/g, '"').replace(/``/g, "`");
/** Words that end the name of a table, so none of them is a short name for it. */
const NOT_SHORT = /^(where|on|join|left|right|inner|outer|full|cross|natural|using|set|values|group|order|limit|offset|union|intersect|except|having|window|returning|for|as|and|or|select|from|fetch|straight_join|default|lateral)$/;
const BEFORE_TABLE = /^(from|join|update|into|table|truncate|describe|desc)$/;
const WORDS = ["select", "from", "where", "join", "left join", "on", "group by", "order by", "having", "limit", "distinct", "as", "and", "or", "not", "in", "between", "like", "is null", "is not null", "exists", "case when", "then", "else", "end", "asc", "desc", "union all", "with", "insert into", "values", "update", "set", "delete from", "count(*)", "sum(", "avg(", "min(", "max(", "coalesce(", "cast("];

export function namesFor(tables: Table[], kind: string, text: string, at: number, quote: (name: string) => string): { from: number; names: Named[]; /** It is certain what kind of thing stands here, so one letter is enough. */ sure?: boolean } {
  const all = parts(text, kind).filter((p) => p.kind !== "space" && p.kind !== "comment").map((p) => ({ from: p.from, to: p.to, is: text.slice(p.from, p.to) }));
  // One word can stand in several parts, such as a name with a point in it.
  const tokens = all.flatMap((p) => /^["'`[]/.test(p.is) ? [p] : [...p.is.matchAll(/[\p{L}\p{N}_$]+|\S/gu)].map((m) => ({ from: p.from + m.index, to: p.from + m.index + m[0].length, is: m[0] })));
  const typed = text.slice(0, at).match(/[\p{L}\p{N}_$]*$/u)![0], from = at - typed.length, before = tokens.filter((t) => t.to <= from);
  const find = (name: string) => tables.find((t) => t.name.toLowerCase() === name.toLowerCase()) ?? tables.find((t) => t.name.toLowerCase().split(".").pop() === name.toLowerCase());

  // The tables of this question, with the names that they go by in it.
  const used: Used[] = [];
  for (let i = 0; i < tokens.length; i++) {
    const word = tokens[i]!.is.toLowerCase();
    if (!/^(from|join|update|into)$/.test(word)) continue;
    let k = i + 1;
    for (;;) {
      let name = tokens[k]?.is;
      if (!name || name === "(" || (tokens[k]!.from === from && typed)) break;
      if (tokens[k + 1]?.is === "." && tokens[k + 2]) { name = `${plain(name)}.${plain(tokens[k + 2]!.is)}`; k += 2; }
      const table = find(plain(name)) ?? find(plain(name).split(".").pop()!);
      k++;
      if (tokens[k]?.is.toLowerCase() === "as") k++;
      const next = tokens[k]?.is, short = next && /^["`[\p{L}_]/u.test(next) && !NOT_SHORT.test(next.toLowerCase()) && tokens[k]!.from !== from ? plain(next) : "";
      if (short) k++;
      if (table) used.push({ table, as: short || table.name.split(".").pop()! });
      if (word !== "from" || tokens[k]?.is !== ",") break;
      k++;
    }
  }

  const last = before[before.length - 1]?.is.toLowerCase() ?? "", kindOf = (t: Table, c: string) => { const x = t.columns.find((x) => x.name === c); return `${x?.kind ?? ""}${t.key.includes(c) ? ", key" : ""}`; };
  const fits = (list: Named[]): Named[] => {
    const t = typed.toLowerCase(), seen = new Set<string>(), once = list.filter((n) => { const id = n.text ?? n.name; return !seen.has(id) && seen.add(id); });
    // First what begins with it, then a name in which a word does, and then what only holds it. `t.id` begins with its column.
    const rank = (n: Named) => { const x = n.name.toLowerCase(); return x.startsWith(t) || (x.split(".").pop()!.startsWith(t) && !x.includes(" ")) ? 0 : x.split(/[._ ]/).some((w) => w.startsWith(t)) ? 1 : t.length > 2 && x.includes(t) ? 2 : 3; };
    return [0, 1, 2].flatMap((r) => once.filter((n) => rank(n) === r)).filter((n) => n.name.toLowerCase() !== t).slice(0, 8);
  };
  const asTable = (t: Table): Named => ({ name: t.name, what: t.kind, text: t.name.split(".").map(quote).join(".") });

  if (last === ".") {
    const front = plain(before[before.length - 2]?.is ?? "").toLowerCase(), one = used.find((u) => u.as.toLowerCase() === front)?.table ?? find(front);
    const own = one ? one.columns.map((c) => ({ name: c.name, what: kindOf(one, c.name), text: quote(c.name) })) : [];
    const inside = tables.filter((t) => t.schema.toLowerCase() === front).map((t) => { const name = t.name.split(".").pop()!; return { name, what: t.kind, text: quote(name) }; });
    return { from, names: fits([...own, ...inside]) };
  }
  // Which part of the question this is in.
  const clause = [...before].reverse().find((t) => /^(select|from|join|on|where|set|by|having|values|into|update|table|using)$/i.test(t.is))?.is.toLowerCase() ?? "";
  if (BEFORE_TABLE.test(last) || (last === "," && clause === "from")) {
    const linked = (t: Table) => used.some((u) => u.table !== t && (u.table.links.some((l) => l.to === t.name) || t.links.some((l) => l.to === u.table.name)));
    return { from, names: fits([...tables.filter((t) => last === "join" && linked(t)), ...tables].map(asTable)), sure: true };
  }
  const ways: Named[] = [];
  if (last === "on" && used.length > 1) {
    // How the table that was joined last belongs to one of those before it.
    const now = used[used.length - 1]!;
    for (const other of used.slice(0, -1).reverse()) for (const [a, b] of [[now, other], [other, now]] as const) for (const l of a.table.links.filter((l) => l.to === b.table.name)) {
      const say = (q: (n: string) => string) => l.columns.map((c, i) => `${q(a.as)}.${q(c)} = ${q(b.as)}.${q(l.to_columns[i]!)}`).join(" and ");
      ways.push({ name: say((n) => n), what: "link", text: say(quote) });
    }
  }
  const twice = (c: string) => used.filter((u) => u.table.columns.some((x) => x.name === c)).length > 1;
  const own = used.flatMap((u) => u.table.columns.map((c): Named => twice(c.name) ? { name: `${u.as}.${c.name}`, what: kindOf(u.table, c.name), text: `${quote(u.as)}.${quote(c.name)}` } : { name: c.name, what: kindOf(u.table, c.name) + (used.length > 1 ? `, ${u.table.name}` : ""), text: quote(c.name) }));
  // In front of `from`, nobody knows yet which table is meant.
  const any = used.length || typed.length < 2 ? [] : tables.flatMap((t) => t.columns.map((c) => ({ name: c.name, what: `in ${t.name}`, text: quote(c.name) })));
  const shorts = used.filter((u) => u.as.toLowerCase() !== u.table.name.toLowerCase()).map((u) => ({ name: u.as, what: u.table.name, text: quote(u.as) }));
  const words = typed.length < 2 ? [] : WORDS.map((w) => ({ name: w, what: "", text: w }));
  return { from, sure: ways.length > 0, names: fits([...ways, ...own, ...shorts, ...any, ...tables.map(asTable), ...words]) };
}
