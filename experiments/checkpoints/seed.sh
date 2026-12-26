#!/usr/bin/env bash
# Fills the orchard in the container named on the command line. The tables don't depend on each other while they are filled.
set -euo pipefail
cd "$(dirname "$0")"
box=${1:?the name of a container that was started for this}
case $box in rowcomb-test-*) ;; *) echo "only a container named rowcomb-test-…" >&2; exit 2 ;; esac
q() { docker exec -i "$box" psql -h 127.0.0.1 -U postgres -d orchard_dev -v ON_ERROR_STOP=1 -qX "$@"; }
q < structure.sql
q -c "insert into rows select i, 'Row ' || i, date '1990-01-01' + i from generate_series(1, 2000) i"
q -c "insert into trees select i, 1 + i % 2000, (array['Apple','Pear','Quince','Plum'])[1 + i % 4], (i % 900) / 100.0, i % 97 <> 0, case when i % 3 = 0 then array['old', 'north, side', null] end from generate_series(1, 200000) i"
q -c "set session_replication_role = replica; insert into harvests select i, 1 + (i * 7919) % 200000, date '2015-01-01' + (i / 1000)::int, timestamptz '2015-01-01 06:00Z' + i * interval '86 seconds', (hashint8(i) & 1023) / 10.0, (array['A','B','C'])[1 + i % 3]::grade, case when i % 5 = 0 then E'Picked in the rain,\n' || md5(i::text) end from generate_series(1, 4200000::bigint) i" &
q -c "set session_replication_role = replica; insert into reports select md5('r' || i)::uuid, 1 + i % 200000, jsonb_build_object('title', 'Report ' || i, 'pages', i % 40, 'text', (select string_agg(md5(i::text || j), ' ') from generate_series(1, 90) j)), timestamptz '2020-01-01Z' + i * interval '1 hour' from generate_series(1, 60000) i" &
q -c "insert into readings select i % 50, timestamp '2024-01-01' + (i / 50) * interval '1 minute', (hashint4(i) & 511) / 16.0, sqrt(i) from generate_series(1, 1500000) i" &
q -c "insert into visits select 'visitor ' || i % 5000, timestamptz '2025-01-01Z' + i * interval '9 seconds', i % 3600 from generate_series(1, 800000) i" &
q -c "insert into everything select md5('e' || i)::uuid, i % 30000, i / 7.0, i / 3.0, decode(md5(i::text), 'hex'), i * interval '1 second', ('10.0.' || i % 256 || '.1')::inet, array[i, null, i + 1], json_build_object('n', i, 'tab', E'\t'), time '00:00' + i * interval '1 second', 'ab', case when i % 11 = 0 then 'NaN' else i ^ 1.5 end, tstzrange(timestamptz '2020-01-01Z', timestamptz '2020-01-01Z' + i * interval '1 second'), point(i, -i), case i % 4 when 0 then '' when 1 then null when 2 then E'back\\\\slash \\\\N' else 'Äpfel 🍎' end from generate_series(1, 100000) i" &
wait
q < after.sql
q -Atc "select pg_size_pretty(pg_database_size(current_database())), pg_database_size(current_database())"
q -Atc "select relname, pg_size_pretty(pg_total_relation_size(oid)), pg_size_pretty(pg_table_size(oid)) from pg_class where relkind = 'r' and relnamespace = 'public'::regnamespace order by pg_total_relation_size(oid) desc"
