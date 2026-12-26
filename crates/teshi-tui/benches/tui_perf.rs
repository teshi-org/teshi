//! Standalone headless TUI performance benchmark with exact per-frame
//! heap allocation counting.
//!
//! Run with:
//! `CARGO_PROFILE_BENCH_LTO=false cargo bench -p teshi-tui --features bench --bench tui_perf`

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicU64, Ordering};

use teshi_tui::perf_bench::{AllocSnapshot, run_all_benchmarks};

struct CountingAlloc;

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        ALLOC_BYTES.fetch_add(new_size as u64, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn sample_alloc() -> AllocSnapshot {
    AllocSnapshot {
        allocs: ALLOC_COUNT.load(Ordering::Relaxed),
        bytes: ALLOC_BYTES.load(Ordering::Relaxed),
    }
}

fn main() {
    let results = run_all_benchmarks(sample_alloc);
    println!(
        "| {:<52} | {:>8} | {:>8} | {:>8} | {:>8} | {:>10} | {:>11} | Notes |",
        "Benchmark", "p50 (us)", "p95 (us)", "p99 (us)", "max (us)", "allocs/op", "bytes/op"
    );
    println!(
        "|{:-<54}|{:-<10}|{:-<10}|{:-<10}|{:-<10}|{:-<12}|{:-<13}|-------|",
        "", "", "", "", "", "", ""
    );
    for r in &results {
        println!(
            "| {:<52} | {:>8.1} | {:>8.1} | {:>8.1} | {:>8.1} | {:>10.1} | {:>11.0} | {} |",
            r.name, r.p50_us, r.p95_us, r.p99_us, r.max_us, r.allocs_per_op, r.bytes_per_op, r.note
        );
    }
}
