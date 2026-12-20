use super::{InspectorFields, InspectorPanel, InspectorRow};
use crate::PerfSession;
use rstui_core::{Color, Style};
use rstui_runtime::FrameCause;

impl InspectorPanel for PerfSession {
    fn title(&self) -> &str {
        "Frames"
    }
    fn follow_tail(&self) -> bool {
        true
    }
    fn len(&self) -> usize {
        self.len()
    }
    fn key(&self, index: usize) -> u64 {
        self.get(index).expect("valid frame index").frame
    }
    fn locate(&self, key: u64) -> Option<usize> {
        self.position(key)
    }
    fn row(&self, index: usize, row: &mut InspectorRow<'_>) {
        if let Some(f) = self.get(index) {
            let status = if f.produced { "draw" } else { "idle" };
            let color = if f.total.as_millis() >= 1 {
                Color::Yellow
            } else if f.produced {
                Color::Green
            } else {
                Color::DarkGray
            };
            row.styled(
                Style::new().fg(color),
                format_args!("{status} {:>6} µs", f.total.as_micros()),
            );
            row.write(format_args!("  #{:<5}  ", f.frame));
            match self.cause(index) {
                Some(FrameCause::Input(n)) => row.write(format_args!("{n} input")),
                Some(FrameCause::Commands(n)) => row.write(format_args!("{n} replies")),
                Some(FrameCause::Messages(n)) => row.write(format_args!("{n} messages")),
                Some(FrameCause::Tick) => row.write("tick"),
                _ => {}
            }
            if f.alloc.allocs > 0 {
                row.styled(
                    Style::new().fg(Color::Yellow),
                    format_args!("  {} alloc", f.alloc.allocs),
                );
            }
        }
    }
    fn details(&self, index: usize, fields: &mut InspectorFields<'_>) {
        let Some(f) = self.get(index) else {
            return;
        };
        fields.field("Frame", f.frame);
        if let Some(cause) = self.cause(index) {
            fields.field("Batch", format_args!("{cause:?}"));
        }
        fields.field("Painted", f.produced);
        fields.field("Total", format_args!("{} µs", f.total.as_micros()));
        fields.field("Input", format_args!("{} µs", f.input.as_micros()));
        fields.field("Update", format_args!("{} µs", f.update.as_micros()));
        fields.field("View", format_args!("{} µs", f.view.as_micros()));
        fields.field("Flush", format_args!("{} µs", f.flush.as_micros()));
        if let (Some(update), Some(frame)) = (f.input_to_update(), f.input_to_frame()) {
            if let Some(handler) = self.input_handler(index) {
                fields.field("Input→handler", crate::overlay::dur(handler).as_str());
            }
            fields.field("Input→update", crate::overlay::dur(update).as_str());
            fields.field("Input→frame", crate::overlay::dur(frame).as_str());
        }
        fields.field("Allocations", f.alloc.allocs);
        fields.field("Bytes", f.alloc.bytes);
        fields.field("Freed calls", f.alloc.deallocs);
        fields.field("Live change", f.alloc.net_live);
    }
}
