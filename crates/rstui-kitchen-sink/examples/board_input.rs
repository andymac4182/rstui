//! Run the ordinary gallery with live DevTools and a bounded input trace.
//! See `python3 scripts/bench-input.py --stages --only board`.
#[cfg(unix)]
#[path = "measurement/input.rs"]
mod input;
#[cfg(unix)]
#[global_allocator]
static ALLOCATOR: rstui_devtools::alloc::CountingAllocator =
    rstui_devtools::alloc::CountingAllocator::system();

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let (path, asynchronous) = input::destination().ok_or("missing RSTUI_INPUT_TRACE")?;
    let out = std::fs::File::create_new(path)?;
    let app = rstui_kitchen_sink::KitchenSink::new(rstui_core::Size::new(120, 40))
        .with_theme("default")
        .with_keymap("Default");
    let meter = app.perf_meter();
    let mut observer = rstui_devtools::DevToolsAdapter::new(&meter);
    let trace = rstui_devtools::InputTrace::new(80_000, || {
        let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
        now.tv_sec as u128 * 1_000_000_000 + now.tv_nsec as u128
    })
    .with_frame_times()
    .with_classified_events(80_000)
    .with_allocations();
    let mut trace = trace.with_observer(&mut observer);
    rstui_widgets::RenderCache::new().scope(|| input::run(app, &mut trace, asynchronous))?;
    trace.write_csv(std::io::BufWriter::new(out))?;
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("The PTY trace driver requires Unix.");
}
