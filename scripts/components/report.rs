// Verify the encoder and a reused destination after filling both buffers.
// Keep the actual ANSI output observable across writes.
fn report_updates() {
    use rstui_core::{Buffer, Color, ColorLevel, Modifier, Rect};
    use rstui_crossterm::CrosstermBackend;

    let mut buffer = Buffer::empty(Rect::new(0, 0, 400, 120));
    for y in 0..120 {
        for (x, cell) in buffer.row_slice_mut(y, 0..400).iter_mut().enumerate() {
            cell.symbol = if x % 8 == 0 { '▊' } else { 'a' };
            cell.bg = Color::Rgb((x / 16) as u8, y as u8, 170);
            cell.modifier = if x % 32 < 16 {
                Modifier::BOLD
            } else {
                Modifier::DIM
            };
        }
    }
    for level in [ColorLevel::TrueColor, ColorLevel::NoColor] {
        let mut backend = CrosstermBackend::new(Vec::new()).with_color_level(level);
        backend.write_snapshot(&buffer).unwrap();
        let length = backend.writer().len();
        assert_eq!(
            backend.writer().contains(&0x1b),
            level == ColorLevel::TrueColor
        );
        let start = snapshot();
        for frame in 0..32 {
            buffer.row_slice_mut(0, 1..2)[0].symbol = if frame % 2 == 0 { 'x' } else { 'o' };
            backend.writer_mut().clear();
            backend.write_snapshot(&buffer).unwrap();
            assert_eq!(std::hint::black_box(backend.writer()).len(), length);
        }
        check_allocations(start, "full-screen inline report");
    }
}
