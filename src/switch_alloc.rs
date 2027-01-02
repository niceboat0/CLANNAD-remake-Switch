//! The Switch's Rust heap: small blocks from per-thread shards in front of newlib's malloc.
//!
//! newlib's malloc has one lock for the whole process. Start-up parses on three cores at once,
//! each making millions of small allocations, and every contended lock is a kernel wait:
//! the Japanese catalogue (10 MB) took 2.7 s that way. Blocks of up to 512 bytes come from
//! one of eight shards picked by the calling thread's TLS address (so threads rarely share
//! one), carved from 256 KiB chunks and recycled through per-size free lists. Larger or
//! over-aligned blocks still go to the system allocator.
//!
//! A freed block goes back to the shard that carved it, not the freeing thread's: chunks are
//! CHUNK-aligned and their first 16 bytes name the owner shard. Freeing into the caller's shard
//! moved every block a worker allocated and the main thread dropped (decoded strings, channel
//! nodes, cloned story state) onto the main thread's free lists for good, while the worker's
//! shard carved fresh chunks, so the small-block heap only ever grew over a session.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};

const CLASS: usize = 16;
const CLASSES: usize = 32;
const MAX_SMALL: usize = CLASS * CLASSES;
const CHUNK: usize = 256 << 10;
const SHARDS: usize = 8;

unsafe extern "C" {
    fn svcSleepThread(nano: i64);
}

struct Inner {
    free: [*mut u8; CLASSES],
    bump: *mut u8,
    end: *mut u8,
    /// Chunks taken from the system and bytes handed out, for the perf log.
    chunks: usize,
    live: usize,
}

/// First block of every chunk: the owner shard's index.
const HEADER: usize = CLASS;

struct Shard {
    lock: AtomicBool,
    inner: UnsafeCell<Inner>,
}

// SAFETY: `inner` is only touched while `lock` is held.
unsafe impl Sync for Shard {}

impl Shard {
    const EMPTY: Shard = Shard {
        lock: AtomicBool::new(false),
        inner: UnsafeCell::new(Inner {
            free: [null_mut(); CLASSES],
            bump: null_mut(),
            end: null_mut(),
            chunks: 0,
            live: 0,
        }),
    };

    #[inline]
    fn lock(&self) {
        while self
            .lock
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            let mut spins = 0u32;
            while self.lock.load(Ordering::Relaxed) {
                core::hint::spin_loop();
                spins += 1;
                if spins > 512 {
                    // The holder may be preempted on this core: let it run.
                    // SAFETY: plain kernel call, no pointers.
                    unsafe { svcSleepThread(0) };
                    spins = 0;
                }
            }
        }
    }

    #[inline]
    fn unlock(&self) {
        self.lock.store(false, Ordering::Release);
    }
}

pub struct NxAlloc {
    shards: [Shard; SHARDS],
}

impl NxAlloc {
    pub const fn new() -> Self {
        Self { shards: [Shard::EMPTY; SHARDS] }
    }

    /// (chunks, bytes in use) over all shards. Takes each shard lock briefly; for a log line,
    /// not for a hot path.
    pub fn stats(&self) -> (usize, usize) {
        let mut chunks = 0;
        let mut live = 0;
        for shard in &self.shards {
            shard.lock();
            // SAFETY: the shard lock is held.
            unsafe {
                let inner = &*shard.inner.get();
                chunks += inner.chunks;
                live += inner.live;
            }
            shard.unlock();
        }
        (chunks * CHUNK, live)
    }

    /// The shard whose chunk holds `ptr` (a small block from `alloc`).
    #[inline]
    fn owner(&self, ptr: *mut u8) -> &Shard {
        let base = (ptr as usize) & !(CHUNK - 1);
        // SAFETY: every small block lies in a CHUNK-aligned chunk whose header holds its shard.
        let index = unsafe { *(base as *const usize) };
        &self.shards[index % SHARDS]
    }

    #[inline]
    fn index(&self, shard: &Shard) -> usize {
        (shard as *const Shard as usize - self.shards.as_ptr() as usize) / core::mem::size_of::<Shard>()
    }

    #[inline]
    fn shard(&self) -> &Shard {
        let tls: usize;
        // SAFETY: reads the thread's own TLS region address (read-only system register).
        unsafe {
            core::arch::asm!("mrs {}, tpidrro_el0", out(reg) tls, options(nomem, nostack, preserves_flags));
        }
        // Thread-local regions are 0x200 bytes apart.
        &self.shards[(tls >> 9) % SHARDS]
    }
}

impl Default for NxAlloc {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn small(size: usize, align: usize) -> bool {
    size <= MAX_SMALL && align <= CLASS
}

#[inline]
fn class(size: usize) -> usize {
    (size.max(1) + CLASS - 1) / CLASS - 1
}

unsafe impl GlobalAlloc for NxAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !small(layout.size(), layout.align()) {
            // SAFETY: forwarded caller contract.
            return unsafe { System.alloc(layout) };
        }
        let c = class(layout.size());
        let size = (c + 1) * CLASS;
        let shard = self.shard();
        shard.lock();
        // SAFETY: the shard lock is held; blocks are at least 16 bytes and 16-aligned, so a
        // free block holds the next pointer of its list.
        let block = unsafe {
            let inner = &mut *shard.inner.get();
            let head = inner.free[c];
            if !head.is_null() {
                inner.free[c] = *(head as *mut *mut u8);
                head
            } else {
                if (inner.end as usize) - (inner.bump as usize) < size {
                    let chunk = System.alloc(Layout::from_size_align_unchecked(CHUNK, CHUNK));
                    if chunk.is_null() {
                        shard.unlock();
                        return null_mut();
                    }
                    *(chunk as *mut usize) = self.index(shard);
                    inner.chunks += 1;
                    inner.bump = chunk.add(HEADER);
                    inner.end = chunk.add(CHUNK);
                }
                let block = inner.bump;
                inner.bump = block.add(size);
                block
            }
        };
        // SAFETY: the shard lock is still held.
        unsafe { (*shard.inner.get()).live += size };
        shard.unlock();
        block
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        if !small(layout.size(), layout.align()) {
            // SAFETY: forwarded caller contract (this block came from System).
            return unsafe { System.dealloc(ptr, layout) };
        }
        let c = class(layout.size());
        let shard = self.owner(ptr);
        shard.lock();
        // SAFETY: the shard lock is held; the block is ours and at least pointer-sized.
        unsafe {
            let inner = &mut *shard.inner.get();
            *(ptr as *mut *mut u8) = inner.free[c];
            inner.free[c] = ptr;
            inner.live -= (c + 1) * CLASS;
        }
        shard.unlock();
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let was_small = small(layout.size(), layout.align());
        let now_small = small(new_size, layout.align());
        if !was_small && !now_small {
            // SAFETY: forwarded caller contract (both sizes live in System).
            return unsafe { System.realloc(ptr, layout, new_size) };
        }
        if was_small && now_small && class(layout.size()) == class(new_size) {
            return ptr;
        }
        // SAFETY: caller guarantees a valid non-zero size for this alignment.
        unsafe {
            let new_layout = Layout::from_size_align_unchecked(new_size, layout.align());
            let new = self.alloc(new_layout);
            if !new.is_null() {
                std::ptr::copy_nonoverlapping(ptr, new, layout.size().min(new_size));
                self.dealloc(ptr, layout);
            }
            new
        }
    }
}
