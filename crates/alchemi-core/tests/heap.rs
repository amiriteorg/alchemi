//! Compare the counted bytes with what a program really asks for.
use alchemi_core::heap::Heap;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

thread_local!(static LIVE: Cell<usize> = const { Cell::new(0) });

struct Counting;

// SAFETY: Every call reaches the system allocator unchanged.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.set(LIVE.get().wrapping_add(layout.size()));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, place: *mut u8, layout: Layout) {
        LIVE.set(LIVE.get().wrapping_sub(layout.size()));
        unsafe { System.dealloc(place, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The counted bytes are never below the real ones and at most this many times more.
fn close<T: Heap>(most: usize, build: impl FnOnce() -> T) {
    let before = LIVE.get();
    let value = build();
    let real = LIVE.get().wrapping_sub(before);
    let counted = value.heap();
    assert!(
        (real..=most * real).contains(&counted),
        "counted {counted} bytes of {real}"
    );
}

#[test]
fn counted_bytes_are_never_below_the_allocated_ones() {
    let name = |n: usize| "n".repeat(n % 90);
    close(2, || "x".repeat(100_000));
    close(2, || (0..3000).map(name).collect::<Vec<_>>());
    close(2, || Vec::<usize>::with_capacity(5000));
    close(2, || vec![Some((name(40), vec![true; 9])); 500]);
    for count in [0, 1, 5, 6, 10, 11, 12, 67, 5000] {
        // The count of a tree does not show how full its nodes are. Filled at
        // once they are full, and one by one about half.
        let most = if count <= 10 { 2 } else { 7 };
        close(most, || (0..count).collect::<BTreeSet<usize>>());
        close(most, || {
            (0..count).fold(BTreeSet::new(), |mut set, n| {
                set.insert(n);
                set
            })
        });
        close(most, || {
            (0..count).fold(BTreeMap::new(), |mut map, n| {
                map.insert((n * 7919 % 5003).to_string(), vec![name(n)]);
                map
            })
        });
        close(most, || {
            let mut map: BTreeMap<_, _> = (0..count).map(|n| (n, name(n))).collect();
            map.retain(|n, _| n % 3 == 0);
            map
        });
    }
}
