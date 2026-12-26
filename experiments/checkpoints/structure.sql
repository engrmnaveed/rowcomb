-- The made-up orchard, about 1 GB. Every value comes from a row's number, so it is the same each time.
create type grade as enum ('A', 'B', 'C');
create table rows (id int primary key, name text not null unique, planted date not null);
create table trees (id int primary key, row_id int not null references rows, kind text not null, height numeric(5,2), alive boolean not null, tags text[]);
create table harvests (id bigint primary key, tree int not null references trees, day date not null, picked_at timestamptz not null, kilos numeric(8,1) not null, grade grade not null, note text);
create table reports (id uuid primary key, tree int not null references trees, body jsonb not null, written timestamptz not null);
create table readings (station int, at timestamp, degrees real, rain double precision, primary key (station, at));
create table visits (who text, at timestamptz, seconds int);
create table everything (id uuid primary key, a smallint, b real, c double precision, d bytea, e interval, f inet, g int[], h json, i time, j char(5), k numeric, l tstzrange, m point, n text);
