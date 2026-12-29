// Statements that change the structure of a database, as each family wants them. Nothing here runs one: the user sees it first.
import type { Part, Table } from "./api";
import { parts as pieces } from "./parts";

export interface NewColumn { name: string; kind: string; key?: boolean; nullable: boolean; /** As it stands in SQL: `0`, `'new'`, `now()`. */ fallback: string }
export type Wish =
  | { do: "new table"; name: string; columns: NewColumn[] }
  | { do: "rename table"; to: string }
  | { do: "remove table" }
  | { do: "new column"; column: NewColumn }
  | { do: "rename column"; column: string; to: string }
  | { do: "type"; column: string; kind: string }
  | { do: "may be empty"; column: string; may: boolean }
  | { do: "default"; column: string; fallback: string }
  | { do: "remove column"; column: string }
  | { do: "new index"; columns: string[]; unique: boolean; name: string }
  | { do: "remove index"; name: string }
  | { do: "new link"; column: string; to: string; toColumn: string; gone: "" | "cascade" | "set null" }
  | { do: "remove link" | "remove rule" | "remove trigger"; name: string };
/** The statement, or why this family can't do it. */
export type Said = { text: string } | { why: string };

/** Types that people use most, to choose from. Any other can be typed. */
export const types: Record<string, string[]> = {
  postgresql: ["text", "integer", "bigint", "numeric", "numeric(10,2)", "boolean", "date", "timestamptz", "timestamp", "uuid", "jsonb", "double precision", "varchar(255)", "bytea", "text[]"],
  mysql: ["varchar(255)", "int", "bigint", "decimal(10,2)", "tinyint(1)", "date", "datetime", "timestamp", "text", "json", "double", "char(36)", "longblob"],
  sqlite: ["text", "integer", "real", "numeric", "blob"],
};
const FIXED = "DuckDB can't change this in a table that is there. Make a new table, move the rows with a question, and remove the old one";
const OLD = "SQLite can't change this in a table that is there. Make a new table, move the rows with a question, and remove the old one";

/** The definition of a column as MySQL has it, because a change there has to say all of it again. */
function definition(name: string, sql: string): string | null {
  const start = `  \`${name.replaceAll("`", "``")}\` `, line = sql.split("\n").find((l) => l.startsWith(start));
  return line ? line.slice(start.length).replace(/,$/, "") : null;
}
/** The type at the beginning of a definition, with what belongs to it. */
function typeOf(definition: string): string {
  const m = /^[a-z]+(?: precision)?/i.exec(definition)!;
  let end = m[0].length;
  if (definition[end] === "(") {
    // An enum can hold brackets in its quotes.
    for (let quoted = false; end < definition.length; end++) { if (definition[end] === "'") quoted = !quoted; else if (definition[end] === ")" && !quoted) { end++; break; } }
  }
  const more = /^(?: unsigned| zerofill| CHARACTER SET \w+| COLLATE \w+)*/i.exec(definition.slice(end))!;
  return definition.slice(0, end) + more[0];
}
/** Leaves `NOT NULL` or `NULL` out of a definition, wherever it stands outside of quotes. */
function without(text: string): string {
  const all = pieces(text, "mysql").map((p) => ({ kind: p.kind, is: text.slice(p.from, p.to) })), out: string[] = [];
  for (let i = 0; i < all.length; i++) {
    const w = all[i]!, plain = w.kind !== "text" && w.kind !== "comment" && w.kind !== "name", before = out.filter((x) => x.trim()).pop()?.toLowerCase();
    // `DEFAULT NULL` says something else.
    if (plain && /^null$/i.test(w.is) && before !== "default") { if (before === "not") { while (out.pop()?.toLowerCase() !== "not"); } continue; }
    out.push(w.is);
  }
  // Where something went, two spaces are left. Inside of quotes, every one of them counts.
  return out.filter((x, i) => !(/^\s+$/.test(x) && /^\s+$/.test(out[i - 1] ?? ""))).join("").trim();
}

