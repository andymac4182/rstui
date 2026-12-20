//! End-to-end local plugin echo, including the first input after an idle gap.
//! Run with `cargo run --release -p rstui-acp-client --example plugin_latency`.
//! Use `-- --pressure` for a separate FIFO and backpressure check.
use rstui_acp_client::plugin::PluginHost;
use rstui_acp_plugin_sdk::{HostEvent, PluginAction, ShmChannel, decode_event, encode_action};
use std::time::{Duration, Instant};

fn echo(path: &str) {
    let mut channel = ShmChannel::open(path).unwrap();
    let mut bytes = Vec::new();
    while channel.recv_into(&mut bytes).unwrap() {
        let event = decode_event(std::str::from_utf8(&bytes).unwrap()).unwrap();
        match event {
            HostEvent::UserPrompt { text } => {
                let reply = encode_action(&PluginAction::Log { text });
                channel.send(reply.as_bytes()).unwrap();
            }
            HostEvent::Shutdown => break,
            _ => panic!("unexpected message"),
        }
    }
}

fn check(host: &PluginHost, expected: &str) {
    let event = host.recv_blocking().expect("plugin exited early");
    let PluginAction::Log { text } = event.action else {
        panic!("wrong plugin action");
    };
    assert_eq!(text, expected);
}

fn measure(host: &PluginHost, label: &str, count: usize, idle: bool) {
    let mut samples = Vec::with_capacity(count);
    for n in 0..count {
        let text = n.to_string();
        let event = HostEvent::UserPrompt { text: text.clone() };
        if idle {
            std::thread::sleep(Duration::from_micros(6_000 + (n as u64 * 73) % 2_000));
        }
        let start = Instant::now();
        host.broadcast(&event);
        check(host, &text);
        samples.push(start.elapsed().as_nanos() as u64);
    }
    samples.sort_unstable();
    let us = |p: usize| samples[(count * p).div_ceil(100) - 1] as f64 / 1000.;
    println!(
        "{label} {count} echoes, p50 {:.3} p99 {:.3} max {:.3} µs",
        us(50),
        us(99),
        us(100)
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let arg = args.next();
    if arg.as_deref() == Some("--shm") {
        return echo(&args.next().expect("channel path"));
    }
    let exe = std::env::current_exe().unwrap();
    let command = format!("./{} --shm", exe.file_name().unwrap().to_str().unwrap());
    let host = PluginHost::launch(&[command], exe.parent().unwrap());
    if arg.as_deref() == Some("--pressure") {
        // More than a ring in each direction, even within one batch.
        let texts: Vec<_> = (0..256)
            .map(|n| format!("{n} {}", "x".repeat(48 * 1024)))
            .collect();
        for text in &texts {
            host.broadcast(&HostEvent::UserPrompt { text: text.clone() });
        }
        for text in &texts {
            check(&host, text);
        }
        println!("{} ordered large echoes", texts.len());
    } else {
        assert!(arg.is_none(), "expected --pressure or no arguments");
        measure(&host, "warmup", 500, false);
        measure(&host, "active", 10_000, false);
        measure(&host, "idle", 400, true);
    }
    host.broadcast(&HostEvent::Shutdown);
    assert!(host.recv_blocking().is_none());
}
