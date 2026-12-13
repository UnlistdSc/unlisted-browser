//! Diagnostics only (`alloc-stats` Cargo feature, off by default and never in shipped builds):
//! counts the live bytes of every Rust heap allocation in this DLL by the kind of thread that
//! made it and logs the totals to `veil.log` every 5 s (`veil::alloc_stats`, warn level). With
//! `VEIL_ALLOC_TRACE=<file>` every allocation of 1 MiB or more is appended to that local file
//! with its size and a backtrace. Used to attribute the browser process's memory
//! (docs/PERFORMANCE.md, 2026-12-11). Nothing leaves the machine.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicIsize, Ordering};

/// Thread classes. "other" is every thread Rust did not start: the GPUI UI thread (the
/// bootstrap's main thread), CEF's threads and the Windows thread pool GPUI runs background
/// tasks on.
const CLASSES: [&str; 3] = ["other", "rust-named", "filter-load"];
static LIVE: [AtomicIsize; 3] = [const { AtomicIsize::new(0) }; 3];
static COUNT: [AtomicIsize; 3] = [const { AtomicIsize::new(0) }; 3];

thread_local! {
    /// 255 = not known yet, 254 = being computed (allocations meanwhile count as "other").
    static CLASS: Cell<u8> = const { Cell::new(255) };
    /// Set while a large allocation is being traced (the trace itself allocates).
    static TRACING: Cell<bool> = const { Cell::new(false) };
}

fn class() -> u8 {
    CLASS
        .try_with(|c| match c.get() {
            255 => {
                c.set(254);
                let k = match std::thread::current().name() {
                    Some("veil-filter-load") => 2,
                    Some(_) => 1,
                    None => 0,
                };
                c.set(k);
                k
            }
            254 => 0,
            k => k,
        })
        .unwrap_or(0)
}

/// Appends size, thread class and a backtrace of an allocation >= 1 MiB to `VEIL_ALLOC_TRACE`.
fn trace_large(size: usize, class: u8) {
    let _ = TRACING.try_with(|busy| {
        if busy.replace(true) {
            return;
        }
        if let Some(path) = std::env::var_os("VEIL_ALLOC_TRACE") {
            let bt = std::backtrace::Backtrace::force_capture();
            let entry = format!("=== {size} bytes class={}\n{bt}\n", CLASSES[class as usize]);
            if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                use std::io::Write;
                let _ = file.write_all(entry.as_bytes());
            }
        }
        busy.set(false);
    });
}

/// The counting allocator (wraps the system heap).
pub struct Counting;

/// Bytes in front of every block: byte 0 holds the class that allocated it.
fn header(layout: &Layout) -> usize {
    layout.align().max(16)
}

fn full_layout(layout: &Layout) -> Option<Layout> {
    Layout::from_size_align(layout.size().checked_add(header(layout))?, layout.align().max(16)).ok()
}

// SAFETY: forwards to the system allocator with a header that keeps the caller's alignment; the
// returned pointer is `header` bytes into a block of `size + header` bytes, and `dealloc` /
// `realloc` undo exactly that offset with the same layout.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let Some(full) = full_layout(&layout) else { return std::ptr::null_mut() };
        // SAFETY: `full` has a non-zero size (header >= 16).
        let p = unsafe { System.alloc(full) };
        if p.is_null() {
            return p;
        }
        let k = class();
        if layout.size() >= 1 << 20 {
            trace_large(layout.size(), k);
        }
        // SAFETY: the block is at least 16 bytes long; byte 0 is ours.
        unsafe { *p = k };
        LIVE[k as usize].fetch_add(layout.size() as isize, Ordering::Relaxed);
        COUNT[k as usize].fetch_add(1, Ordering::Relaxed);
        // SAFETY: `header(&layout)` < `full.size()`, inside the block.
        unsafe { p.add(header(&layout)) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: `ptr` came from `alloc` with this layout, so the block starts `header` bytes
        // earlier and its first byte holds the class.
        let p = unsafe { ptr.sub(header(&layout)) };
        // SAFETY: as above.
        let k = unsafe { *p } as usize;
        LIVE[k].fetch_sub(layout.size() as isize, Ordering::Relaxed);
        COUNT[k].fetch_sub(1, Ordering::Relaxed);
        if let Some(full) = full_layout(&layout) {
            // SAFETY: same pointer and layout as the system allocation.
            unsafe { System.dealloc(p, full) };
        }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        // SAFETY: the caller guarantees `new_size` is valid for `layout.align()`.
        let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };
        // SAFETY: non-zero size, valid layout.
        let n = unsafe { self.alloc(new_layout) };
        if !n.is_null() {
            // SAFETY: both blocks are valid for the smaller size and do not overlap.
            unsafe { std::ptr::copy_nonoverlapping(ptr, n, layout.size().min(new_size)) };
            // SAFETY: `ptr` was allocated by `alloc` with `layout`.
            unsafe { self.dealloc(ptr, layout) };
        }
        n
    }
}

/// Logs live bytes per thread class every 5 s (browser process only).
pub fn start_logging() {
    let _ = std::thread::Builder::new().name("veil-alloc-stats".into()).spawn(|| {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(5));
            let mut line = String::new();
            let mut total = 0isize;
            for (i, name) in CLASSES.iter().enumerate() {
                let b = LIVE[i].load(Ordering::Relaxed);
                total += b;
                line.push_str(&format!(" {name}={:.2}MB/{}", b as f64 / 1048576.0, COUNT[i].load(Ordering::Relaxed)));
            }
            tracing::warn!(target: "veil::alloc_stats", "rust heap live total={:.2}MB{line}", total as f64 / 1048576.0);
        }
    });
}
