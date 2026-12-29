//! Several requests can want the same file at once, and DuckDB turns all but one away as soon as somebody writes. So those of this program wait
//! for their turn here: whoever comes first goes first, readers together and writers alone. What other programs do is DuckDB's own business.
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    thread::{self, ThreadId},
    time::{Duration, Instant},
};

#[derive(Default)]
struct Now {
    /// Who reads.
    reading: Vec<ThreadId>,
    writing: bool,
    waiting: VecDeque<u64>,
    next: u64,
}
#[derive(Default)]
struct File {
    now: Mutex<Now>,
    moved: Condvar,
}
impl File {
    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The turn that somebody has. It ends when this is dropped.
pub(super) struct Turn {
    file: Arc<File>,
    writes: bool,
    who: ThreadId,
}
impl Drop for Turn {
    fn drop(&mut self) {
        let mut now = self.file.now();
        if self.writes {
            now.writing = false;
        } else if let Some(i) = now.reading.iter().position(|w| *w == self.who) {
            now.reading.swap_remove(i);
        }
        self.file.moved.notify_all();
    }
}

/// Waits for a turn, at most so long.
pub(super) fn wait(path: &Path, writes: bool, most: Duration) -> Option<Turn> {
    static FILES: Mutex<Option<HashMap<PathBuf, Arc<File>>>> = Mutex::new(None);
    let file = {
        let mut files = FILES.lock().unwrap_or_else(PoisonError::into_inner);
        let files = files.get_or_insert_default();
        // Those that nobody uses any more go.
        files.retain(|_, f| Arc::strong_count(f) > 1);
        files.entry(path.canonicalize().unwrap_or(path.to_path_buf())).or_default().clone()
    };
    let end = Instant::now() + most;
    let mut now = file.now();
    let mine = now.next;
    now.next += 1;
    now.waiting.push_back(mine);
    let who = thread::current().id();
    loop {
        // Whoever reads already goes ahead. Otherwise it would wait for a writer who waits for it.
        let first = now.waiting.front() == Some(&mine) || !writes && now.reading.contains(&who);
        if first && !now.writing && (!writes || now.reading.is_empty()) {
            now.waiting.retain(|w| *w != mine);
            if writes {
                now.writing = true;
            } else {
                now.reading.push(who);
            }
            drop(now);
            // The next one may be a reader, who can go along.
            file.moved.notify_all();
            return Some(Turn { file, writes, who });
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            now.waiting.retain(|w| *w != mine);
            drop(now);
            file.moved.notify_all();
            return None;
        }
        now = file.moved.wait_timeout(now, left).unwrap_or_else(PoisonError::into_inner).0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    #[test]
    fn readers_go_together_and_writers_alone() {
        let path = Path::new("/nowhere/orchard.duckdb");
        let (reading, writing, most) = (AtomicUsize::new(0), AtomicUsize::new(0), AtomicUsize::new(0));
        std::thread::scope(|s| {
            for n in 0..24 {
                let (reading, writing, most) = (&reading, &writing, &most);
                s.spawn(move || {
                    for _ in 0..20 {
                        let writes = n % 4 == 0;
                        let turn = wait(path, writes, Duration::from_secs(20)).expect("everybody gets a turn");
                        let mine = if writes { writing } else { reading };
                        let with = mine.fetch_add(1, SeqCst) + 1;
                        if writes {
                            assert_eq!((with, reading.load(SeqCst)), (1, 0));
                        } else {
                            assert_eq!(writing.load(SeqCst), 0);
                            most.fetch_max(with, SeqCst);
                        }
                        std::thread::sleep(Duration::from_micros(200));
                        mine.fetch_sub(1, SeqCst);
                        drop(turn);
                    }
                });
            }
        });
        assert!(most.load(SeqCst) > 1, "readers don't wait for each other");
    }

    #[test]
    fn who_gives_up_is_in_nobodys_way() {
        let path = Path::new("/nowhere/other.duckdb");
        let short = Duration::from_millis(30);
        let first = wait(path, false, short).unwrap();
        assert!(wait(path, true, short).is_none(), "somebody still reads");
        let second = wait(path, false, short).expect("the one who gave up doesn't count any more");
        std::thread::scope(|s| {
            let writer = s.spawn(|| wait(path, true, Duration::from_secs(5)).is_some());
            std::thread::sleep(Duration::from_millis(100));
            assert!(s.spawn(|| wait(path, false, short).is_none()).join().unwrap(), "others wait behind the writer");
            assert!(wait(path, false, short).is_some(), "but not who reads already");
            drop((first, second));
            assert!(writer.join().unwrap());
        });
        let alone = wait(path, true, short).unwrap();
        assert!(wait(path, false, short).is_none() && wait(path, true, short).is_none());
        drop(alone);
        assert!(wait(path, false, short).is_some());
    }
}
