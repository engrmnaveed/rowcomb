//! Measures whether checkpoints by copying are quick enough. Throwaway code: nothing in Rowcomb uses it.
//!
//! `cargo run --release -- 'host=127.0.0.1 port=… user=postgres dbname=orchard_dev'`, after `seed.sh`.
//! It changes the database it is given and puts it back, so give it nothing else than the made-up orchard.
use postgres::{Client, IsolationLevel, NoTls, Transaction};
use std::{
    io::{BufRead, Read, Write},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, Instant},
};

type Any<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
const ROWS: usize = 10_000;

/// The tables in an order that respects their links, with their keys.
const TABLES: [(&str, &str); 7] = [
    ("rows", "id"),
    ("trees", "id"),
    ("harvests", "id"),
    ("reports", "id"),
    ("readings", "station, at"),
    ("visits", ""),
    ("everything", "id"),
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Pack {
    Zstd,
    Lz4,
}

struct Block {
    bytes: Vec<u8>,
    raw: usize,
    rows: usize,
    #[allow(dead_code)]
    print: blake3::Hash,
}
struct Copy {
    table: &'static str,
    blocks: Vec<Block>,
}
impl Copy {
    fn packed(&self) -> usize {
        self.blocks.iter().map(|b| b.bytes.len()).sum()
    }
    fn raw(&self) -> usize {
        self.blocks.iter().map(|b| b.raw).sum()
    }
    fn rows(&self) -> usize {
        self.blocks.iter().map(|b| b.rows).sum()
    }
}

fn open(at: &str) -> Any<Client> {
    let mut c = Client::connect(at, NoTls)?;
    c.batch_execute("set work_mem = '64MB'; set max_parallel_workers_per_gather = 2; set statement_timeout = '180s'")?;
    Ok(c)
}

fn unpack(b: &Block, how: Pack) -> Vec<u8> {
    match how {
        Pack::Zstd => zstd::bulk::decompress(&b.bytes, b.raw).unwrap(),
        Pack::Lz4 => lz4_flex::block::decompress(&b.bytes, b.raw).unwrap(),
    }
}

/// Copies one table out, sorted by its key, in blocks.
fn copy(tx: &mut Transaction, table: &'static str, key: &str, how: Pack) -> Any<Copy> {
    let order = if key.is_empty() { String::new() } else { format!(" order by {key}") };
    let mut from = tx.copy_out(&format!("copy (select * from {table}{order}) to stdout"))?;
    let (mut blocks, mut text, mut rows) = (vec![], Vec::with_capacity(4 << 20), 0);
    let mut close = |text: &mut Vec<u8>, rows: &mut usize| {
        let bytes = match how {
            Pack::Zstd => zstd::bulk::compress(text, 1).unwrap(),
            Pack::Lz4 => lz4_flex::block::compress(text),
        };
        blocks.push(Block { bytes, raw: text.len(), rows: *rows, print: blake3::hash(text) });
        text.clear();
        *rows = 0;
    };
    while from.read_until(b'\n', &mut text)? > 0 {
        rows += 1;
        if rows == ROWS || text.len() > 16 << 20 {
            close(&mut text, &mut rows);
        }
    }
    if rows > 0 {
        close(&mut text, &mut rows);
    }
    Ok(Copy { table, blocks })
}

/// Every table at one moment, over one or several connections that share the same view of the data.
fn copy_all(at: &str, how: Pack, hands: usize) -> Any<Vec<Copy>> {
    let mut first = open(at)?;
    let mut tx = first.build_transaction().isolation_level(IsolationLevel::RepeatableRead).read_only(true).start()?;
    let view: String = tx.query_one("select pg_export_snapshot()", &[])?.get(0);
    let next = std::sync::atomic::AtomicUsize::new(0);
    // The largest first, so that no connection is left alone with it at the end.
    let order = [2, 3, 4, 6, 5, 1, 0];
    let mut done: Vec<Copy> = thread::scope(|s| {
        let all: Vec<_> = (0..hands)
            .map(|_| {
                s.spawn(|| -> Any<Vec<Copy>> {
                    let mut c = open(at)?;
                    let mut tx = c.build_transaction().isolation_level(IsolationLevel::RepeatableRead).read_only(true).start()?;
                    tx.batch_execute(&format!("set transaction snapshot '{view}'"))?;
                    let mut mine = vec![];
                    while let Some(&i) = order.get(next.fetch_add(1, Relaxed)) {
                        mine.push(copy(&mut tx, TABLES[i].0, TABLES[i].1, how)?);
                    }
                    Ok(mine)
                })
            })
            .collect();
        all.into_iter().map(|h| h.join().unwrap()).collect::<Any<Vec<_>>>()
    })?
    .into_iter()
    .flatten()
    .collect();
    done.sort_by_key(|c| TABLES.iter().position(|t| t.0 == c.table));
    Ok(done)
}

/// The server's own fingerprint of every table. It is also the referee after everything was put back.
fn prints(c: &mut Client) -> Any<Vec<String>> {
    c.execute("set extra_float_digits = 1", &[])?;
    TABLES
        .iter()
        .map(|(t, _)| {
            Ok(c.query_one(&format!("select count(*) || ' ' || coalesce(sum(hashtextextended(t::text, 0)::numeric), 0) from {t} t"), &[])?
                .get(0))
        })
        .collect()
}

/// How many rows each table has, and how many of them were written by a transaction that the checkpoint couldn't see.
fn written_since(c: &mut Client, oldest: &str) -> Any<Vec<(i64, i64)>> {
    TABLES
        .iter()
        .map(|(t, _)| {
            let r = c.query_one(&format!("select count(*), count(*) filter (where age(xmin) <= age('{oldest}'::xid)) from {t}"), &[])?;
            Ok((r.get(0), r.get(1)))
        })
        .collect()
}

/// Puts everything back in one transaction. `rebuild` drops links and indexes first, and makes them again at the end.
fn put_back(at: &str, all: &[Copy], how: Pack, rebuild: bool) -> Any<()> {
    let mut c = open(at)?;
    c.batch_execute("set maintenance_work_mem = '256MB'")?;
    let mut tx = c.transaction()?;
    let (mut before, mut after) = (vec![], vec![]);
    if rebuild {
        // Links first, because they need the keys. Then keys, then the other indexes. Made again in the opposite order.
        let links = "select format('alter table %s drop constraint %I', conrelid::regclass, conname), format('alter table %s add constraint %I %s', conrelid::regclass, conname, pg_get_constraintdef(oid)), contype::text from pg_constraint where connamespace = 'public'::regnamespace and contype in ('f', 'p', 'u') order by contype <> 'f'";
        let others = "select format('drop index %s', indexrelid::regclass), pg_get_indexdef(indexrelid) from pg_index i join pg_class c on c.oid = indexrelid where c.relnamespace = 'public'::regnamespace and not exists (select from pg_constraint where conindid = indexrelid)";
        for r in tx.query(links, &[])? {
            before.push(r.get::<_, String>(0));
            after.insert(0, r.get::<_, String>(1));
        }
        for r in tx.query(others, &[])? {
            before.push(r.get(0));
            after.insert(0, r.get(1));
        }
    }
    tx.batch_execute(&before.join(";"))?;
    tx.batch_execute(&format!("truncate {}", TABLES.map(|t| t.0).join(", ")))?;
    for one in all {
        let mut into = tx.copy_in(&format!("copy {} from stdin", one.table))?;
        for b in &one.blocks {
            into.write_all(&unpack(b, how))?;
        }
        into.finish()?;
    }
    for sql in &after {
        tx.batch_execute(sql)?;
    }
    tx.commit()?;
    Ok(())
}

/// An app that writes all the time. Returns how long each write took.
fn app(at: String, stop: Arc<AtomicBool>) -> thread::JoinHandle<Vec<Duration>> {
    thread::spawn(move || {
        let mut c = Client::connect(&at, NoTls).unwrap();
        c.batch_execute("create table if not exists app_log (id bigserial primary key, what text)").unwrap();
        let mut took = vec![];
        while !stop.load(Relaxed) {
            let t = Instant::now();
            c.execute("insert into app_log (what) values ('someone picked an apple')", &[]).unwrap();
            c.execute("update trees set height = height where id = $1", &[&(1 + (took.len() as i32 * 37) % 200_000)]).unwrap();
            took.push(t.elapsed());
            thread::sleep(Duration::from_millis(5));
        }
        took
    })
}
fn spread(mut all: Vec<Duration>) -> String {
    all.sort();
    let at = |p: f64| all[((all.len() - 1) as f64 * p) as usize].as_secs_f64() * 1000.0;
    format!("{} writes: half within {:.1} ms, 99% within {:.1} ms, the slowest {:.1} ms", all.len(), at(0.5), at(0.99), at(1.0))
}

fn main() -> Any<()> {
    let at = std::env::args().nth(1).ok_or("the address of the made-up orchard, please")?;
    let runs: usize = std::env::args().nth(2).and_then(|n| n.parse().ok()).unwrap_or(1);
    let mut c = open(&at)?;
    c.batch_execute("drop table if exists app_log")?;
    c.batch_execute("vacuum analyze")?;
    let size: i64 = c.query_one("select pg_database_size(current_database())", &[])?.get(0);
    println!("{} on {}: {:.2} GB", c.query_one("show server_version", &[])?.get::<_, String>(0), std::env::consts::OS, size as f64 / 1e9);
    let truth = prints(&mut c)?;

    for run in 1..=runs {
        println!("\nRun {run}");
        let mut best = None;
        for (how, hands) in [(Pack::Lz4, 1), (Pack::Zstd, 1), (Pack::Zstd, 2)] {
            let t = Instant::now();
            let all = copy_all(&at, how, hands)?;
            let took = t.elapsed();
            let (packed, raw) =
                (all.iter().map(Copy::packed).sum::<usize>() as f64 / 1e6, all.iter().map(Copy::raw).sum::<usize>() as f64 / 1e6);
            println!("  first copy, {how:?}, {hands} connection(s): {took:.2?}, {raw:.0} MB of text kept in {packed:.0} MB");
            best = Some(all);
        }
        let all = best.unwrap();

        // The checkpoint's view: anything written by this transaction or a later one may be new to it.
        let oldest: String = c.query_one("select pg_snapshot_xmin(pg_current_snapshot())::xid::text", &[])?.get(0);

        let t = Instant::now();
        let same = prints(&mut c)?;
        println!("  is anything new? by the server's fingerprints: {:.2?}", t.elapsed());
        assert_eq!(same, truth);
        let t = Instant::now();
        let same = written_since(&mut c, &oldest)?;
        println!("  is anything new? by who wrote each row: {:.2?}", t.elapsed());
        assert!(same.iter().zip(&all).all(|(n, a)| n.0 as usize == a.rows() && n.1 == 0), "{same:?}");

        // 1% changed, some rows gone and some new.
        c.batch_execute("update harvests set kilos = kilos + 1 where id % 100 = 7; delete from harvests where id % 4200 = 11; insert into harvests select 5000000 + i, 1, date '2026-12-26', now(), 1, 'A', null from generate_series(1, 1000) i")?;
        let t = Instant::now();
        let now = written_since(&mut c, &oldest)?;
        println!("  is anything new? after 1% changed: {:.2?}, {:?} in harvests", t.elapsed(), now[2]);

        // What changed exactly: the written rows from the server, and the old ones from the blocks.
        let t = Instant::now();
        let mut new = Vec::new();
        c.copy_out(&format!("copy (select * from harvests where age(xmin) <= age('{oldest}'::xid) order by id) to stdout"))?
            .read_to_end(&mut new)?;
        let fetched = t.elapsed();
        let id = |l: &[u8]| -> i64 { std::str::from_utf8(l.split(|b| *b == b'\t').next().unwrap()).unwrap().parse().unwrap() };
        let mut written = new.split(|b| *b == b'\n').filter(|l| !l.is_empty()).peekable();
        // Only when the numbers don't add up is it worth asking for every key, to find the rows that are gone.
        let mut keys = Vec::new();
        c.copy_out("copy (select id from harvests order by id) to stdout")?.read_to_end(&mut keys)?;
        let listed = t.elapsed() - fetched;
        let mut keys = keys.split(|b| *b == b'\n').filter(|l| !l.is_empty()).map(id).peekable();
        let (mut changed, mut missing, mut old) = (0, 0, vec![]);
        for b in &all[2].blocks {
            let text = unpack(b, Pack::Zstd);
            for line in text.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                let i = id(line);
                while keys.next_if(|k| *k < i).is_some() {}
                if keys.peek() != Some(&i) {
                    missing += 1;
                    old.extend_from_slice(line);
                    old.push(b'\n');
                } else if written.peek().is_some_and(|w| id(w) == i) {
                    changed += usize::from(written.next().unwrap() != line);
                    old.extend_from_slice(line);
                    old.push(b'\n');
                }
            }
        }
        let added = written.count();
        let gone = all[2].rows() as i64 + added as i64 - now[2].0;
        println!(
            "  what changed in 4.2 million rows: {:.2?} (of it {fetched:.2?} for the written rows and {listed:.2?} for all keys): {changed} changed, {added} new, {gone} gone",
            t.elapsed()
        );
        assert_eq!(missing, gone);
        assert_eq!((changed, added, gone), (42_000, 1000, 1000), "the numbers of the statement above");

        // The plain way for comparison: read the whole table and walk both.
        let t = Instant::now();
        let mut whole = c.build_transaction().read_only(true).start()?;
        let again = copy(&mut whole, "harvests", "id", Pack::Lz4)?;
        println!("  the same by reading the whole table again: {:.2?} for {} rows", t.elapsed(), again.rows());
        drop(whole);

        // Putting back only what changed, which is what a person asks for most of the time.
        let t = Instant::now();
        let mut tx = c.transaction()?;
        tx.batch_execute("create temp table old (like harvests) on commit drop")?;
        let mut into = tx.copy_in("copy old from stdin")?;
        into.write_all(&old)?;
        into.finish()?;
        let gone = tx.execute(&format!("delete from harvests where age(xmin) <= age('{oldest}'::xid)"), &[])?;
        let back = tx.execute("insert into harvests select * from old", &[])?;
        tx.commit()?;
        println!("  only what changed put back: {:.2?} ({gone} taken out, {back} put in)", t.elapsed());
        assert_eq!(prints(&mut c)?, truth, "after putting back, the database must equal the checkpoint");

        for rebuild in [false, true] {
            // Keeping the indexes was the slow way in the first run, so once is enough.
            if !rebuild && std::env::args().nth(3).is_none() {
                continue;
            }
            c.batch_execute("delete from reports where tree % 3 = 0; truncate visits")?;
            let t = Instant::now();
            put_back(&at, &all, Pack::Zstd, rebuild)?;
            println!("  everything put back, {}: {:.2?}", if rebuild { "indexes made again" } else { "indexes kept" }, t.elapsed());
            assert_eq!(prints(&mut c)?, truth, "after putting back, the database must equal the checkpoint");
        }
        c.batch_execute("vacuum analyze")?;

        // What a busy app feels.
        let watch = |busy: bool| -> Any<String> {
            let stop = Arc::new(AtomicBool::new(false));
            let hand = app(at.clone(), stop.clone());
            if busy {
                copy_all(&at, Pack::Zstd, 2).map(drop)?
            } else {
                thread::sleep(Duration::from_secs(4))
            }
            stop.store(true, Relaxed);
            Ok(spread(hand.join().unwrap()))
        };
        println!("  an app that writes, left alone: {}", watch(false)?);
        println!("  an app that writes, during a copy: {}", watch(true)?);
        c.batch_execute("drop table app_log")?;
    }
    Ok(())
}
