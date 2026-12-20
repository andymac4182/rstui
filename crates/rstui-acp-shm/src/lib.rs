//! Shared-memory SPSC transport for rstui-acp plugins ([ADR 0016]).
//!
//! Two processes `mmap` one `MAP_SHARED` tmpfile holding two single-
//! producer/single-consumer byte rings (one per direction) and a small
//! control header. A message is `[u32 little-endian length][bytes]`.
//!
//! Latency comes from **scoped adaptive spin**: a reader hot-spins a
//! bounded *stay-hot* window (covering an active request/response
//! exchange — flat sub-µs, see ADR 0016 evidence), then **parks** on a
//! POSIX named semaphore (≈0 % CPU while idle). A coarse watchdog thread
//! makes a hard peer-crash or orphaning recoverable without `prctl`,
//! `kqueue`, or `sem_timedwait`, so the exact same code runs on Linux
//! (CI) and macOS (dev).
//!
//! This is the **single sanctioned `unsafe` crate** (see `Cargo.toml`):
//! every `unsafe` block has a `SAFETY:` note; no other workspace crate
//! gains `unsafe`.
//!
//! [ADR 0016]: https://github.com/andymac4182/rstui/blob/main/docs/adr/0016-shared-memory-plugin-transport.md

use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::io::AsRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::task::{Wake, Waker};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Control header size (one page): plenty for the magic/closed/ready
/// words plus each ring's head/tail/park on its own cache line.
const HDR: usize = 4096;
/// Per-direction ring capacity (1 MiB, power of two). Plugin control
/// messages are tens of bytes; this absorbs large `ui/panel` bursts
/// without ever hitting back-pressure in practice.
const CAP: usize = 1 << 20;
const MASK: u64 = (CAP as u64) - 1;
/// Total mapping size: header + both ring data regions.
const SIZE: usize = HDR + 2 * CAP;

// Header field offsets (8-byte aligned; rings spaced one cache line
// apart so the two directions never false-share).
const O_MAGIC: usize = 0;
const O_CLOSED: usize = 8;
const O_READY: usize = 16;
const O_A_HEAD: usize = 64;
const O_A_TAIL: usize = 128;
const O_A_PARK: usize = 192;
const O_B_HEAD: usize = 256;
const O_B_TAIL: usize = 320;
const O_B_PARK: usize = 384;
const O_A_DATA: usize = HDR;
const O_B_DATA: usize = HDR + CAP;

const MAGIC: u64 = 0x7273_7475_5f73_686d; // "rstu_shm"

/// How long a reader stays hot-spinning before parking. Any exchange
/// with gaps shorter than this never parks → flat sub-µs (ADR 0016).
const STAY_HOT: Duration = Duration::from_micros(200);
/// Watchdog tick. `closed` is checked every tick (so channel teardown —
/// `Drop` joins the watchdog — completes within one tick), while the
/// coarser orphan check runs every [`ORPHAN_TICKS`] ticks. Negligible
/// CPU; only an error/teardown path.
const WATCHDOG: Duration = Duration::from_millis(10);
/// Orphan (`getppid` changed) is checked every Nth [`WATCHDOG`] tick
/// (~250 ms) — coarse is fine for a crash path.
const ORPHAN_TICKS: u32 = 25;

/// One ring's control offsets + data window.
#[derive(Clone, Copy)]
struct Ring {
    head: usize,
    tail: usize,
    park: usize,
    data: usize,
}

const RING_A: Ring = Ring {
    head: O_A_HEAD,
    tail: O_A_TAIL,
    park: O_A_PARK,
    data: O_A_DATA,
};
const RING_B: Ring = Ring {
    head: O_B_HEAD,
    tail: O_B_TAIL,
    park: O_B_PARK,
    data: O_B_DATA,
};

