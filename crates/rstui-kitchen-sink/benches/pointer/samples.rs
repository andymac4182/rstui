//! Export the stages of each gesture after the timed section has ended.
use super::{CYCLES, Gesture, Timing};
use std::{
    fs::File,
    io::{BufWriter, Write},
    time::Duration,
};

pub(super) struct Samples(Option<BufWriter<File>>);

impl Samples {
    pub fn new() -> Self {
        Self(std::env::var_os("RSTUI_POINTER_CSV").map(|path| {
            let mut file = BufWriter::new(File::create(path).expect("create pointer sample file"));
            writeln!(file, "gesture,backend,action,sample,frames,bytes,update_ns,logic_ns,setup_ns,view_ns,output_ns,other_ns,total_ns").unwrap();
            file
        }))
    }

    pub fn write(&mut self, gesture: Gesture, backend: &str, action: &str, rows: &[Timing]) {
        let Some(file) = &mut self.0 else {
            return;
        };
        for row in rows {
            let [logic, setup, view, output, other] = row.phases();
            writeln!(
                file,
                "{gesture:?},{backend},{action},{},{},{},{},{},{},{},{},{},{}",
                row.sample,
                row.frames,
                row.bytes,
                row.update.as_nanos(),
                logic.as_nanos(),
                setup.as_nanos(),
                view.as_nanos(),
                output.as_nanos(),
                other.as_nanos(),
                row.total.as_nanos()
            )
            .unwrap();
        }
        file.flush().unwrap();
    }
}

impl Timing {
    // FrameMetrics::flush includes setup before App::view. Use the
    // runtime's existing timestamps to split those two intervals.
    fn phases(&self) -> [Duration; 5] {
        let setup = self.before_view - self.logic;
        let other = self.total - (self.logic + self.view + self.flush);
        [self.logic, setup, self.view, self.flush - setup, other]
    }

    fn describe(&self, label: &str) {
        let [logic, setup, view, output, other] =
            self.phases().map(|t| t.as_nanos() as f64 / 1000.);
        eprintln!(
            "  {label} sample {} in {} frame(s), µs: update {:.2}, total {:.2} = logic {logic:.2} + setup {setup:.2} + view {view:.2} + output {output:.2} + other {other:.2}",
            self.sample,
            self.frames,
            self.update.as_nanos() as f64 / 1000.,
            self.total.as_nanos() as f64 / 1000.
        );
    }
}

/// Rows are sorted on total time. Print correlated phases instead
/// of trying to infer them from independently sorted percentiles.
pub(super) fn report_late(rows: &[Timing]) {
    let limit = Duration::from_millis(1);
    let late = rows.len() - rows.partition_point(|row| row.total <= limit);
    if late > 0 {
        eprintln!("  {late}/{CYCLES} took over 1 ms.");
        rows[(CYCLES * 99).div_ceil(100) - 1].describe("p99");
        rows[CYCLES - 1].describe("max");
    }
}
