// The language of each database, as far as the page writes in it for the user: names, values and conditions. The database checks what comes of it.
import type { Value } from "./api";
import { db } from "./state";

export interface Language {
  /** What stands in an empty filter. */
  hint: string;
  name(column: string): string;
  value(v: string, kind: string): string;
  /** Conditions for one value of one column. */
  is(column: string, v: Value, kind: string): string;
  isNot(column: string, v: Value, kind: string): string;
  than(column: string, sign: ">" | "<" | ">=" | "<=", v: string, kind: string): string;
  /** A filter with one more condition. */
  and(filter: string, more: string): string;
  /** Words that can follow. */
  words: string[];
  /** The start of a condition about a column, with the cursor at its end. */
  begin(column: string): string;
}
const isNumber = (kind: string, v: string) => /^(small|big|medium|tiny)?int|^long|^serial|^numeric|^decimal|^real|^double|^float|^number/i.test(kind) && /^-?\d+(\.\d+)?(e[+-]?\d+)?$/i.test(v);

function sql(quote: (n: string) => string, escape: (v: string) => string): Language {
  const l: Language = {
    hint: "kilos > 5 and picker = 2",
    name: (c) => (/^[a-z_][a-z0-9_]*$/.test(c) && !reserved.has(c) ? c : quote(c)),
    value: (v, kind) => (isNumber(kind, v) || (/^bool/.test(kind) && /^(t|f|true|false)$/.test(v)) ? (v === "t" ? "true" : v === "f" ? "false" : v) : `'${escape(v)}'`),
    is: (c, v, k) => (v === null ? `${l.name(c)} is null` : `${l.name(c)} = ${l.value(v, k)}`),
    isNot: (c, v, k) => (v === null ? `${l.name(c)} is not null` : `(${l.name(c)} <> ${l.value(v, k)} or ${l.name(c)} is null)`),
    than: (c, s, v, k) => `${l.name(c)} ${s} ${l.value(v, k)}`,
    and: (f, more) => (f.trim() ? `${/\bor\b/i.test(f) ? `(${f.trim()})` : f.trim()} and ${more}` : more),
    words: ["and", "or", "not", "is null", "is not null", "in (", "like '%", "between"],
    begin: (c) => `${l.name(c)} = `,
  };
  return l;
}
// Words that can't be the name of a column as they stand.
const reserved = new Set("all and any as asc between by case check collate column constraint create cross current_date current_time current_timestamp default delete desc distinct drop else end exists false for foreign from full group having in index inner insert interval into is join key keys left like limit natural not null offset on or order outer primary range rank references right row rows schema select set some table then to trigger true union unique update user using values when where window with".split(" "));
const double = (v: string) => v.replace(/'/g, "''");

const mongo: Language = {
  hint: '{kind: "Apple", kilos: {$gt: 5}}',
  name: (c) => (/^[a-z_$][\w$]*$/i.test(c) ? c : JSON.stringify(c)),
  value: (v, kind) => {
    if (/objectid/i.test(kind) || (/^[0-9a-f]{24}$/.test(v) && !/^string/i.test(kind))) return `ObjectId("${v}")`;
    if (/date/i.test(kind)) return `ISODate("${v}")`;
    if (/^string/i.test(kind) || !/^(-?\d+(\.\d+)?(e[+-]?\d+)?|true|false|[{[].*)$/is.test(v)) return v.startsWith('"') && v.endsWith('"') && v.length > 1 ? v : JSON.stringify(v);
    return v;
  },
  // A field that isn't there is another thing than one that holds null.
  is: (c, v, k) => (v === null ? `{${mongo.name(c)}: {$exists: false}}` : v === "null" ? `{${mongo.name(c)}: {$type: "null"}}` : `{${mongo.name(c)}: ${mongo.value(v, k)}}`),
  isNot: (c, v, k) => (v === null ? `{${mongo.name(c)}: {$exists: true}}` : `{${mongo.name(c)}: {$ne: ${v === "null" ? "null" : mongo.value(v, k)}}}`),
  than: (c, s, v, k) => `{${mongo.name(c)}: {${{ ">": "$gt", "<": "$lt", ">=": "$gte", "<=": "$lte" }[s]}: ${mongo.value(v, k)}}}`,
  and: (f, more) => {
    const inner = f.trim().replace(/^\{|\}$/g, "").trim().replace(/,$/, ""), own = more.replace(/^\{|\}$/g, "");
    if (!inner) return more;
    const name = own.slice(0, own.indexOf(":"));
    // The same field twice would count only once.
    return inner.includes(`${name}:`) || !f.trim().startsWith("{") ? `{$and: [${f.trim().startsWith("{") ? f.trim() : `{${f.trim()}}`}, ${more}]}` : `{${inner}, ${own}}`;
  },
  words: ["$gt", "$gte", "$lt", "$lte", "$ne", "$in", "$nin", "$exists", "$regex", "$or", "$and", "$elemMatch", "$size", "$type"],
  begin: (c) => `{${mongo.name(c)}: `,
};
const pattern = (v: string) => v.replace(/[*?[\]\\^]/g, "\\$&");
const redis: Language = {
  hint: "cache:tree:*",
  name: (c) => c,
  value: (v) => pattern(v),
  is: (_, v) => pattern(v ?? ""),
  isNot: () => "",
  than: () => "",
  and: (_, more) => more,
  words: [],
  begin: () => "",
};
const languages: Record<string, Language> = {
  postgresql: sql((n) => `"${n.replace(/"/g, '""')}"`, double),
  sqlite: sql((n) => `"${n.replace(/"/g, '""')}"`, double),
  mysql: sql((n) => `\`${n.replace(/`/g, "``")}\``, (v) => double(v.replace(/\\/g, "\\\\"))),
  mongodb: mongo,
  redis,
};
export const languageOf = (name: string): Language => languages[db(name)?.kind ?? ""] ?? languages.postgresql!;

/** Up to 30 values that a column holds most often, asked in the language of the database. */
export function commonValues(name: string, table: string, column: string): string | null {
  const l = languageOf(name), kind = db(name)?.kind;
  if (kind === "redis") return null;
  if (kind === "mongodb") return `db.getCollection(${JSON.stringify(table)}).aggregate([{$group: {_id: ${JSON.stringify(`$${column}`)}, n: {$sum: 1}}}, {$sort: {n: -1}}, {$limit: 30}])`;
  const from = table.split(".").map((p) => l.name(p)).join(".");
  return `select ${l.name(column)}, count(*) from ${from} group by 1 order by 2 desc limit 30`;
}