/// FNV-1a of the path → short, collision-resilient POSIX semaphore names
/// (macOS caps names at ~31 chars, so keep them tiny).
fn sem_names(path: &str) -> (CString, CString) {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in path.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    let h = (h as u32) ^ ((h >> 32) as u32);
    (
        CString::new(format!("/r{h:08x}a")).expect("nul-free"),
        CString::new(format!("/r{h:08x}b")).expect("nul-free"),
    )
}

// Keep an open POSIX semaphore alive for the channel, watchdog and
// optional app waker. A delayed wake can outlive both the mapping and
// the file name. This handle has no access to either one.
struct Signal {
    handle: *mut libc::sem_t,
    probe: AtomicBool,
}

// SAFETY: POSIX named semaphore handles support concurrent waits and
// posts from different threads. No code dereferences this pointer. The
// shared owner closes it exactly once, after all users have released it.
unsafe impl Send for Signal {}
// SAFETY: the only operations shared between threads are sem_post,
// sem_wait, sem_trywait and access to an atomic flag. All are thread-safe.
unsafe impl Sync for Signal {}

impl Drop for Signal {
    fn drop(&mut self) {
        // SAFETY: this instance owns one successful sem_open. No other
        // reference to the instance can survive the last Arc.
        unsafe {
            libc::sem_close(self.handle);
        }
    }
}

impl Signal {
    fn post(&self) {
        // SAFETY: the handle stays open while the signal is borrowed.
        unsafe {
            libc::sem_post(self.handle);
        }
    }
}

impl Wake for Signal {
    fn wake(self: Arc<Self>) {
        self.post();
    }
    fn wake_by_ref(self: &Arc<Self>) {
        self.post();
    }
}

fn sem_open(name: &CString) -> io::Result<Arc<Signal>> {
    // SAFETY: `name` is a valid NUL-terminated C string for the call's
    // duration; O_CREAT is idempotent (both peers open the same named
    // semaphore), initial value 0.
    let s = unsafe {
        libc::sem_open(
            name.as_ptr(),
            libc::O_CREAT,
            0o600 as libc::c_uint,
            0 as libc::c_uint,
        )
    };
    if s == libc::SEM_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(Arc::new(Signal {
        handle: s,
        probe: AtomicBool::new(false),
    }))
}

/// One end of a bidirectional shared-memory message channel.
///
/// [`ShmChannel::create`] makes the segment (the host); [`ShmChannel::open`]
/// attaches to it (the plugin). Both then use [`send`](Self::send) /
/// [`recv`](Self::recv). The wire payload is opaque bytes — the SDK layers
/// JSON-RPC framing on top, exactly as for the pipe/socket transports.
pub struct ShmChannel {
    base: *mut u8,
    creator: bool,
    path: String,
    name_a: CString,
    name_b: CString,
    /// Semaphore the *peer reading our TX ring* parks on (we post it).
    sem_tx: Arc<Signal>,
    /// Semaphore we park on, waiting on our RX ring (peer posts it).
    sem_rx: Arc<Signal>,
    tx: Ring,
    rx: Ring,
    _file: File,
    watchdog: Option<JoinHandle<()>>,
}

// The raw pointers address process-shared memory used single-threaded by
// the owning end (serve loop), with the watchdog touching only the
// `closed` word via a separately-passed address. Not auto-Send/Sync.
impl ShmChannel {
    fn at(&self, off: usize) -> &AtomicU64 {
        // SAFETY: `off` is a fixed, 8-byte-aligned header offset < HDR <
        // SIZE; `base` is a page-aligned live mapping of length SIZE for
        // `self`'s lifetime (munmap happens in Drop after the watchdog
        // joins). `AtomicU64` over `MAP_SHARED` memory is valid for
        // cross-process synchronisation on a single host.
        unsafe { &*(self.base.add(off).cast::<AtomicU64>()) }
    }

