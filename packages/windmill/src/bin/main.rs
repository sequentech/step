// SPDX-FileCopyrightText: 2025 Sequent Tech Inc <legal@sequentech.io>
//
// SPDX-License-Identifier: AGPL-3.0-only

// jemalloc returns freed memory to the operating system once its decay time
// (10 s by default) has passed and the worker allocates or frees memory again.
// With glibc malloc the worker's resident memory only grew after each large task
// (tally, imports): the memory had been freed, but it stayed in the many
// per-thread arenas created by the tokio and rayon threads. The defaults are kept
// on purpose; jemalloc can still be tuned at run time with `_RJEM_MALLOC_CONF`
// (the crate builds jemalloc with the `_rjem_` prefix). `background_thread:true`
// also returns the memory of an idle worker on time.
#[cfg(all(feature = "jemalloc", target_os = "linux", target_env = "gnu"))]
#[global_allocator]
static GLOBAL_ALLOCATOR: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    windmill::app::main()
}
