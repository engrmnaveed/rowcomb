// Small signs, drawn on a field of 16 by 16. They take the colour of the text around them.
const paths = {
  database: "M2.5 4c0-1.1 2.5-2 5.5-2s5.5.9 5.5 2-2.5 2-5.5 2-5.5-.9-5.5-2zM2.5 4v8c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2V4M2.5 8c0 1.1 2.5 2 5.5 2s5.5-.9 5.5-2",
  table: "M2 3h12v10H2zM2 6.3h12M2 9.6h12M6.5 6.3V13",
  view: "M1.5 8S4 3.8 8 3.8 14.5 8 14.5 8 12 12.2 8 12.2 1.5 8 1.5 8zM8 6a2 2 0 1 0 0 4 2 2 0 0 0 0-4z",
  collection: "M3 2.5h7l3 3v8H3zM10 2.5v3h3M5.5 8h5M5.5 10.5h5",
  keys: "M5 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6zM7.8 8H14v2.5M11.5 8v2",
  key: "M5 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6zM7.8 8H14v2.5M11.5 8v2",
  changes: "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM8 2v12M10 5.2h3.2M10 8h4M10 10.8h3.2",
  record: "M3 3.5h1M6.5 3.5H13M3 8h1M6.5 8H13M3 12.5h1M6.5 12.5H13",
  question: "M2 3h12v8H7l-3 2.8V11H2zM5 6l1.8 1.3L5 8.6M8.5 8.6H11",
  structure: "M6 2.5h4v3H6zM2 10.5h4v3H2zM10 10.5h4v3h-4zM8 5.5v2.7M4 10.5V8.2h8v2.3",
  start: "M2.5 7.5L8 2.8l5.5 4.7V13.5h-4v-3.5h-3v3.5h-4z",
  close: "M4 4l8 8M12 4l-8 8",
  plus: "M8 3v10M3 8h10",
  search: "M7 2.8a4.2 4.2 0 1 0 0 8.4 4.2 4.2 0 0 0 0-8.4zM10.2 10.2L13.5 13.5",
  filter: "M2 3h12L9.5 8.5V13l-3-1.6V8.5z",
  menu: "M2.5 4.5h11M2.5 8h11M2.5 11.5h11",
  more: "M3.4 8h.1M8 8h.1M12.5 8h.1",
  up: "M8 13V3.5M4 7.3l4-4 4 4",
  down: "M8 3v9.5M4 8.7l4 4 4-4",
  open: "M5.5 3.5L10.5 8l-5 4.5",
  opened: "M3.5 5.5L8 10.5l4.5-5",
  pin: "M6 2.5h4l-.6 4L12 9H4l2.6-2.5zM8 9v5",
  copy: "M5.5 5.5h8v8h-8zM10.5 5.5v-3h-8v8h3",
  undo: "M5.5 3L2.5 6l3 3M2.5 6h7a3.8 3.8 0 0 1 0 7.5H6",
  refresh: "M13 5.5A5.5 5.5 0 1 0 13.5 9M13.3 2.5v3.2h-3.2",
  sun: "M8 5.2a2.8 2.8 0 1 0 0 5.6 2.8 2.8 0 0 0 0-5.6zM8 1.5v1.6M8 12.9v1.6M1.5 8h1.6M12.9 8h1.6M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M12.6 3.4l-1.1 1.1M4.5 11.5l-1.1 1.1",
  moon: "M13 9.6A5.6 5.6 0 0 1 6.4 3 5.6 5.6 0 1 0 13 9.6z",
  screen: "M2 3h12v8H2zM6 13.5h4",
  run: "M4.5 3l8 5-8 5z",
  mark: "M4.5 2.5h7v11L8 10.8l-3.5 2.7z",
  save: "M8 2.5v7.5M4.8 7l3.2 3.2L11.2 7M3 13.2h10",
  columns: "M2 3h12v10H2zM6 3v10M10 3v10",
  link: "M6.5 9.5l3-3M7.5 4.8l1.4-1.4a2.6 2.6 0 0 1 3.7 3.7l-1.4 1.4M8.5 11.2l-1.4 1.4a2.6 2.6 0 0 1-3.7-3.7l1.4-1.4",
  clock: "M8 2a6 6 0 1 0 0 12A6 6 0 0 0 8 2zM8 4.8V8l2.3 1.5",
  check: "M3 8.5l3.2 3.2L13 4.8",
  warning: "M8 2.5L14.5 13.5h-13zM8 6.5v3.4M8 11.6v.1",
  trash: "M3 4.5h10M6.2 4.5v-2h3.6v2M4.3 4.5l.6 9h6.2l.6-9",
  edit: "M3 13l.7-3L10.5 3.2l2.3 2.3L6 12.3z",
  // What kind of value a column holds.
  number: "M6.2 3L5 13M11 3L9.8 13M3 6.2h10.4M2.6 9.8H13",
  text: "M3 4h10M8 4v8.8M6 12.8h4",
  time: "M2.5 3.8h11v9.7h-11zM2.5 6.8h11M5.3 2.3v2.6M10.7 2.3v2.6",
  yesno: "M5 5h6a3 3 0 0 1 0 6H5a3 3 0 0 1 0-6zM11 6.6a1.4 1.4 0 1 0 0 2.8 1.4 1.4 0 0 0 0-2.8z",
  json: "M6 3C4 3 5.2 7.4 3 8c2.2.6 1 5 3 5M10 3c2 0 .8 4.4 3 5-2.2.6-1 5-3 5",
  list: "M5 3H3v10h2M11 3h2v10h-2M6 8h.1M8 8h.1M10 8h.1",
  bytes: "M3 3.5h3v3.5H3zM9.5 3.5v3.5M12.5 3.5v3.5M3.5 9.2v3.5M6 9.2h3v3.5H6zM12 9.2v3.5",
  id: "M2.5 4h11v8h-11zM5 6.5v3M7.5 6.5v3h1.2a1.5 1.5 0 0 0 0-3z",
} as const;
export type Name = keyof typeof paths;
export const Icon = ({ name, title }: { name: Name; title?: string }) => (
  <svg class={`icon i-${name}`} viewBox="0 0 16 16" aria-hidden={title ? undefined : "true"} role={title ? "img" : undefined} aria-label={title}><path d={paths[name]} /></svg>
);

/** The sign for a table, a view, a collection or the keys of Redis. */
export const kindOfTable = (kind: string | undefined): Name => (kind === "keys" ? "keys" : kind === "collection" ? "collection" : /view/.test(kind ?? "") ? "view" : kind === "time series" ? "clock" : "table");
/** The sign for the kind of a column. */
export function kindOfColumn(kind: string | undefined): Name {
  const k = (kind ?? "").toLowerCase();
  if (/\[\]$|^array|^list|^set\b/.test(k)) return "list";
  if (/^bool|^bit\(1\)|^tinyint\(1\)/.test(k)) return "yesno";
  if (/^(small|big|medium|tiny)?int|^long|^serial|^numeric|^decimal|^real|^double|^float|^money|^oid$|^number/.test(k)) return "number";
  if (/date|time|^year|^interval/.test(k)) return "time";
  if (/json|^object$|^document|^hash/.test(k)) return "json";
  if (/^uuid|objectid/.test(k)) return "id";
  if (/blob|binary|^bytea|^bit/.test(k)) return "bytes";
  return "text";
}