    fn map(path: &str, creator: bool) -> io::Result<(File, *mut u8)> {
        let file = if creator {
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(path)?;
            f.set_len(SIZE as u64)?;
            f
        } else {
            // The creator may not have sized the file yet — wait briefly.
            let start = Instant::now();
            loop {
                if let Ok(f) = OpenOptions::new().read(true).write(true).open(path) {
                    if f.metadata().map(|m| m.len()).unwrap_or(0) == SIZE as u64 {
                        break f;
                    }
                }
                if start.elapsed() > Duration::from_secs(5) {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "shm segment did not appear",
                    ));
                }
                std::thread::sleep(Duration::from_micros(200));
            }
        };
        // SAFETY: fd is valid and the file is exactly SIZE bytes;
        // PROT_READ|WRITE + MAP_SHARED is the documented mmap contract;
        // null hint lets the kernel choose the address.
        let p = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                SIZE,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                file.as_raw_fd(),
                0,
            )
        };
        if p == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        Ok((file, p.cast::<u8>()))
    }

    fn finish(base: *mut u8, creator: bool, path: &str, file: File) -> io::Result<Self> {
        let (name_a, name_b) = sem_names(path);
        let sem_a = sem_open(&name_a)?;
        let sem_b = sem_open(&name_b)?;
        // Creator writes A / reads B; opener writes B / reads A. The
        // semaphore of a ring is parked-on by that ring's reader and
        // posted by its writer.
        let (tx, rx, sem_tx, sem_rx) = if creator {
            (RING_A, RING_B, sem_a, sem_b)
        } else {
            (RING_B, RING_A, sem_b, sem_a)
        };
        let mut ch = Self {
            base,
            creator,
            path: path.to_owned(),
            name_a,
            name_b,
            sem_tx,
            sem_rx,
            tx,
            rx,
            _file: file,
            watchdog: None,
        };
        if creator {
            ch.at(O_CLOSED).store(0, Ordering::Release);
            ch.at(O_A_HEAD).store(0, Ordering::Release);
            ch.at(O_A_TAIL).store(0, Ordering::Release);
            ch.at(O_A_PARK).store(0, Ordering::Release);
            ch.at(O_B_HEAD).store(0, Ordering::Release);
            ch.at(O_B_TAIL).store(0, Ordering::Release);
            ch.at(O_B_PARK).store(0, Ordering::Release);
            ch.at(O_MAGIC).store(MAGIC, Ordering::Release);
            ch.at(O_READY).store(1, Ordering::Release);
        } else {
            let start = Instant::now();
            while ch.at(O_READY).load(Ordering::Acquire) != 1 {
                if start.elapsed() > Duration::from_secs(5) {
                    return Err(io::Error::new(
                        io::ErrorKind::TimedOut,
                        "shm segment not initialised",
                    ));
                }
                std::hint::spin_loop();
            }
            if ch.at(O_MAGIC).load(Ordering::Acquire) != MAGIC {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "bad shm magic"));
            }
        }
        ch.spawn_watchdog();
        Ok(ch)
    }

    /// Create the segment (host side). Truncates/overwrites `path`.
    ///
    /// # Errors
    /// File, `mmap`, or semaphore creation failure.
    pub fn create(path: &str) -> io::Result<Self> {
        let (file, base) = Self::map(path, true)?;
        Self::finish(base, true, path, file)
    }

    /// Attach to a segment created by the peer (plugin side). Waits
    /// briefly for the creator to size and initialise it.
    ///
    /// # Errors
    /// Timeout, `mmap`, bad magic, or semaphore failure.
    pub fn open(path: &str) -> io::Result<Self> {
        let (file, base) = Self::map(path, false)?;
        Self::finish(base, false, path, file)
    }

    fn spawn_watchdog(&mut self) {
        let closed_addr = self.at(O_CLOSED) as *const AtomicU64 as usize;
        let parent = if self.creator {
            0
        } else {
            // SAFETY: getppid is always safe.
            unsafe { libc::getppid() }
        };
        let (tx, rx) = (self.sem_tx.clone(), self.sem_rx.clone());
        self.watchdog = Some(std::thread::spawn(move || {
            let mut tick: u32 = 0;
            loop {
                std::thread::sleep(WATCHDOG);
                // SAFETY: `closed_addr` is the address of the `closed`
                // AtomicU64 in the live mapping; Drop joins this thread
                // *before* munmap, so the address stays valid here.
                let closed = unsafe { &*(closed_addr as *const AtomicU64) };
                if closed.load(Ordering::Acquire) != 0 {
                    break;
                }
                // Let a duplex host check an exited child even if a crash
                // left the closed flag unset. Ordinary recv never opts in.
                if tick % ORPHAN_TICKS == 0 && rx.probe.load(Ordering::Relaxed) {
                    rx.post();
                }
                // Plugin orphaned (host died → reparented): tear down.
                // Coarse — only every ORPHAN_TICKS ticks.
                tick = tick.wrapping_add(1);
                if parent != 0 && tick % ORPHAN_TICKS == 0 {
                    // SAFETY: getppid is always safe.
                    let now = unsafe { libc::getppid() };
                    if now != parent {
                        closed.store(1, Ordering::Release);
                        break;
                    }
                }
            }
            // Use the original handles. Reopening an unlinked name
            // during teardown could create a different semaphore.
            tx.post();
            rx.post();
        }));
    }

    fn closed(&self) -> bool {
        self.at(O_CLOSED).load(Ordering::Acquire) != 0
    }

    /// Copy `src` into ring `data` at running offset `head`, wrapping.
    fn ring_put(&self, data_off: usize, head: u64, src: &[u8]) {
        let pos = (head & MASK) as usize;
        let first = src.len().min(CAP - pos);
        // SAFETY: `pos < CAP`; `first ≤ CAP-pos` and `src.len()-first ≤
        // pos`, so both copies stay within `[data_off, data_off+CAP)` ⊂
        // mapping. Caller guarantees `free ≥ src.len()` (SPSC: we are the
        // sole writer) so this never overruns unread bytes.
        unsafe {
            let d = self.base.add(data_off);
            std::ptr::copy_nonoverlapping(src.as_ptr(), d.add(pos), first);
            if first < src.len() {
                std::ptr::copy_nonoverlapping(src.as_ptr().add(first), d, src.len() - first);
            }
        }
    }

    /// Fill `out` from ring `data` at running offset `tail`.
    fn ring_take(&self, data_off: usize, tail: u64, out: &mut [u8]) {
        let len = out.len();
        let pos = (tail & MASK) as usize;
        let first = len.min(CAP - pos);
        // SAFETY: same bounds reasoning as `ring_put`; we are the sole
        // reader and `len` bytes are known-published (head − tail ≥ len),
        // so these source bytes are valid and stable.
        unsafe {
            let d = self.base.add(data_off);
            std::ptr::copy_nonoverlapping(d.add(pos), out.as_mut_ptr(), first);
            if first < len {
                std::ptr::copy_nonoverlapping(d, out.as_mut_ptr().add(first), len - first);
            }
        }
    }

    /// Send one message (`[u32 LE len][bytes]`) on the TX ring.
    ///
    /// Blocks (scoped spin → brief sleep) only if the ring is full —
    /// effectively never for plugin-sized messages.
    ///
    /// # Errors
    /// Message larger than the ring, or the peer has closed.
    pub fn send(&mut self, msg: &[u8]) -> io::Result<()> {
        if self.try_send(msg)? {
            return Ok(());
        }
        let spin = Instant::now();
        while !self.try_send(msg)? {
            if spin.elapsed() < STAY_HOT {
                std::hint::spin_loop();
            } else {
                std::thread::sleep(Duration::from_micros(50));
            }
        }
        Ok(())
    }

    /// Publish a whole message without waiting for ring space. Returns
    /// `Ok(false)` if it did not fit. No part of the message was sent.
    /// A duplex driver can read pending replies before retrying so two
    /// writers cannot block each other with full rings.
    ///
    /// # Errors
    /// Message larger than the ring, or the peer has closed.
    pub fn try_send(&mut self, msg: &[u8]) -> io::Result<bool> {
        if msg.len() > CAP - 4 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "message exceeds shm ring capacity",
            ));
        }
        if self.closed() {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "peer closed"));
        }
        let need = 4 + msg.len();
        let head = self.at(self.tx.head).load(Ordering::Relaxed);
        let tail = self.at(self.tx.tail).load(Ordering::Acquire);
        if head.wrapping_sub(tail) > (CAP - need) as u64 {
            return Ok(false);
        }
        let len = u32::try_from(msg.len()).expect("checked ≤ CAP");
        self.ring_put(self.tx.data, head, &len.to_le_bytes());
        self.ring_put(self.tx.data, head.wrapping_add(4), msg);
        // Publish, then check the reader's intent to sleep. These two
        // operations and the reader's arm/recheck form one SeqCst order.
        // With just Release/Acquire on *different* words, both sides
        // could read the old value, leaving a complete message asleep.
        self.at(self.tx.head)
            .store(head.wrapping_add(need as u64), Ordering::SeqCst);
        if self.at(self.tx.park).load(Ordering::SeqCst) == 1 {
            self.sem_tx.post();
        }
        Ok(true)
    }

    /// Extract one complete frame from the RX ring if a whole message is
    /// already buffered; pure, non-blocking (no spin, no park). The sole
    /// reader, so caching `tail` between calls is unnecessary.
    fn poll_frame(&self, out: &mut Vec<u8>) -> bool {
        let tail = self.at(self.rx.tail).load(Ordering::Relaxed);
        let head = self.at(self.rx.head).load(Ordering::Acquire);
        let available = head.wrapping_sub(tail);
        if available < 4 {
            return false;
        }
        let mut prefix = [0; 4];
        self.ring_take(self.rx.data, tail, &mut prefix);
        let len = u32::from_le_bytes(prefix) as usize;
        if len > CAP - 4 || available < 4 + len as u64 {
            return false;
        }
        out.resize(len, 0);
        self.ring_take(self.rx.data, tail.wrapping_add(4), out);
        self.at(self.rx.tail)
            .store(tail.wrapping_add(4 + len as u64), Ordering::Release);
        true
    }

    /// `true` once either peer has closed (clean `Drop`) or the watchdog
    /// detected an orphan/crash. Pair with [`try_recv`](Self::try_recv) in
    /// a host poll loop to distinguish "nothing yet" from end-of-stream.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed()
    }

    /// Non-blocking receive: `Ok(Some(bytes))` if a whole message is
    /// ready *now*, else `Ok(None)` (which here means "not ready", **not**
    /// EOF — check [`is_closed`](Self::is_closed)). For an asymmetric host
    /// driver that also pushes events and must not park.
    ///
    /// # Errors
    /// Never returns `Err`; the signature mirrors [`recv`](Self::recv).
    pub fn try_recv(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        Ok(self.poll_frame(&mut bytes).then_some(bytes))
    }

    /// Replace `out` with the next complete message if one is ready.
    /// Returns false and leaves `out` unchanged if there is no message.
    /// An empty message returns true. Retains the capacity across reads.
    /// Use [`Self::is_closed`] to distinguish an idle peer from a closed one.
    pub fn try_recv_into(&mut self, out: &mut Vec<u8>) -> bool {
        self.poll_frame(out)
    }

    /// Receive one message, or `Ok(None)` at clean end-of-stream
    /// (peer closed / orphaned).
    ///
    /// Scoped adaptive spin: hot-spins the stay-hot window (flat sub-µs
    /// for an active exchange), then parks on the RX semaphore (≈0 % CPU
    /// when idle).
    ///
    /// # Errors
    /// Returns errors from the semaphore wait. Normal close is `Ok(None)`.
    pub fn recv(&mut self) -> io::Result<Option<Vec<u8>>> {
        let mut bytes = Vec::new();
        Ok(self.recv_into(&mut bytes)?.then_some(bytes))
    }

    /// Wait for the next complete message and replace `out` with its bytes.
    /// Returns true even for an empty message. Returns false on end of
    /// stream, leaving `out` unchanged. Reserve the largest expected
    /// message once to avoid allocating in the receive loop.
    ///
    /// # Errors
    /// An error waiting for the next message, other than an interrupted wait.
    pub fn recv_into(&mut self, out: &mut Vec<u8>) -> io::Result<bool> {
        self.recv_with_spin(out, STAY_HOT)
    }

    fn recv_with_spin(&mut self, out: &mut Vec<u8>, stay_hot: Duration) -> io::Result<bool> {
        loop {
            if self.poll_frame(out) {
                return Ok(true);
            }
            if self.closed() {
                // The peer may have published a final message between
                // the empty read and our acquire of its close flag.
                return Ok(self.poll_frame(out));
            }
            let tail = self.at(self.rx.tail).load(Ordering::Relaxed);
            // Scoped hot-spin window.
            let spin = Instant::now();
            let mut hot = true;
            while spin.elapsed() < stay_hot {
                if self
                    .at(self.rx.head)
                    .load(Ordering::Acquire)
                    .wrapping_sub(tail)
                    >= 4
                {
                    hot = false;
                    break;
                }
                std::hint::spin_loop();
            }
            if !hot {
                continue;
            }
            self.park(tail)?;
        }
    }

    /// Get a token that wakes [`Self::wait_for_activity`] from a local
    /// thread. Register it with a second input source, then wait only
    /// when that source is pending. Waking before the wait is safe.
    /// Multiple notifications can merge. Does not retain the mapping.
    #[must_use]
    pub fn activity_waker(&self) -> Waker {
        Waker::from(self.sem_rx.clone())
    }

    /// Wait for a message, closure, an [`activity_waker`](Self::activity_waker)
    /// notification or a periodic watchdog check. Does not consume a frame.
    /// Recheck both sources after returning, including on a spurious wake.
    /// Do not interleave blocking [`Self::recv`] calls with this protocol.
    ///
    /// # Errors
    /// Failure of the underlying POSIX semaphore wait.
    pub fn wait_for_activity(&mut self) -> io::Result<()> {
        let tail = self.at(self.rx.tail).load(Ordering::Relaxed);
        self.sem_rx.probe.store(true, Ordering::Relaxed);
        let result = self.park(tail);
        self.sem_rx.probe.store(false, Ordering::Relaxed);
        result
    }

    fn park(&self, tail: u64) -> io::Result<()> {
        // Arm, recheck, then block. If our recheck precedes publication,
        // the sender's later check observes this arm and posts a token.
        // A local waker posts unconditionally, even before this arm.
        self.at(self.rx.park).store(1, Ordering::SeqCst);
        if self
            .at(self.rx.head)
            .load(Ordering::SeqCst)
            .wrapping_sub(tail)
            >= 4
            || self.closed()
        {
            self.at(self.rx.park).store(0, Ordering::Release);
            return Ok(());
        }
        // SAFETY: sem_rx keeps the semaphore open for this entire call.
        let result = unsafe { libc::sem_wait(self.sem_rx.handle) };
        self.at(self.rx.park).store(0, Ordering::Release);
        if result != 0 {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error);
            }
        }
        // SAFETY: coalesce pending tokens on this open handle. The
        // caller always rechecks its queues after the drain.
        unsafe { while libc::sem_trywait(self.sem_rx.handle) == 0 {} }
        Ok(())
    }
}