/** `q` puts a name in quotes if it needs them, and `full` does it for a whole table with its schema. */
export function statement(kind: string, t: Table | null, all: Part[], w: Wish, q: (name: string) => string, full: (table: string) => string): Said {
  const on = t ? full(t.name) : "", alter = `alter table ${on}`, text = (x: string): Said => ({ text: x });
  if (kind === "mongodb") {
    const c = t && /^[A-Za-z_]\w*$/.test(t.name) ? `db.${t.name}` : `db.getCollection(${JSON.stringify(t?.name)})`;
    switch (w.do) {
      case "new table": return text(`db.createCollection(${JSON.stringify(w.name)})`);
      case "rename table": return text(`${c}.renameCollection(${JSON.stringify(w.to)})`);
      case "remove table": return text(`${c}.drop()`);
      case "new index": return text(`${c}.createIndex({${w.columns.map((x) => `${JSON.stringify(x)}: 1`).join(", ")}}${w.unique || w.name ? `, {${[w.unique && "unique: true", w.name && `name: ${JSON.stringify(w.name)}`].filter(Boolean).join(", ")}}` : ""})`);
      case "remove index": return text(`${c}.dropIndex(${JSON.stringify(w.name)})`);
      default: return { why: "Documents have no fixed fields, so there is nothing to change here. Change the documents themselves" };
    }
  }
  const lite = kind === "sqlite", my = kind === "mysql", duck = kind === "duckdb", column = (c: NewColumn) => `${q(c.name)} ${c.kind.trim()}${c.nullable || c.key ? "" : " not null"}${c.fallback.trim() ? ` default ${c.fallback.trim()}` : ""}`;
  const own = t?.name.split(".").pop() ?? "", schema = t && t.name.includes(".") ? `${full(t.name).slice(0, -q(own).length)}` : "";
  /** MySQL wants everything about a column again. */
  const again = (name: string, change: (d: string) => string): Said => {
    const d = definition(name, all.find((p) => p.kind === "table")?.sql ?? "");
    return d === null ? { why: `How ${name} is made isn't known, so it can't be changed here` } : text(`${alter} modify column ${q(name)} ${change(d)}`);
  };
  switch (w.do) {
    case "new table": {
      const keys = w.columns.filter((c) => c.key), one = keys.length === 1;
      const lines = w.columns.map((c) => `  ${column(c)}${c.key && one ? " primary key" : ""}`);
      if (keys.length > 1) lines.push(`  primary key (${keys.map((c) => q(c.name)).join(", ")})`);
      return text(`create table ${full(w.name)} (\n${lines.join(",\n")}\n)`);
    }
    case "rename table": return text(`${alter} rename to ${q(w.to)}`);
    case "remove table": return text(`drop ${t!.kind === "view" || t!.kind === "materialized view" ? t!.kind : "table"} ${on}`);
    case "new column": return lite && !w.column.nullable && !w.column.fallback.trim() ? { why: "The rows that are there need a value, so a column that is never empty needs a default" } : duck && !w.column.nullable ? { why: "DuckDB adds a column that may be empty first. Add it that way, and change it after that" } : text(`${alter} add column ${column(w.column)}`);
    case "rename column": return text(`${alter} rename column ${q(w.column)} to ${q(w.to)}`);
    case "type": return lite ? { why: OLD } : my ? again(w.column, (d) => {
      const was = typeOf(d), letters = /char|text|enum|set/i, order = / (CHARACTER SET|COLLATE) .*$/i;
      // How texts are compared stays, unless the new type says something else.
      return w.kind.trim() + (letters.test(w.kind) && !order.test(w.kind) ? order.exec(was)?.[0] ?? "" : "") + d.slice(was.length);
    // With its own type there, PostgreSQL would cut off a text that is too long. As a plain text it refuses that.
    }) : text(`${alter} alter column ${q(w.column)} type ${w.kind.trim()} using ${q(w.column)}::${/^(var)?char|^character|^bpchar/i.test(w.kind.trim()) ? "text" : w.kind.trim()}`);
    case "may be empty": {
      if (lite) return { why: OLD };
      if (!my) return text(`${alter} alter column ${q(w.column)} ${w.may ? "drop" : "set"} not null`);
      return again(w.column, (d) => { const kind = typeOf(d); const rest = without(d.slice(kind.length)); return `${kind} ${w.may ? "null" : "not null"} ${w.may ? rest : rest.replace(/^DEFAULT NULL\b ?/i, "")}`.trim(); });
    }
    case "default": return lite ? { why: OLD } : text(`${alter} alter column ${q(w.column)} ${w.fallback.trim() ? `set default ${w.fallback.trim()}` : "drop default"}`);
    case "remove column": return text(`${alter} drop column ${q(w.column)}`);
    case "new index": return text(`create ${w.unique ? "unique " : ""}index ${q(w.name || `${own}_${w.columns.join("_")}_idx`)} on ${on} (${w.columns.map(q).join(", ")})`);
    case "remove index": return text(my ? `${alter} drop index ${q(w.name)}` : `drop index ${schema}${q(w.name)}`);
    case "new link": return lite || duck ? { why: duck ? FIXED : OLD } : text(`${alter} add foreign key (${q(w.column)}) references ${full(w.to)} (${q(w.toColumn)})${w.gone ? ` on delete ${w.gone}` : ""}`);
    case "remove link": return lite || duck ? { why: duck ? FIXED : OLD } : text(`${alter} drop ${my ? "foreign key" : "constraint"} ${q(w.name)}`);
    case "remove rule": return lite || duck ? { why: duck ? FIXED : OLD } : text(`${alter} drop constraint ${q(w.name)}`);
    case "remove trigger": return text(`drop trigger ${q(w.name)}${kind === "postgresql" ? ` on ${on}` : ""}`);
  }
}
