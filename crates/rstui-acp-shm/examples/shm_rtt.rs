//! Cross-process echo, timing and allocations with real mapped buffers.
//! Run with `cargo run --release -p rstui-acp-shm --example shm_rtt`.
//! Add `-- --owned` for the version returning a new vector per reply.
use rstui_acp_shm::ShmChannel;
use rstui_devtools::alloc::{CountingAllocator, HeapCounters};
use std::time::Instant;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::system();

const WARM: usize = 5_000;
const ITERS: usize = 200_000;
const PAYLOAD: [u8; 128] = [0xab; 128];

fn receive(chan: &mut ShmChannel, out: &mut Vec<u8>, owned: bool) {
    if owned {
        *out = chan.recv().expect("recv").expect("early close");
    } else {
        assert!(chan.recv_into(out).expect("recv"), "early close");
    }
}

fn check(side: &str, owned: bool, before: HeapCounters) {
    let cost = HeapCounters::read().delta(&before);
    println!(
        "{side} {} allocations, {} bytes, {} resizes, {} frees over {ITERS} messages",
        cost.allocs, cost.bytes, cost.reallocs, cost.deallocs
    );
    if !owned {
        assert_eq!(cost, HeapCounters::default());
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let mut bytes = Vec::with_capacity(PAYLOAD.len());
    let mode = args.next();
    if mode.as_deref() == Some("child") {
        let path = args.next().expect("path arg");
        let owned = args.next().as_deref() == Some("--owned");
        let mut chan = ShmChannel::open(&path).expect("open");
        let mut echo = || {
            receive(&mut chan, &mut bytes, owned);
            chan.send(&bytes).expect("send");
        };
        for _ in 0..WARM {
            echo();
        }
        let before = HeapCounters::read();
        for _ in 0..ITERS {
            echo();
        }
        check("plugin", owned, before);
        return;
    }

    let owned = mode.as_deref() == Some("--owned");
    assert!(owned || mode.is_none(), "expected --owned or no arguments");
    let path = format!("/tmp/rstui-shm-rtt-{}.bin", std::process::id());
    let mut host = ShmChannel::create(&path).expect("create");
    let mut command = std::process::Command::new(std::env::current_exe().expect("exe"));
    command.arg("child").arg(&path);
    if owned {
        command.arg("--owned");
    }
    let mut child = command.spawn().expect("spawn child");

    let mut samples = Vec::with_capacity(ITERS);
    for _ in 0..WARM {
        host.send(&PAYLOAD).expect("send");
        receive(&mut host, &mut bytes, owned);
    }
    let before = HeapCounters::read();
    for i in 0..ITERS {
        let mut payload = PAYLOAD;
        payload[..8].copy_from_slice(&(i as u64).to_le_bytes());
        let start = Instant::now();
        host.send(&payload).expect("send");
        receive(&mut host, &mut bytes, owned);
        samples.push(start.elapsed().as_nanos() as u64);
        assert_eq!(bytes, payload);
    }
    check("host", owned, before);
    drop(host);
    assert!(child.wait().expect("wait for plugin").success());

    samples.sort_unstable();
    let pct = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1] as f64 / 1000.;
    println!("ShmChannel 128-byte RTT over {ITERS} exchanges");
    println!(
        "  min {:.3}  p50 {:.3}  p90 {:.3}  p99 {:.3}  max {:.3} µs",
        samples[0] as f64 / 1000.,
        pct(50),
        pct(90),
        pct(99),
        pct(100)
    );
}