impl Drop for ShmChannel {
    fn drop(&mut self) {
        // Signal close, wake a peer parked in sem_wait, stop+join the
        // watchdog *before* unmapping (it reads the `closed` address).
        self.at(O_CLOSED).store(1, Ordering::Release);
        self.sem_tx.post();
        self.sem_rx.post();
        if let Some(h) = self.watchdog.take() {
            let _ = h.join();
        }
        // SAFETY: `base` is the live mapping of length SIZE returned by
        // `mmap`; no `&AtomicU64` derived from it outlives this call
        // (watchdog joined; `self` is being dropped). Named handles are
        // reference counted and remain valid after unlink.
        unsafe {
            libc::munmap(self.base.cast::<libc::c_void>(), SIZE);
            if self.creator {
                libc::sem_unlink(self.name_a.as_ptr());
                libc::sem_unlink(self.name_b.as_ptr());
            }
        }
        if self.creator {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two threads sharing one tmpfile = real cross-mapping shared
    /// memory; exercises ring framing, wrap, and the scoped-spin/park
    /// wake without needing a child process (so it runs under the
    /// `test` gate on Linux CI and macOS alike).
    #[test]
    fn round_trips_many_messages_across_two_mappings() {
        let path = format!(
            "/tmp/rstui-shm-test-{}-{:?}.bin",
            std::process::id(),
            std::thread::current().id()
        );
        let p2 = path.clone();
        let host = ShmChannel::create(&path).expect("create");
        let plug = std::thread::spawn(move || {
            let mut c = ShmChannel::open(&p2).expect("open");
            for _ in 0..5_000 {
                let m = c.recv().expect("recv").expect("not eof");
                c.send(&m).expect("echo"); // echo back
            }
            // Drain the final close.
            while let Ok(Some(_)) = c.recv() {}
        });
        let mut host = host;
        for i in 0..5_000u32 {
            let msg = format!("ping-{i}-{}", "x".repeat((i % 200) as usize));
            host.send(msg.as_bytes()).expect("send");
            let back = host.recv().expect("recv").expect("not eof");
            assert_eq!(back, msg.as_bytes());
        }
        drop(host); // sets closed → plugin recv returns None → thread ends
        plug.join().expect("plugin thread");
    }

    #[test]
    fn publication_racing_with_parking_cannot_strand_a_message() {
        let path = format!("/tmp/rstui-shm-park-{}.bin", std::process::id());
        let mut host = ShmChannel::create(&path).unwrap();
        const N: u32 = 4096;
        let reader = std::thread::spawn(move || {
            let mut peer = ShmChannel::open(&path).unwrap();
            let mut msg = Vec::with_capacity(4);
            for i in 0..N {
                assert!(peer.recv_with_spin(&mut msg, Duration::ZERO).unwrap());
                assert_eq!(msg, i.to_le_bytes());
                peer.send(&msg).unwrap();
            }
        });
        for i in 0..N {
            let start = Instant::now();
            // Mix a send to a reader committed to parking with sends
            // racing the transition. A deadline bounds failures.
            if i % 32 == 0 {
                while host.at(host.tx.park).load(Ordering::Acquire) == 0 {
                    assert!(
                        start.elapsed() < Duration::from_secs(5),
                        "reader did not arm at {i}"
                    );
                    std::thread::yield_now();
                }
            }
            host.send(&i.to_le_bytes()).unwrap();
            loop {
                if let Some(reply) = host.try_recv().unwrap() {
                    assert_eq!(reply, i.to_le_bytes());
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(5), "lost wake at {i}");
                std::thread::yield_now();
            }
        }
        reader.join().unwrap();
        assert!(host.recv().unwrap().is_none());
    }

    #[test]
    fn local_wakes_and_peer_frames_can_arrive_before_or_during_the_wait() {
        let path = format!("/tmp/rstui-shm-wake-{}.bin", std::process::id());
        let mut host = ShmChannel::create(&path).unwrap();
        let wake = host.activity_waker();
        wake.wake_by_ref();
        host.wait_for_activity().unwrap();
        let thread_wake = wake.clone();
        let worker = std::thread::spawn(move || {
            let mut peer = ShmChannel::open(&path).unwrap();
            for i in 0..512u32 {
                assert_eq!(peer.recv().unwrap().unwrap(), i.to_le_bytes());
                thread_wake.wake_by_ref();
                peer.send(&i.to_le_bytes()).unwrap();
            }
        });
        let mut bytes = Vec::new();
        for i in 0..512u32 {
            host.send(&i.to_le_bytes()).unwrap();
            while !host.try_recv_into(&mut bytes) {
                host.wait_for_activity().unwrap();
            }
            assert_eq!(bytes, i.to_le_bytes());
        }
        worker.join().unwrap();
        host.wait_for_activity().unwrap();
        assert!(host.is_closed());
        drop(host);
        // The token can be held by a sender after the host returns.
        wake.wake();
    }

    #[test]
    fn full_rings_allow_draining_both_directions_before_retrying() {
        let path = format!("/tmp/rstui-shm-pressure-{}.bin", std::process::id());
        let mut host = ShmChannel::create(&path).unwrap();
        let mut peer = ShmChannel::open(&path).unwrap();
        let mut frame = vec![7; CAP - 3];
        assert_eq!(
            host.try_send(&frame).unwrap_err().kind(),
            io::ErrorKind::InvalidInput
        );
        frame.pop();
        assert!(host.try_send(&frame).unwrap());
        frame[0] = 8;
        assert!(peer.try_send(&frame).unwrap());
        assert!(!host.try_send(b"retry").unwrap());
        assert!(!peer.try_send(&[]).unwrap());
        let mut bytes = Vec::new();
        assert!(host.try_recv_into(&mut bytes));
        assert_eq!(bytes, frame);
        assert!(peer.try_send(&[]).unwrap());
        assert!(!host.try_send(&[]).unwrap());
        frame[0] = 7;
        assert!(peer.try_recv_into(&mut bytes));
        assert_eq!(bytes, frame);
        assert!(host.try_send(b"retry").unwrap());
        assert!(host.try_recv_into(&mut bytes));
        assert!(bytes.is_empty());
        assert!(peer.try_recv_into(&mut bytes));
        assert_eq!(bytes, b"retry");
        assert!(!peer.try_recv_into(&mut bytes));
        drop(peer);
        assert_eq!(
            host.try_send(&[]).unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
    }

    #[test]
    fn reserved_reads_preserve_empty_frames_wrap_and_buffered_bytes_after_close() {
        let path = format!("/tmp/rstui-shm-buffers-{}.bin", std::process::id());
        let mut host = ShmChannel::create(&path).unwrap();
        let mut peer = ShmChannel::open(&path).unwrap();
        let mut bytes = Vec::with_capacity(512);
        bytes.extend_from_slice(b"unchanged");
        let storage = bytes.as_ptr();
        assert!(!peer.try_recv_into(&mut bytes));
        assert_eq!(bytes, b"unchanged");
        // Position the publication counter on either side of a split
        // header and body, including the u64 counter wrap.
        for position in [CAP as u64 - 2, CAP as u64 - 6, u64::MAX - 1] {
            host.at(host.tx.head).store(position, Ordering::SeqCst);
            host.at(host.tx.tail).store(position, Ordering::Release);
            host.send(b"across").unwrap();
            assert!(peer.try_recv_into(&mut bytes));
            assert_eq!(bytes, b"across");
            assert_eq!(bytes.as_ptr(), storage);
        }
        host.send(&[]).unwrap();
        host.send(&[5; 512]).unwrap();
        drop(host);
        assert!(peer.recv_into(&mut bytes).unwrap());
        assert!(bytes.is_empty());
        assert!(peer.recv_into(&mut bytes).unwrap());
        assert!(!peer.recv_into(&mut bytes).unwrap());
        assert_eq!(bytes, [5; 512]);
        assert_eq!(bytes.as_ptr(), storage);
    }

    #[test]
    fn rejects_oversized_message() {
        let path = format!("/tmp/rstui-shm-big-{}.bin", std::process::id());
        let mut host = ShmChannel::create(&path).expect("create");
        let too_big = vec![0u8; CAP + 1];
        assert!(host.send(&too_big).is_err());
    }
}
