//! How many bytes a value keeps on the heap. The number decides what fits into
//! a memory limit, so it is never lower than what common allocators use.
use std::{
    collections::{BTreeMap, BTreeSet},
    mem::size_of,
};

pub trait Heap {
    fn heap(&self) -> usize;
}

/// Count every field of a struct. A field that is not listed does not compile.
#[macro_export]
macro_rules! heap {
    ($type:ty { $($field:ident),+ }) => {
        impl $crate::heap::Heap for $type {
            fn heap(&self) -> usize {
                let Self { $($field),+ } = self;
                0 $(+ $crate::heap::Heap::heap($field))+
            }
        }
    };
}

/// Allocators add a header or round up to one of a few sizes, with four to
/// eight steps between two powers of two.
fn block(bytes: usize) -> usize {
    if bytes == 0 {
        return 0;
    }
    let bytes = bytes + 8;
    bytes.next_multiple_of((bytes.next_power_of_two() / 8).max(16))
}

/// A node of a standard tree map has room for eleven entries, and every node
/// but the root holds five or more. So up to ten entries take a single node.
/// Links take 16 bytes, and 112 in a node that has others below it.
fn nodes(entries: usize, entry: usize) -> usize {
    match entries {
        0 => 0,
        1..=10 => block(11 * entry + 16),
        _ => ((entries - 1) / 5 + 1) * block(11 * entry + 112),
    }
}

macro_rules! flat {
    ($($type:ty),+) => {
        $(impl Heap for $type {
            fn heap(&self) -> usize {
                0
            }
        })+
    };
}

flat!(bool, usize, crate::audit::Priority, crate::Severity);

impl Heap for String {
    fn heap(&self) -> usize {
        block(self.capacity())
    }
}

impl<T: Heap> Heap for Option<T> {
    fn heap(&self) -> usize {
        self.as_ref().map_or(0, Heap::heap)
    }
}

impl<T: Heap> Heap for Box<T> {
    fn heap(&self) -> usize {
        block(size_of::<T>()) + (**self).heap()
    }
}

impl<A: Heap, B: Heap> Heap for (A, B) {
    fn heap(&self) -> usize {
        self.0.heap() + self.1.heap()
    }
}

impl<T: Heap> Heap for Vec<T> {
    fn heap(&self) -> usize {
        block(self.capacity() * size_of::<T>()) + self.iter().map(Heap::heap).sum::<usize>()
    }
}

impl<T: Heap> Heap for BTreeSet<T> {
    fn heap(&self) -> usize {
        nodes(self.len(), size_of::<T>()) + self.iter().map(Heap::heap).sum::<usize>()
    }
}

impl<K: Heap, V: Heap> Heap for BTreeMap<K, V> {
    fn heap(&self) -> usize {
        let held: usize = self.iter().map(|(k, v)| k.heap() + v.heap()).sum();
        nodes(self.len(), size_of::<K>() + size_of::<V>()) + held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Row {
        name: String,
        lines: Vec<usize>,
    }
    heap!(Row { name, lines });

    #[test]
    fn a_value_counts_all_that_it_keeps() {
        assert_eq!([0, 1, 24, 100, 1000].map(block), [0, 16, 32, 112, 1024]);
        assert_eq!(block(1025), 1280);
        assert_eq!(String::with_capacity(100).heap(), block(100));
        assert_eq!((None::<String>, true).heap(), 0);
        assert_eq!(Box::new(vec![1, 2, 3]).heap(), 32 + 32);
        let row = || Row {
            name: "x".repeat(40),
            lines: vec![1, 2, 3],
        };
        assert_eq!(row().heap(), 48 + 32);
        let map: BTreeMap<_, _> = (0..1000).map(|n: usize| (n, row())).collect();
        let entries = 1000 * (size_of::<usize>() + size_of::<Row>());
        assert!((entries + 80_000..3 * entries + 80_000).contains(&map.heap()));
        assert_eq!(BTreeMap::<String, String>::new().heap(), 0);
    }
}
