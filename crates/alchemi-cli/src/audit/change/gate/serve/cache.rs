//! Keep the most recently used values within a limit in bytes. A value is read
//! once, no matter how many threads ask for it at the same time.
use alchemi_core::heap::Heap;
use anyhow::{Result, anyhow};
use serde::Serialize;
use std::{
    collections::HashMap,
    hash::Hash,
    mem::size_of,
    sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError},
};

/// Empty while the first thread reads the value. Nothing in it if that failed.
type Slot<V> = Arc<OnceLock<Option<Arc<V>>>>;

struct Entry<V> {
    slot: Slot<V>,
    used: u64,
    /// Zero until the value counts toward the limit.
    bytes: usize,
}

impl<V> Entry<V> {
    /// Nobody works with the value or waits for it. A thread can only get hold
    /// of the slot while it has the lock on all entries.
    fn idle(&self) -> bool {
        let value = self.slot.get().and_then(Option::as_ref);
        Arc::strong_count(&self.slot) == 1 && value.is_some_and(|v| Arc::strong_count(v) == 1)
    }
}

#[derive(Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Stats {
    cap_bytes: usize,
    bytes: usize,
    peak_bytes: usize,
    bases: usize,
    /// Requests that used a base that another one read.
    hits: usize,
    /// Bases read from Git.
    misses: usize,
    evictions: usize,
    /// Bases that did not fit. Only the requests that waited for them used them.
    unkept: usize,
}

struct State<K, V> {
    entries: HashMap<K, Entry<V>>,
    clock: u64,
    stats: Stats,
}

pub(super) struct Cache<K, V> {
    state: Mutex<State<K, V>>,
    /// One value is read at a time, since it does not count before it is complete.
    reading: Mutex<()>,
}

/// A thread that failed left nothing half done behind these locks.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl<K: Clone + Eq + Hash, V: Heap> Cache<K, V> {
    pub fn new(cap_bytes: usize) -> Self {
        let stats = Stats {
            cap_bytes,
            ..Default::default()
        };
        Self {
            state: Mutex::new(State {
                entries: HashMap::new(),
                clock: 0,
                stats,
            }),
            reading: Mutex::new(()),
        }
    }

    pub fn stats(&self) -> Stats {
        lock(&self.state).stats.clone()
    }

    pub fn get(&self, key: &K, read: impl FnOnce() -> Result<V>) -> Result<Arc<V>> {
        let slot = self.slot(key);
        let mut problem = anyhow!("another request could not read this base");
        let mut found = true;
        // Others wait here. If this thread panics, one of them reads the value.
        let value = slot.get_or_init(|| {
            found = false;
            let turn = lock(&self.reading);
            let value = read().map(Arc::new).map_err(|e| problem = e).ok();
            drop(turn);
            self.keep(key, value.as_deref());
            value
        });
        let value = value.clone().ok_or(problem)?;
        if found {
            lock(&self.state).stats.hits += 1;
        }
        Ok(value)
    }

    fn slot(&self, key: &K) -> Slot<V> {
        let state = &mut *lock(&self.state);
        state.clock += 1;
        let entry = state.entries.entry(key.clone()).or_insert_with(|| Entry {
            slot: Slot::default(),
            used: 0,
            bytes: 0,
        });
        entry.used = state.clock;
        entry.slot.clone()
    }

    /// Count a new value toward the limit or forget it.
    fn keep(&self, key: &K, value: Option<&V>) {
        let bytes = value.map(|value| size_of::<V>() + value.heap());
        let state = &mut *lock(&self.state);
        state.stats.misses += 1;
        match bytes {
            Some(bytes) if state.room(bytes) => {
                state.stats.bytes += bytes;
                state.stats.peak_bytes = state.stats.peak_bytes.max(state.stats.bytes);
                state.stats.bases += 1;
                if let Some(entry) = state.entries.get_mut(key) {
                    entry.bytes = bytes;
                }
            }
            _ => {
                state.stats.unkept += usize::from(bytes.is_some());
                state.entries.remove(key);
            }
        }
    }
}

