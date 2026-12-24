//! At the end of broken code the parser copies every way to read it, all in
//! one step. 64 KiB of `a<b,` took 4.5 GB like that, and 1 MiB about 96 GB.
//! A step can't be interrupted, so the memory of the parser needs a limit.
use std::{
    alloc::{self, Layout, handle_alloc_error},
    cell::Cell,
    ffi::c_void,
    sync::OnceLock,
};

/// What the parser may hold on one thread, and so for one text. The largest
/// real file needs 160 MiB.
pub const LIMIT: usize = 1 << 30;

static END: OnceLock<fn() -> !> = OnceLock::new();

thread_local! {
    /// What the parser took on this thread and did not give back here. A tree
    /// from another thread can make this negative.
    static HELD: Cell<isize> = const { Cell::new(0) };
}

/// Count the memory of the parser from now on. Above the limit it calls `end`,
/// which can only end the program.
///
/// # Safety
///
/// Call this once, before anything else uses the parser and before another
/// thread starts.
pub unsafe fn limit(end: fn() -> !) {
    END.get_or_init(|| end);
    // SAFETY: These four belong together, and the caller answers for the rest.
    unsafe {
        tree_sitter::set_allocator(Some(take), Some(take_zeroed), Some(resize), Some(give_back));
    }
}

/// What the parser holds on this thread, which reads one text at a time.
/// Without a limit nobody counts, and this is nothing.
pub(crate) fn held() -> usize {
    HELD.get().max(0).unsigned_abs()
}

/// The size stands in front of each block, whose alignment suits any type.
const HEAD: usize = 16;

fn layout(size: usize) -> Layout {
    let whole = size.checked_add(HEAD);
    let layout = whole.and_then(|whole| Layout::from_size_align(whole, HEAD).ok());
    layout.expect("a block of memory that is too large")
}

/// # Safety
///
/// `start` is null or has the layout for this size.
unsafe fn block(start: *mut u8, size: usize) -> *mut c_void {
    if start.is_null() {
        handle_alloc_error(layout(size));
    }
    HELD.set(HELD.get().saturating_add_unsigned(size));
    if held() > LIMIT
        && let Some(end) = END.get()
    {
        end();
    }
    // SAFETY: The layout has room for the head, aligned for a number.
    unsafe {
        start.cast::<usize>().write(size);
        start.add(HEAD).cast()
    }
}

/// Find the start of a block and its size, and count it as given back.
///
/// # Safety
///
/// The block comes from one of these functions and is still in use.
unsafe fn head(block: *mut c_void) -> (*mut u8, usize) {
    // SAFETY: Each block has its head in front of it.
    let (start, size) = unsafe {
        let start = block.cast::<u8>().sub(HEAD);
        (start, start.cast::<usize>().read())
    };
    HELD.set(HELD.get().saturating_sub_unsigned(size));
    (start, size)
}

unsafe extern "C" fn take(size: usize) -> *mut c_void {
    // SAFETY: The layout always has the size of the head.
    unsafe { block(alloc::alloc(layout(size)), size) }
}

unsafe extern "C" fn take_zeroed(count: usize, size: usize) -> *mut c_void {
    let size = count.saturating_mul(size);
    // SAFETY: The layout always has the size of the head.
    unsafe { block(alloc::alloc_zeroed(layout(size)), size) }
}

unsafe extern "C" fn resize(old: *mut c_void, size: usize) -> *mut c_void {
    // SAFETY: The parser only passes a block that it holds, or none.
    unsafe {
        if old.is_null() {
            return take(size);
        }
        let new = layout(size);
        let (start, before) = head(old);
        block(alloc::realloc(start, layout(before), new.size()), size)
    }
}

unsafe extern "C" fn give_back(old: *mut c_void) {
    if !old.is_null() {
        // SAFETY: The parser only passes a block that it holds, or none.
        unsafe {
            let (start, size) = head(old);
            alloc::dealloc(start, layout(size));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn blocks_keep_their_content_and_count_until_they_are_given_back() {
        // SAFETY: Each block is used within its size and given back once.
        unsafe {
            let zeroed = take_zeroed(3, 5).cast::<u8>();
            assert_eq!(std::slice::from_raw_parts(zeroed, 15), [0; 15]);
            zeroed.write_bytes(7, 15);
            assert_eq!(held(), 15);

            let larger = resize(zeroed.cast(), 100_000).cast::<u8>();
            assert_eq!(std::slice::from_raw_parts(larger, 15), [7; 15]);
            assert!(larger.cast::<u128>().is_aligned());
            assert_eq!(held(), 100_000);

            let (empty, new) = (take(0), resize(null_mut(), 8));
            assert!(!empty.is_null() && !new.is_null());
            assert_eq!(held(), 100_008);

            let smaller = resize(larger.cast(), 4);
            assert_eq!(std::slice::from_raw_parts(smaller.cast::<u8>(), 4), [7; 4]);
            assert_eq!(held(), 12);
            for block in [smaller, empty, new, null_mut()] {
                give_back(block);
            }
            assert_eq!(held(), 0);

            // Another thread took this one, so nothing is held here.
            let other = std::thread::spawn(|| take(8).expose_provenance());
            give_back(std::ptr::with_exposed_provenance_mut(other.join().unwrap()));
        }
        assert_eq!(held(), 0);
    }
}
