//! The file that a thread reads, for the one error that ends the program
//! while it does.
use alchemi_adapters::memory;
use std::cell::RefCell;

thread_local!(static FILE: RefCell<Option<String>> = const { RefCell::new(None) });

/// Let no file fill the memory of the machine.
pub fn limit_memory() {
    // SAFETY: `main` calls this first, so there is no parser and no thread yet.
    unsafe { memory::limit(end) }
}

fn end() -> ! {
    let file = FILE.with_borrow(|file| file.as_ref().map(|file| format!("{file:?}")));
    eprintln!(
        "alchemi: {} needs more than {} GiB of memory to read",
        file.as_deref().unwrap_or("a source file"),
        memory::LIMIT >> 30
    );
    std::process::exit(2)
}

/// Read one file under its name.
pub fn reading<T>(file: &str, read: impl FnOnce() -> T) -> T {
    FILE.set(Some(file.to_owned()));
    let result = read();
    FILE.set(None);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_lasts_as_long_as_its_file() {
        let name = || FILE.with_borrow(Clone::clone);
        assert_eq!(reading("a.ts", name).as_deref(), Some("a.ts"));
        assert_eq!(name(), None);
    }
}