impl<K: Clone + Eq + Hash, V> State<K, V> {
    /// Drop the longest unused values until this many bytes fit. Memory that
    /// somebody still works with would not become free.
    fn room(&mut self, bytes: usize) -> bool {
        if bytes > self.stats.cap_bytes {
            return false;
        }
        while self.stats.bytes + bytes > self.stats.cap_bytes {
            let idle = self.entries.iter().filter(|(_, entry)| entry.idle());
            let Some((key, _)) = idle.min_by_key(|(_, entry)| entry.used) else {
                return false;
            };
            let key = key.clone();
            if let Some(entry) = self.entries.remove(&key) {
                self.stats.bytes -= entry.bytes;
                self.stats.bases -= 1;
                self.stats.evictions += 1;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;
    use std::{
        panic::{AssertUnwindSafe, catch_unwind},
        sync::{
            Barrier,
            atomic::{AtomicUsize, Ordering},
        },
        thread,
    };

    const ONE: usize = 24 + 1024;

    fn text(name: &str) -> Result<String> {
        let mut text = String::with_capacity(1000);
        text.push_str(name);
        Ok(text)
    }

    fn unread() -> Result<String> {
        panic!("read again")
    }

    #[test]
    fn the_longest_unused_value_goes_first_and_the_limit_holds() {
        let cache = Cache::new(2 * ONE);
        for name in ["a", "b", "a", "c"] {
            assert_eq!(*cache.get(&name, || text(name)).unwrap(), name);
        }
        assert_eq!(*cache.get(&"a", unread).unwrap(), "a");
        let stats = cache.stats();
        assert_eq!((stats.bytes, stats.peak_bytes), (2 * ONE, 2 * ONE));
        assert_eq!((stats.bases, stats.evictions), (2, 1));
        assert_eq!((stats.hits, stats.misses), (2, 3));
        assert_eq!(*cache.get(&"b", || text("b")).unwrap(), "b");
        assert_eq!(cache.stats().misses, 4);
    }

    #[test]
    fn a_value_in_use_stays_and_one_that_does_not_fit_is_not_kept() {
        let cache = Cache::new(2 * ONE);
        let first = cache.get(&"a", || text("a")).unwrap();
        let second = cache.get(&"b", || text("b")).unwrap();
        // Dropping either would free nothing.
        assert_eq!(*cache.get(&"c", || text("c")).unwrap(), "c");
        assert_eq!((cache.stats().bases, cache.stats().unkept), (2, 1));
        drop(first);
        assert_eq!(*cache.get(&"c", || text("c")).unwrap(), "c");
        assert_eq!(cache.stats().evictions, 1);
        assert_eq!(*cache.get(&"b", unread).unwrap(), "b");
        drop(second);
        // One that never fits does not push the others out.
        let huge = || Ok(String::with_capacity(3 * ONE));
        cache.get(&"huge", huge).unwrap();
        assert_eq!((cache.stats().bases, cache.stats().unkept), (2, 2));
        assert_eq!(cache.stats().peak_bytes, 2 * ONE);
    }

    #[test]
    fn the_peak_stays_when_the_size_falls() {
        let cache = Cache::new(3 * ONE);
        let large = || Ok(String::with_capacity(2000));
        cache.get(&"large", large).unwrap();
        cache.get(&"a", || text("a")).unwrap();
        let peak = cache.stats().bytes;
        assert!(peak > 2 * ONE);
        cache.get(&"b", || text("b")).unwrap();
        let stats = cache.stats();
        assert_eq!((stats.bytes, stats.peak_bytes), (2 * ONE, peak));
    }

    #[test]
    fn many_threads_wait_for_one_reading() {
        let cache = Cache::new(ONE);
        let (all, read) = (Barrier::new(8), AtomicUsize::new(0));
        thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    all.wait();
                    let value = cache.get(&0, || {
                        read.fetch_add(1, Ordering::Relaxed);
                        text("x")
                    });
                    assert_eq!(*value.unwrap(), "x");
                });
            }
        });
        assert_eq!(read.into_inner(), 1);
        assert_eq!((cache.stats().hits, cache.stats().misses), (7, 1));
    }

    #[test]
    fn a_failure_frees_the_key_for_the_next_request() {
        let cache = Cache::new(ONE);
        let failed = cache.get(&0, || bail!("no such commit")).unwrap_err();
        assert_eq!(failed.to_string(), "no such commit");
        let panicked = catch_unwind(AssertUnwindSafe(|| cache.get(&0, unread)));
        assert!(panicked.is_err());
        assert_eq!(*cache.get(&0, || text("x")).unwrap(), "x");
        assert_eq!(cache.stats().bases, 1);
    }

    #[test]
    fn somebody_who_waited_reads_the_value_after_a_panic() {
        let cache = Cache::new(ONE);
        let started = Barrier::new(2);
        thread::scope(|scope| {
            let first = scope.spawn(|| {
                cache.get(&0, || {
                    started.wait();
                    thread::sleep(std::time::Duration::from_millis(50));
                    unread()
                })
            });
            started.wait();
            assert_eq!(*cache.get(&0, || text("x")).unwrap(), "x");
            assert!(first.join().is_err());
        });
    }
}
