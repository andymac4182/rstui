//! The crossterm [`Backend`] implementation: rstui cells become queued ANSI.
//!
//! [`CrosstermBackend`] is the production side of the
//! [`Backend`] seam `rstui-core` defines. It is
//! generic over any [`std::io::Write`], which is the property that keeps the
//! one non-deterministic crate testable: every escape sequence it emits can be
//! asserted against an in-memory `Vec<u8>` with **no terminal involved** (ADR
//! 0001 testing layer L4b). Only [`size`](Backend::size) and
//! [`cursor_position`](Backend::cursor_position) genuinely query the terminal
//! device rather than the writer; they are the sole L4c (PTY) surface, and
//! every other method is exercised by the in-memory tests below.
//!
//! ## Everything queues; [`flush`](Backend::flush) flushes
//!
//! A deliberate, recorded divergence from ratatui's crossterm backend (which
//! uses crossterm's immediate `execute!` for one-shot operations like clear and
//! cursor moves): **every** method here only *queues* ANSI onto the writer, and
//! the bytes reach the device only when [`flush`](Backend::flush) is called.
//! This is correct precisely because rstui's `Terminal` owns the loop — one
//! `draw` pass queues the cell delta, the cursor state, then issues a single
//! `flush` — so batching every escape into one write per frame is fewer
//! syscalls, no mid-frame flushes, and no flicker. ratatui cannot assume a
//! trailing flush for its one-shot helpers, so it must `execute!`; rstui can,
//! so it does not. The uniform contract also makes the queue-vs-flush boundary
//! directly testable (see `queues_until_flushed`).
//!
//! ## One `write` per frame, not one per escape
//!
//! crossterm keeps **no internal buffer**: `queue!(writer, …)` writes each
//! literal/interpolated fragment straight to the wrapped writer, so a single
//! styled cell is a handful of `write_all`s and a full frame is tens of
//! thousands — every one a syscall candidate, and a locked one when the
//! writer is `io::Stdout` (whose `LineWriter` never flushes on newline-free
//! TUI output). [`draw`](Backend::draw) therefore queues the whole frame into
//! a backend-owned `Vec<u8>` (the `extend_from_slice` path — no syscalls, no
//! locks), then issues **one** `write_all` of the assembled frame. The scratch
//! buffer is cleared, not reallocated, between frames, so steady state is zero
//! allocation. An empty diff still produces zero bytes (nothing is queued, so
//! nothing is written) — the idle-frame invariant survives.
//!
//! ## Minimal output
//!
//! [`draw`](Backend::draw) consumes the [`Buffer`] diff and
//! carries the proven running-state algorithm: a cursor `MoveTo` is emitted
//! only when the next cell is not the one immediately to the right of the last;
//! foreground/background colors and text attributes are re-emitted only when
//! they actually change from cell to cell; and a trailing reset is written only
//! when at least one cell was drawn, so an **empty diff emits zero bytes** —
//! the byte-level counterpart of rstui's "an idle frame sends nothing"
//! contract.
//!
//! Color and modifier mapping is private: applications depend on `rstui-core`'s
//! `Color`/`Modifier`, never on crossterm's, so the backend stays swappable
//! (stronger isolation than ratatui's public conversion traits, per ADR 0001).

use std::io::{self, Write};

mod ansi;
mod snapshot;
pub use snapshot::print_snapshot;
#[cfg(not(windows))]
mod runs;

use crate::scroll::Scroll;
use crate::scroll_pane::{Motion, Pane};
use crossterm::cursor::{Hide, MoveTo, Show};
use crossterm::queue;
use crossterm::style::{
    Attribute as CtAttribute, Color as CtColor, Colors as CtColors, SetAttribute,
    SetBackgroundColor, SetColors, SetForegroundColor,
};
use crossterm::terminal::{Clear, ClearType};
use rstui_core::backend::Backend;
use rstui_core::buffer::{Buffer, Cell};
use rstui_core::geometry::{Position, Size};
use rstui_core::style::{Color, ColorLevel, Modifier};

/// Begin Synchronized Update (DECSET ?2026h). A terminal that supports the
/// mode buffers everything until the matching end and presents it atomically,
/// eliminating mid-frame tearing/flicker; terminals that don't support it
/// ignore the unknown private mode harmlessly, so it is emitted
/// unconditionally (no capability round-trip). Adopted from opentui's
/// lazy-per-frame wrap and Textual's `?2026` usage.
const BEGIN_SYNC: &[u8] = b"\x1b[?2026h";
/// End Synchronized Update (DECSET ?2026l) — present the buffered frame.
const END_SYNC: &[u8] = b"\x1b[?2026l";

// Query the current writer, even if a caller has replaced it through writer_mut.
type OutputReady<W> = fn(&W, Option<&std::task::Waker>) -> std::task::Poll<()>;

/// Terminal support for the REP escape sequence (CSI Ps b).
///
/// Support for repeating printable ASCII does not imply support for
/// Unicode. Choose only capabilities available at every hop, including
/// any terminal multiplexer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RepeatMode {
    /// Send every character literally.
    #[default]
    Disabled,
    /// Compress runs of printable ASCII.
    Ascii,
    /// Also compress repeated box-drawing and block characters (U+2500
    /// through U+259F) on terminals rendering them as one cell each.
    Graphics,
}

/// A [`Backend`] that renders rstui cells to a terminal via crossterm.
///
/// Wraps any [`Write`]: a real terminal handle in production
/// (`CrosstermBackend::new(std::io::stdout())`), or an in-memory buffer in
/// tests (`CrosstermBackend::new(Vec::new())`) so the emitted ANSI can be
/// asserted without a TTY. Construct one, hand it to
/// [`Terminal`](rstui_core::Terminal), and the frame driver runs the loop.
///
/// The terminal lifecycle (raw mode, alternate screen, mouse/paste/focus
/// capture, and panic-safe restore) is intentionally **not** owned here yet —
/// that is the next slice's RAII guard. This type is purely the drawing seam.
#[derive(Debug)]
pub struct CrosstermBackend<W: Write> {
    writer: W,
    /// The colour fidelity to render at. Every cell colour is
    /// [`Color::degrade`]d to this before mapping, so a truecolor theme never
    /// emits `38;2` escapes a 256/16-colour terminal cannot parse.
    color: ColorLevel,
    /// Per-frame assembly buffer: [`draw`](Backend::draw) queues the whole
    /// frame's ANSI here, then issues one `write_all` of it. Cleared (capacity
    /// retained) each frame, so steady state allocates nothing.
    frame: Vec<u8>,
    scroll_regions: bool,
    repeat: RepeatMode,
    column_margins: bool,
    fixed_size: Option<Size>,
    output: Option<OutputReady<W>>,
    // Direct access to the writer invalidates visibility, but a guard
    // must still restore a cursor previously hidden by this backend.
    visibility_known: bool,
    cursor_hidden: bool,
    // Preserve live resize detection. Only the open file is cached.
    #[cfg(unix)]
    tty: std::sync::OnceLock<Option<std::fs::File>>,
}

impl<W: Write> CrosstermBackend<W> {
    /// Wraps `writer` as a backend. Nothing is written until a draw is
    /// flushed. Defaults to [`ColorLevel::TrueColor`] (no downgrade); call
    /// [`with_color_level`](Self::with_color_level) — or, for a real terminal,
    /// [`detect_color_level`](Self::detect_color_level) — to degrade.
    #[must_use]
    pub const fn new(writer: W) -> Self {
        Self {
            writer,
            color: ColorLevel::TrueColor,
            frame: Vec::new(),
            scroll_regions: false,
            repeat: RepeatMode::Disabled,
            column_margins: false,
            fixed_size: None,
            output: None,
            visibility_known: false,
            cursor_hidden: false,
            #[cfg(unix)]
            tty: std::sync::OnceLock::new(),
        }
    }

    pub(crate) fn with_output_ready(mut self, ready: OutputReady<W>) -> Self {
        self.output = Some(ready);
        self
    }

    /// Reserve scratch bytes to assemble a synchronized update. The frame
    /// keeps this capacity across flushes. Larger updates can still grow it.
    /// With no explicit reservation, the first nonempty surface diff uses
    /// a bounded estimate based on the grid, even with REP compression.
    #[must_use]
    pub fn with_frame_capacity(mut self, bytes: usize) -> Self {
        self.frame.reserve(bytes.saturating_sub(self.frame.len()));
        self
    }

    /// Use an explicit viewport for recording or testing the full runtime
    /// against a memory writer without a TTY. Live backends omit this option
    /// so [`Backend::size`] tracks terminal resizes.
    #[must_use]
    pub const fn with_fixed_size(mut self, size: Size) -> Self {
        self.fixed_size = Some(size);
        self
    }

    /// Enable vertical scrolling and compact same-row cursor moves
    /// on a full-screen terminal supporting DECSTBM, SU/SD, CHA, CUD and BS.
    /// On Unix truecolor terminals this also groups disjoint ASCII runs by
    /// style to reduce repeated RGB escapes. Off for custom writers by default.
    /// The supplied shell enables this on known terminals unless the
    /// RSTUI_NO_SCROLL environment variable is present.
    #[must_use]
    pub fn with_scroll_regions(mut self, enabled: bool) -> Self {
        self.scroll_regions = enabled;
        self
    }

    /// Use REP (CSI Ps b) to compress long runs of the same printable ASCII
    /// character within a row and style. Limited to Unix truecolor output.
    /// Off by default. Enable only if the terminal and every intervening
    /// multiplexer implement REP. The shell accepts `RSTUI_REPEAT=1`.
    #[must_use]
    pub fn with_repeat_chars(self, enabled: bool) -> Self {
        self.with_repeat_mode(if enabled {
            RepeatMode::Ascii
        } else {
            RepeatMode::Disabled
        })
    }

    /// Set the REP capability used by the Unix truecolor writer. The
    /// shell accepts `RSTUI_REPEAT=graphics` for terminals supporting
    /// box drawing as well as ASCII. No escape crosses a row, style
    /// boundary, or unchanged gap in a run of graphics.
    #[must_use]
    pub fn with_repeat_mode(mut self, mode: RepeatMode) -> Self {
        self.repeat = mode;
        self
    }

    /// Allow DEC left/right margins for a copied pane when scroll regions
    /// are enabled. Opt in only on terminals and multiplexers implementing
    /// DECLRMM and DECSLRM. The shell accepts `RSTUI_COLUMN_SCROLL=1`.
    #[must_use]
    pub fn with_column_margins(mut self, enabled: bool) -> Self {
        self.column_margins = enabled;
        self
    }

    fn pane(&self, previous: &Buffer, current: &Buffer) -> Option<Pane> {
        if self.column_margins && self.scroll_regions {
            Pane::detect(previous, current)
        } else {
            None
        }
    }

    /// Render at `level`, degrading every colour to fit it.
    #[must_use]
    pub fn with_color_level(mut self, level: ColorLevel) -> Self {
        self.color = level;
        self
    }

    /// The colour level this backend renders at.
    #[must_use]
    pub fn color_level(&self) -> ColorLevel {
        self.color
    }

    /// Detect the terminal's colour fidelity from the environment — the
    /// conservative, no-round-trip ladder distilled from the Rich / opentui
    /// deep dive: `FORCE_COLOR` (explicit override) → `NO_COLOR` →
    /// not-a-terminal → `COLORTERM` (`truecolor`/`24bit`) → `TERM`
    /// (`*-256color` ⇒ 256, `dumb` ⇒ none, otherwise the 16-colour floor) →
    /// 256-colour default. `run_app` applies this automatically.
    #[must_use]
    pub fn detect_color_level() -> ColorLevel {
        color_level_from(
            |k| std::env::var(k).ok(),
            std::io::IsTerminal::is_terminal(&std::io::stdout()),
        )
    }

    /// The wrapped writer, e.g. to assert on emitted bytes in tests.
    #[must_use]
    pub fn writer(&self) -> &W {
        &self.writer
    }

    /// The wrapped writer, mutably.
    ///
    /// Invalidates cursor visibility because raw writes can change it.
    pub fn writer_mut(&mut self) -> &mut W {
        self.visibility_known = false;
        &mut self.writer
    }

    pub(crate) fn cursor_hidden(&self) -> bool {
        self.cursor_hidden
    }
    fn queue_colors(&mut self, fg: Color, bg: Color) -> io::Result<()> {
        let colors = CtColors::new(to_crossterm_color(fg), to_crossterm_color(bg));
        queue!(self.frame, SetColors(colors))
    }
    fn write_frame<'a, I>(
        &mut self,
        cells: impl FnOnce() -> I,
        scroll: Option<Motion>,
        surface: Option<(&Buffer, &Buffer)>,
        partial: Option<rstui_core::Rect>,
    ) -> io::Result<()>
    where
        I: IntoIterator<Item = (Position, &'a Cell)>,
    {
        // The running terminal state. A fresh frame starts from the terminal
        // defaults; we only emit an escape when a cell departs from it.
        let mut fg = Color::Reset;
        let mut bg = Color::Reset;
        let mut modifier = Modifier::EMPTY;
        let mut last_pos: Option<Position> = None;
        #[cfg(not(windows))]
        let mut known_column = false;
        #[cfg(not(windows))]
        let right = surface.map_or(0, |(_, current)| current.area().right());
        // Copied out so the per-cell `degrade` does not borrow `self` while
        // `self.writer` is borrowed mutably below.
        let level = self.color;
        #[cfg(not(windows))]
        let direct_colors = !crossterm::style::Colored::ansi_color_disabled_memoized();

        // Assemble the whole frame in the reused scratch buffer. `queue!` into
        // a `Vec<u8>` is `extend_from_slice` — no syscall, no stdout lock —
        // versus crossterm writing every fragment straight through to the
        // device. One `write_all` of `self.frame` at the end replaces tens of
        // thousands of per-fragment writes. `clear` keeps the allocation.
        self.frame.clear();

        #[cfg(not(windows))]
        let ordered = self.repeat == RepeatMode::Disabled && !self.scroll_regions;
        #[cfg(not(windows))]
        let group = (!ordered || surface.is_some() && partial.is_none())
            && direct_colors
            && level == ColorLevel::TrueColor;
        #[cfg(windows)]
        let group = {
            let _ = (surface, partial);
            false
        };
        let mut emit = |pos: Position,
                        cell: &Cell,
                        text: &[u8],
                        last_offset: u16|
         -> io::Result<()> {
            // Lazily open a synchronized update on the first changed cell, so
            // the whole repaint is presented atomically. Doing it here (not in
            // `flush`) keeps the invariant below: an empty diff never enters
            // this loop, so `self.frame` stays empty and *zero* bytes are
            // written.
            let first = last_pos.is_none();
            if first {
                if self.frame.capacity() == 0 {
                    if let Some((_, current)) = surface {
                        // A mostly blank first paint can compress extremely
                        // well. Plan for a later, styled repaint too. Two
                        // bytes/cell rounded up to the next growth step,
                        // capped at 128 KiB even on very large grids.
                        let cells = current.cells().len().min(65_536);
                        self.frame.reserve((2 * cells).next_power_of_two());
                    }
                }
                self.frame.extend_from_slice(BEGIN_SYNC);
                if let Some(scroll) = scroll {
                    scroll.write(&mut self.frame)?;
                }
            }
            // `Print` advances the cursor one column, so a `MoveTo` is only
            // needed when this cell is not immediately right of the last one.
            // `checked_add` keeps the adjacency test overflow-safe at u16::MAX.
            let adjacent =
                matches!(last_pos, Some(p) if p.y == pos.y && p.x.checked_add(1) == Some(pos.x));
            // The cursor and the active truecolor style already match.
            // An adjacent ASCII cell needs one byte and no escape sequences.
            if adjacent
                && text.is_empty()
                && level == ColorLevel::TrueColor
                && matches!(cell.symbol, ' '..='~')
                && modifier == cell.modifier
                && fg == cell.fg
                && bg == cell.bg
            {
                last_pos = Some(pos);
                self.frame.push(cell.symbol as u8);
                return Ok(());
            }
            #[cfg(not(windows))]
            {
                if !adjacent {
                    if let Some(last) = last_pos.filter(|_| self.scroll_regions) {
                        ansi::reposition(&mut self.frame, last, pos, known_column, right);
                    } else {
                        ansi::move_to(&mut self.frame, pos);
                    }
                }
                // A wide glyph, combining mark or control makes the next
                // relative column ambiguous until an absolute address.
                known_column = (!adjacent || known_column) && matches!(cell.symbol, ' '..='~');
            }
            #[cfg(windows)]
            if !adjacent {
                queue!(self.frame, MoveTo(pos.x, pos.y))?;
            }
            last_pos = Some(Position::new(pos.x + last_offset, pos.y));

            if cell.modifier != modifier {
                write_modifier_diff(modifier, cell.modifier, &mut self.frame)?;
                modifier = cell.modifier;
            }
            // Degrade to the terminal's real fidelity *first*, then run the
            // running-state minimisation on the degraded colour. Tracking the
            // pre-degrade colour would re-emit an escape whenever the logical
            // colour changed even if both map to the same on-wire colour —
            // e.g. at `NoColor` every colour change would emit a redundant
            // `SetColors(Reset, Reset)`. Minimising on what is actually
            // written is both fewer bytes and the correct invariant.
            let dfg = cell.fg.degrade(level);
            let dbg = cell.bg.degrade(level);
            if dfg != fg || dbg != bg {
                #[cfg(not(windows))]
                if direct_colors {
                    ansi::colors(
                        &mut self.frame,
                        (first || dfg != fg).then_some(dfg),
                        (first || dbg != bg).then_some(dbg),
                    );
                } else {
                    self.queue_colors(dfg, dbg)?;
                }
                #[cfg(windows)]
                self.queue_colors(dfg, dbg)?;
                fg = dfg;
                bg = dbg;
            }
            // Print(char) writes exactly the UTF-8 bytes. Append them directly
            // to avoid a formatter and command dispatch for every glyph.
            if !text.is_empty() {
                #[cfg(not(windows))]
                if self.repeat != RepeatMode::Disabled && text.len() >= 8 {
                    if cell.symbol.is_ascii() {
                        ansi::repeat(&mut self.frame, text);
                        return Ok(());
                    }
                    // The row scanner only supplies non-ASCII text for
                    // identical three-byte glyphs in a single style.
                    // REP counts additional characters, not bytes.
                    if self.repeat == RepeatMode::Graphics
                        && matches!(cell.symbol, '\u{2500}'..='\u{259f}')
                    {
                        debug_assert_eq!(text.len(), 3 * (1 + usize::from(last_offset)));
                        debug_assert!(text.chunks_exact(3).all(|glyph| glyph == &text[..3]));
                        self.frame.extend_from_slice(&text[..3]);
                        ansi::repeat_last(&mut self.frame, u32::from(last_offset));
                        return Ok(());
                    }
                }
                self.frame.extend_from_slice(text);
            } else if cell.symbol.is_ascii() {
                self.frame.push(cell.symbol as u8);
            } else {
                self.frame
                    .extend_from_slice(cell.symbol.encode_utf8(&mut [0; 4]).as_bytes());
            }
            Ok(())
        };
        if group {
            #[cfg(not(windows))]
            match (surface, partial, scroll) {
                (Some((previous, current)), _, Some(Motion::Rows(motion))) => {
                    runs::scan(motion.rows(previous, current), &mut emit)?
                }
                (Some((previous, current)), covered, Some(Motion::Pane(motion))) => {
                    let pinned = covered.unwrap_or(rstui_core::Rect::ZERO);
                    runs::scan(motion.rows(previous, current, pinned), &mut emit)?
                }
                (Some((previous, current)), Some(covered), _) => {
                    runs::partial(previous, current, covered, &mut emit)?
                }
                (Some((previous, current)), None, _) if ordered => {
                    runs::full_ordered(previous, current, &mut emit)?
                }
                (Some((previous, current)), None, _) => runs::full(previous, current, &mut emit)?,
                (None, _, _) => runs::clustered(cells(), None, &mut emit)?,
            }
        } else {
            for (pos, cell) in cells() {
                emit(pos, cell, &[], 0)?;
            }
        }

        // Leave the terminal in a clean state for whatever is drawn next — but
        // only if anything was drawn. An empty diff (an idle frame in rstui's
        // per-frame loop) must produce zero bytes.
        if last_pos.is_some() {
            queue!(
                self.frame,
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
            )?;
            write_attribute(&mut self.frame, CtAttribute::Reset)?;
            // Close the synchronized update opened on the first cell.
            self.frame.extend_from_slice(END_SYNC);
            // The single device write for the entire frame.
            self.writer.write_all(&self.frame)?;
        }
        Ok(())
    }
}

impl<W: Write> Backend for CrosstermBackend<W> {
    type Error = io::Error;

    fn prefers_full_row_scroll(&self) -> bool {
        self.scroll_regions && !self.column_margins
    }

    fn poll_frame_ready(&mut self, waker: Option<&std::task::Waker>) -> std::task::Poll<()> {
        self.output
            .map_or(std::task::Poll::Ready(()), |poll| poll(&self.writer, waker))
    }

    fn draw<'a, I>(&mut self, cells: I) -> io::Result<()>
    where
        I: IntoIterator<Item = (Position, &'a Cell)>,
    {
        self.write_frame(|| cells, None, None, None)
    }

    fn draw_diff(&mut self, previous: &Buffer, current: &Buffer) -> io::Result<()> {
        if let Some(pane) = self.pane(previous, current) {
            return self.write_frame(
                || pane.changes(previous, current, rstui_core::Rect::ZERO),
                Some(Motion::Pane(pane)),
                Some((previous, current)),
                None,
            );
        }
        if self.scroll_regions {
            if let Some(scroll) = Scroll::detect(previous, current) {
                return self.write_frame(
                    || scroll.changes(previous, current),
                    Some(Motion::Rows(scroll)),
                    Some((previous, current)),
                    None,
                );
            }
        }
        self.write_frame(
            || current.diff_iter(previous),
            None,
            Some((previous, current)),
            None,
        )
    }

    fn draw_partial(&mut self, diff: rstui_core::backend::PartialDiff<'_>) -> io::Result<()> {
        if let Some(pane) = self.pane(diff.previous(), diff.current()) {
            return self.write_frame(
                || pane.changes(diff.previous(), diff.current(), diff.unchanged()),
                Some(Motion::Pane(pane)),
                Some((diff.previous(), diff.current())),
                Some(diff.unchanged()),
            );
        }
        // The row scanner uses absolute half-open ranges. Respect the
        // generic iterator for buffers constructed with noncanonical edges.
        let area = diff.current().area();
        let rows = (area == diff.previous().area()
            && area.x.checked_add(area.width).is_some()
            && area.y.checked_add(area.height).is_some())
        .then_some(diff.unchanged());
        self.write_frame(
            || diff.changes(),
            None,
            Some((diff.previous(), diff.current())),
            rows,
        )
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        if !self.visibility_known || !self.cursor_hidden {
            self.visibility_known = false;
            self.cursor_hidden = true;
            queue!(self.writer, Hide)?;
            self.visibility_known = true;
        }
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        if !self.visibility_known || self.cursor_hidden {
            self.visibility_known = false;
            queue!(self.writer, Show)?;
            self.cursor_hidden = false;
            self.visibility_known = true;
        }
        Ok(())
    }

    fn cursor_position(&mut self) -> io::Result<Position> {
        // Queries the terminal device, not the writer: the one read path that
        // needs a real TTY (ADR 0001 testing layer L4c), so it is not covered
        // by the in-memory tests below.
        let (x, y) = crossterm::cursor::position()?;
        Ok(Position::new(x, y))
    }

    fn set_cursor_position(&mut self, position: Position) -> io::Result<()> {
        queue!(self.writer, MoveTo(position.x, position.y))
    }

    fn clear(&mut self) -> io::Result<()> {
        // Clear the screen, home the cursor, and **purge scrollback**
        // (ED 3, `ESC[3J`) so a full redraw doesn't leave stale history
        // scrollable above the frame — the PI/opentui full-redraw sequence.
        // `ClearType::All` is `ESC[2J`; the raw `ESC[3J` is emitted directly
        // so it is independent of the crossterm version's `ClearType` set.
        queue!(self.writer, Clear(ClearType::All), MoveTo(0, 0))?;
        self.writer.write_all(b"\x1b[3J")
    }

    fn size(&self) -> io::Result<Size> {
        if let Some(size) = self.fixed_size {
            return Ok(size);
        }
        // Query the controlling terminal on every draw, as crossterm
        // does. Reuse one descriptor for this backend's lifetime. If a
        // controlling tty is unavailable or becomes unusable, preserve
        // crossterm's stdout and platform fallbacks.
        #[cfg(unix)]
        if let Some(tty) = self
            .tty
            .get_or_init(|| std::fs::File::open("/dev/tty").ok())
        {
            if let Ok(size) = rustix::termios::tcgetwinsize(tty) {
                return Ok(Size::new(size.ws_col, size.ws_row));
            }
        }
        let (width, height) = crossterm::terminal::size()?;
        Ok(Size::new(width, height))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.writer
            .flush()
            .inspect_err(|_| self.visibility_known = false)
    }
}

/// Maps an rstui [`Color`] to its crossterm equivalent.
///
/// The named colors follow the standard ANSI palette, where the "normal"
/// indices 0–7 are crossterm's `Dark*` variants and the "bright" indices 8–15
/// are crossterm's plain variants (e.g. rstui `Red` is ANSI index 1 ==
/// crossterm `DarkRed`; rstui `LightRed` is index 9 == crossterm `Red`). This
/// is the proven ratatui correspondence, matching crossterm 0.29's own color
/// table.
fn to_crossterm_color(color: Color) -> CtColor {
    match color {
        Color::Reset => CtColor::Reset,
        Color::Black => CtColor::Black,
        Color::Red => CtColor::DarkRed,
        Color::Green => CtColor::DarkGreen,
        Color::Yellow => CtColor::DarkYellow,
        Color::Blue => CtColor::DarkBlue,
        Color::Magenta => CtColor::DarkMagenta,
        Color::Cyan => CtColor::DarkCyan,
        Color::Gray => CtColor::Grey,
        Color::DarkGray => CtColor::DarkGrey,
        Color::LightRed => CtColor::Red,
        Color::LightGreen => CtColor::Green,
        Color::LightYellow => CtColor::Yellow,
        Color::LightBlue => CtColor::Blue,
        Color::LightMagenta => CtColor::Magenta,
        Color::LightCyan => CtColor::Cyan,
        Color::White => CtColor::White,
        Color::Indexed(i) => CtColor::AnsiValue(i),
        Color::Rgb(r, g, b) => CtColor::Rgb { r, g, b },
    }
}

/// Pure colour-capability detection: the conservative environment ladder,
/// factored out of [`CrosstermBackend::detect_color_level`] so it is unit
/// testable with no process-wide env mutation. `get` resolves an env var;
/// `is_tty` is whether stdout is a real terminal.
///
/// Order (highest precedence first): `FORCE_COLOR` explicit override →
/// `NO_COLOR` (any value disables, per no-color.org) → not-a-terminal →
/// `COLORTERM` ∈ {`truecolor`,`24bit`} → `TERM` ladder. The point is to
/// **never** assume truecolor: a terminal must positively advertise it.
fn color_level_from(get: impl Fn(&str) -> Option<String>, is_tty: bool) -> ColorLevel {
    if let Some(f) = get("FORCE_COLOR") {
        return match f.trim() {
            "0" | "false" => ColorLevel::NoColor,
            "1" | "true" | "" => ColorLevel::Ansi16,
            "2" => ColorLevel::Ansi256,
            _ => ColorLevel::TrueColor,
        };
    }
    if get("NO_COLOR").is_some() {
        return ColorLevel::NoColor;
    }
    if !is_tty {
        return ColorLevel::NoColor;
    }
    if let Some(ct) = get("COLORTERM") {
        let ct = ct.trim().to_ascii_lowercase();
        if ct == "truecolor" || ct == "24bit" {
            return ColorLevel::TrueColor;
        }
    }
    match get("TERM") {
        // Unset but a real terminal: a safe modern floor, not truecolor.
        None => ColorLevel::Ansi256,
        Some(t) => {
            let t = t.trim().to_ascii_lowercase();
            if t.is_empty() || t == "dumb" {
                ColorLevel::NoColor
            } else if t.contains("256color") || t.contains("-256") {
                ColorLevel::Ansi256
            } else {
                // A known terminal that did not advertise more: 16-colour.
                ColorLevel::Ansi16
            }
        }
    }
}

// Keep crossterm dispatch for Windows and uncommon attributes.
fn write_attribute(w: &mut impl Write, attr: CtAttribute) -> io::Result<()> {
    #[cfg(not(windows))]
    if let Some(bytes) = ansi::attribute(attr) {
        return w.write_all(bytes);
    }
    queue!(w, SetAttribute(attr))
}

/// Queues the minimal `SetAttribute` sequence to move the terminal from the
/// `from` attribute set to `to`.
///
/// Mirrors ratatui's proven ordering, including the subtlety that crossterm's
/// intensity reset (`NormalIntensity`) clears bold *and* dim together, so any
/// attribute that survives the reset must be re-applied afterwards. Getting
/// this wrong is a real terminal-correctness bug, so the proven sequence is
/// reproduced rather than reinvented. rstui's [`Modifier`] has no `Sub`
/// operator; [`Modifier::difference`] is the identical set subtraction.
fn write_modifier_diff(from: Modifier, to: Modifier, w: &mut impl Write) -> io::Result<()> {
    modifier_changes(from, to, |attr| write_attribute(w, attr))
}

fn modifier_changes(
    from: Modifier,
    to: Modifier,
    mut emit: impl FnMut(CtAttribute) -> io::Result<()>,
) -> io::Result<()> {
    let removed = from.difference(to);
    if removed.contains(Modifier::REVERSED) {
        emit(CtAttribute::NoReverse)?;
    }

    // Bold and Dim are both cleared only by resetting intensity; any of the
    // two that should remain on must then be re-applied.
    let reset_intensity = removed.contains(Modifier::BOLD) || removed.contains(Modifier::DIM);
    if reset_intensity {
        emit(CtAttribute::NormalIntensity)?;
        if to.contains(Modifier::DIM) {
            emit(CtAttribute::Dim)?;
        }
        if to.contains(Modifier::BOLD) {
            emit(CtAttribute::Bold)?;
        }
    }

    if removed.contains(Modifier::ITALIC) {
        emit(CtAttribute::NoItalic)?;
    }
    if removed.contains(Modifier::UNDERLINED) {
        emit(CtAttribute::NoUnderline)?;
    }
    if removed.contains(Modifier::CROSSED_OUT) {
        emit(CtAttribute::NotCrossedOut)?;
    }
    if removed.contains(Modifier::HIDDEN) {
        emit(CtAttribute::NoHidden)?;
    }
    let reset_blink =
        removed.contains(Modifier::SLOW_BLINK) || removed.contains(Modifier::RAPID_BLINK);
    if reset_blink {
        emit(CtAttribute::NoBlink)?;
    }

    let added = to.difference(from);
    if added.contains(Modifier::REVERSED) {
        emit(CtAttribute::Reverse)?;
    }
    if added.contains(Modifier::BOLD) && !reset_intensity {
        emit(CtAttribute::Bold)?;
    }
    if added.contains(Modifier::ITALIC) {
        emit(CtAttribute::Italic)?;
    }
    if added.contains(Modifier::UNDERLINED) {
        emit(CtAttribute::Underlined)?;
    }
    if added.contains(Modifier::DIM) && !reset_intensity {
        emit(CtAttribute::Dim)?;
    }
    if added.contains(Modifier::CROSSED_OUT) {
        emit(CtAttribute::CrossedOut)?;
    }
    if added.contains(Modifier::HIDDEN) {
        emit(CtAttribute::Hidden)?;
    }
    // NoBlink clears both modes. Restore a surviving mode as well.
    let blink = if reset_blink { to } else { added };
    if blink.contains(Modifier::SLOW_BLINK) {
        emit(CtAttribute::SlowBlink)?;
    }
    if blink.contains(Modifier::RAPID_BLINK) {
        emit(CtAttribute::RapidBlink)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::style::Print;

    /// Encodes a crossterm command sequence into a byte buffer so a test can
    /// state its expectation in crossterm terms (robust to the exact escape
    /// encoding) rather than hand-writing escape strings. The same technique
    /// ratatui uses to assert its backend output.
    fn encoded(build: impl FnOnce(&mut Vec<u8>) -> io::Result<()>) -> Vec<u8> {
        let mut out = Vec::new();
        build(&mut out).expect("in-memory writes never fail");
        out
    }

    fn cell(symbol: char, fg: Color, bg: Color, modifier: Modifier) -> Cell {
        Cell {
            symbol,
            fg,
            bg,
            modifier,
        }
    }

    /// Wrap an expected per-frame body in the synchronized-output markers the
    /// backend now emits around every non-empty diff (DECSET ?2026).
    fn synced(body: Vec<u8>) -> Vec<u8> {
        let mut v = BEGIN_SYNC.to_vec();
        v.extend(body);
        v.extend_from_slice(END_SYNC);
        v
    }

    #[test]
    fn surface_scratch_is_lazy_and_survives_a_short_first_paint() {
        let empty = Buffer::empty(rstui_core::Rect::new(0, 0, 400, 120));
        let mut painted = empty.clone();
        painted.set_cell(Position::new(3, 5), 'a', rstui_core::Style::new());
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.draw_diff(&empty, &empty).unwrap();
        assert_eq!(backend.frame.capacity(), 0);
        backend.draw_diff(&empty, &painted).unwrap();
        let initial = backend.frame.capacity();
        assert!(initial >= 2 * 400 * 120);
        painted.fill_region(
            painted.area(),
            Cell {
                symbol: 'X',
                ..Cell::default()
            },
        );
        backend.draw_diff(&empty, &painted).unwrap();
        assert_eq!(backend.frame.capacity(), initial);

        // Explicitly sized for sparse output.
        let mut small = CrosstermBackend::new(Vec::new()).with_frame_capacity(4096);
        let capacity = small.frame.capacity();
        small.draw([(Position::new(0, 0), &Cell::EMPTY)]).unwrap();
        assert_eq!(small.frame.capacity(), capacity);
    }

    #[test]
    #[cfg(not(windows))]
    fn ordinary_ordered_runs_match_streamed_cells_byte_for_byte() {
        use rstui_core::{Rect, Style};
        for width in [1, 31, 400, 2047, 2048, 4127] {
            let area = Rect::new(7, 13, width, 8);
            let mut old = Buffer::empty(area);
            let mut new = Buffer::empty(area);
            let plain = Style::new().bg(Color::Rgb(1, 2, 3));
            new.paint_region(area, ' ', plain);
            for (line, symbol) in ['─', '╭', '│', 'A', 'β', '🦀'].into_iter().enumerate() {
                let y = area.y + line as u16;
                new.paint_region(Rect::new(area.x, y, width, 1), symbol, plain);
                for x in (area.x..area.right()).step_by(23) {
                    let pos = Position::new(x, y);
                    old.set_cell(pos, symbol, plain);
                    new.set_str(Position::new(x + 1, y), "f1", plain.fg(Color::Red));
                }
            }
            for (before, after) in [(&old, &new), (&new, &old), (&new, &new)] {
                let backend =
                    || CrosstermBackend::new(Vec::new()).with_color_level(ColorLevel::TrueColor);
                let mut streamed = backend();
                let mut ordered = backend();
                streamed.draw(after.diff_iter(before)).unwrap();
                ordered.draw_diff(before, after).unwrap();
                assert_eq!(streamed.writer(), ordered.writer(), "width {width}");
            }
        }
    }

    #[test]
    fn empty_diff_emits_zero_bytes() {
        let mut backend = CrosstermBackend::new(Vec::new());
        let empty: Vec<(Position, &Cell)> = Vec::new();
        backend.draw(empty).unwrap();
        assert!(
            backend.writer().is_empty(),
            "an idle frame must produce no output, got {:?}",
            backend.writer()
        );
    }

    #[test]
    fn single_cell_emits_move_attrs_colors_print_then_reset() {
        let c = cell('┌', Color::Red, Color::Blue, Modifier::BOLD);
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.draw([(Position::new(2, 3), &c)]).unwrap();

        let expected = encoded(|w| {
            queue!(
                w,
                MoveTo(2, 3),
                SetAttribute(CtAttribute::Bold),
                SetColors(CtColors::new(CtColor::DarkRed, CtColor::DarkBlue)),
                Print('┌'),
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
                SetAttribute(CtAttribute::Reset),
            )
        });
        assert_eq!(backend.writer(), &synced(expected));
    }

    #[test]
    fn contiguous_run_moves_once_and_a_gap_forces_a_new_move() {
        let a = cell('a', Color::Reset, Color::Reset, Modifier::EMPTY);
        let b = cell('b', Color::Reset, Color::Reset, Modifier::EMPTY);
        let d = cell('d', Color::Reset, Color::Reset, Modifier::EMPTY);

        let mut backend = CrosstermBackend::new(Vec::new());
        backend
            .draw([
                (Position::new(0, 0), &a),
                (Position::new(1, 0), &b),
                // gap at x = 2: not adjacent, so a fresh MoveTo is required.
                (Position::new(3, 0), &d),
            ])
            .unwrap();

        let expected = encoded(|w| {
            queue!(
                w,
                MoveTo(0, 0),
                Print('a'),
                Print('b'),
                MoveTo(3, 0),
                Print('d'),
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
                SetAttribute(CtAttribute::Reset),
            )
        });
        assert_eq!(backend.writer(), &synced(expected));
    }

    #[cfg(not(windows))]
    #[test]
    fn same_row_gaps_and_color_changes_only_send_the_missing_state() {
        if crossterm::style::Colored::ansi_color_disabled_memoized() {
            return;
        }
        use crossterm::cursor::MoveToColumn;
        let mut backend = CrosstermBackend::new(Vec::new()).with_scroll_regions(true);
        let a = cell('a', Color::Red, Color::Blue, Modifier::EMPTY);
        let b = cell('b', Color::Green, Color::Blue, Modifier::EMPTY);
        let c = cell('c', Color::Green, Color::Reset, Modifier::EMPTY);
        backend
            .draw([
                (Position::new(2, 3), &a),
                (Position::new(8, 3), &b),
                (Position::new(9, 4), &c),
            ])
            .unwrap();
        let expected = encoded(|w| {
            queue!(
                w,
                MoveTo(2, 3),
                SetColors(CtColors::new(CtColor::DarkRed, CtColor::DarkBlue)),
                Print('a'),
                MoveToColumn(8),
                SetForegroundColor(CtColor::DarkGreen),
                Print('b'),
                MoveTo(9, 4),
                SetBackgroundColor(CtColor::Reset),
                Print('c'),
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
                SetAttribute(CtAttribute::Reset)
            )
        });
        assert_eq!(backend.writer(), &synced(expected));
    }

    #[test]
    fn long_ascii_runs_preserve_transitions_gaps_unicode_and_cursor_position() {
        let c = |symbol| {
            cell(
                symbol,
                Color::Rgb(17, 116, 203),
                Color::Indexed(235),
                Modifier::BOLD,
            )
        };
        let mut cells: Vec<_> = (0..400).map(|x| (Position::new(x, 1), c('r'))).collect();
        cells[178].1.symbol = 'Δ';
        cells[233].1.modifier = Modifier::EMPTY;
        cells.extend([(Position::new(2, 3), c('z')), (Position::new(4, 3), c('!'))]);
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.draw(cells.iter().map(|(p, c)| (*p, c))).unwrap();

        let expected = encoded(|w| {
            queue!(
                w,
                MoveTo(0, 1),
                SetAttribute(CtAttribute::Bold),
                SetColors(CtColors::new(
                    CtColor::Rgb {
                        r: 17,
                        g: 116,
                        b: 203
                    },
                    CtColor::AnsiValue(235)
                )),
                Print("r".repeat(178)),
                Print('Δ'),
                Print("r".repeat(54)),
                SetAttribute(CtAttribute::NormalIntensity),
                Print('r'),
                SetAttribute(CtAttribute::Bold),
                Print("r".repeat(166)),
                MoveTo(2, 3),
                Print('z'),
                MoveTo(4, 3),
                Print('!'),
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
                SetAttribute(CtAttribute::Reset),
            )
        });
        assert_eq!(backend.writer(), &synced(expected));
    }

    #[test]
    fn running_color_and_modifier_state_is_not_re_emitted() {
        // Two adjacent cells sharing style: the color/attribute escapes must
        // appear exactly once, not per cell.
        let a = cell('a', Color::Green, Color::Reset, Modifier::ITALIC);
        let b = cell('b', Color::Green, Color::Reset, Modifier::ITALIC);

        let mut backend = CrosstermBackend::new(Vec::new());
        backend
            .draw([(Position::new(0, 0), &a), (Position::new(1, 0), &b)])
            .unwrap();

        let expected = encoded(|w| {
            queue!(
                w,
                MoveTo(0, 0),
                SetAttribute(CtAttribute::Italic),
                SetColors(CtColors::new(CtColor::DarkGreen, CtColor::Reset)),
                Print('a'),
                Print('b'),
                SetForegroundColor(CtColor::Reset),
                SetBackgroundColor(CtColor::Reset),
                SetAttribute(CtAttribute::Reset),
            )
        });
        assert_eq!(backend.writer(), &synced(expected));
    }

    #[test]
    fn non_empty_frame_is_wrapped_in_synchronized_output() {
        // A non-empty diff must open with BSU (?2026h) and close with ESU
        // (?2026l) so the terminal presents the repaint atomically (no
        // mid-frame tearing). The markers bracket the *entire* frame,
        // including the trailing SGR reset.
        let c = cell('z', Color::Reset, Color::Reset, Modifier::EMPTY);
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.draw([(Position::new(0, 0), &c)]).unwrap();

        let out = backend.writer();
        assert!(
            out.starts_with(BEGIN_SYNC),
            "frame must open with \\x1b[?2026h, got {out:?}"
        );
        assert!(
            out.ends_with(END_SYNC),
            "frame must close with \\x1b[?2026l, got {out:?}"
        );
        // Exactly one wrap (markers are not re-emitted per cell).
        assert_eq!(
            out.windows(BEGIN_SYNC.len())
                .filter(|w| *w == BEGIN_SYNC)
                .count(),
            1
        );
    }

    #[test]
    fn empty_frame_is_not_wrapped_in_synchronized_output() {
        // The "idle frame = zero bytes" invariant must survive the wrap: an
        // empty diff opens no synchronized update at all.
        let mut backend = CrosstermBackend::new(Vec::new());
        let empty: Vec<(Position, &Cell)> = Vec::new();
        backend.draw(empty).unwrap();
        assert!(backend.writer().is_empty());
    }

    /// A writer that distinguishes bytes written from explicit flushes, so the
    /// "queue, do not execute" contract is directly assertable.
    #[derive(Default)]
    struct CountingWriter {
        buf: Vec<u8>,
        flushes: usize,
    }

    impl Write for CountingWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.buf.extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            Ok(())
        }
    }

    #[test]
    fn raw_writer_invalidates_the_last_visibility_request() {
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.hide_cursor().unwrap();
        backend.hide_cursor().unwrap();
        queue!(backend.writer_mut(), Show).unwrap();
        backend.hide_cursor().unwrap();
        assert_eq!(backend.writer(), &encoded(|w| queue!(w, Hide, Show, Hide)));
    }

    #[test]
    fn queues_until_flushed() {
        let mut backend = CrosstermBackend::new(CountingWriter::default());

        backend.hide_cursor().unwrap();
        backend.set_cursor_position(Position::new(4, 2)).unwrap();
        backend.clear().unwrap();

        // Bytes are buffered, but nothing has been flushed to the device: the
        // deliberate divergence from ratatui's `execute!` one-shots.
        assert!(!backend.writer().buf.is_empty());
        assert_eq!(backend.writer().flushes, 0);

        backend.flush().unwrap();
        assert_eq!(backend.writer().flushes, 1);
    }

    #[test]
    fn cursor_and_clear_queue_the_expected_sequences() {
        let mut backend = CrosstermBackend::new(Vec::new());
        backend.hide_cursor().unwrap();
        backend.show_cursor().unwrap();
        backend.set_cursor_position(Position::new(7, 9)).unwrap();
        backend.clear().unwrap();

        let mut expected = encoded(|w| {
            queue!(
                w,
                Hide,
                Show,
                MoveTo(7, 9),
                Clear(ClearType::All),
                MoveTo(0, 0)
            )
        });
        // clear() purges scrollback with a raw ED-3 after the queued commands.
        expected.extend_from_slice(b"\x1b[3J");
        assert_eq!(backend.writer(), &expected);
    }

    #[test]
    fn to_crossterm_color_maps_every_variant() {
        let cases = [
            (Color::Reset, CtColor::Reset),
            (Color::Black, CtColor::Black),
            (Color::Red, CtColor::DarkRed),
            (Color::Green, CtColor::DarkGreen),
            (Color::Yellow, CtColor::DarkYellow),
            (Color::Blue, CtColor::DarkBlue),
            (Color::Magenta, CtColor::DarkMagenta),
            (Color::Cyan, CtColor::DarkCyan),
            (Color::Gray, CtColor::Grey),
            (Color::DarkGray, CtColor::DarkGrey),
            (Color::LightRed, CtColor::Red),
            (Color::LightGreen, CtColor::Green),
            (Color::LightYellow, CtColor::Yellow),
            (Color::LightBlue, CtColor::Blue),
            (Color::LightMagenta, CtColor::Magenta),
            (Color::LightCyan, CtColor::Cyan),
            (Color::White, CtColor::White),
            (Color::Indexed(200), CtColor::AnsiValue(200)),
            (
                Color::Rgb(10, 20, 30),
                CtColor::Rgb {
                    r: 10,
                    g: 20,
                    b: 30,
                },
            ),
        ];
        for (rstui, expected) in cases {
            assert_eq!(
                to_crossterm_color(rstui),
                expected,
                "rstui {rstui:?} should map to crossterm {expected:?}",
            );
        }
    }

    #[test]
    fn modifier_diff_adds_removes_and_reapplies_intensity() {
        let attrs = |a: &[CtAttribute]| {
            encoded(|w| {
                for attr in a {
                    queue!(w, SetAttribute(*attr))?;
                }
                Ok(())
            })
        };

        for (keep, attr) in [
            (Modifier::SLOW_BLINK, CtAttribute::SlowBlink),
            (Modifier::RAPID_BLINK, CtAttribute::RapidBlink),
        ] {
            assert_eq!(
                encoded(|w| write_modifier_diff(
                    Modifier::SLOW_BLINK | Modifier::RAPID_BLINK,
                    keep,
                    w
                )),
                attrs(&[CtAttribute::NoBlink, attr])
            );
        }

        // Add a single attribute.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::EMPTY, Modifier::BOLD, w)),
            attrs(&[CtAttribute::Bold]),
        );
        // Remove bold: only `NormalIntensity`, nothing re-applied.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::BOLD, Modifier::EMPTY, w)),
            attrs(&[CtAttribute::NormalIntensity]),
        );
        // Bold -> Dim: the intensity reset clears bold, then Dim is applied.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::BOLD, Modifier::DIM, w)),
            attrs(&[CtAttribute::NormalIntensity, CtAttribute::Dim]),
        );
        // Bold|Dim -> Dim: bold is removed, so intensity is reset; Dim
        // survives the reset and must be re-applied afterwards.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::BOLD | Modifier::DIM, Modifier::DIM, w,)),
            attrs(&[CtAttribute::NormalIntensity, CtAttribute::Dim]),
        );
        // Dim -> Bold|Dim: nothing intensity-related is *removed*, so there is
        // no reset churn — only the newly added Bold is emitted.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::DIM, Modifier::BOLD | Modifier::DIM, w,)),
            attrs(&[CtAttribute::Bold]),
        );
        // Reversed toggles on and off independently of intensity.
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::EMPTY, Modifier::REVERSED, w)),
            attrs(&[CtAttribute::Reverse]),
        );
        assert_eq!(
            encoded(|w| write_modifier_diff(Modifier::REVERSED, Modifier::EMPTY, w)),
            attrs(&[CtAttribute::NoReverse]),
        );
        // No change emits nothing.
        assert!(encoded(|w| write_modifier_diff(Modifier::BOLD, Modifier::BOLD, w)).is_empty());
    }

    #[test]
    fn color_level_ladder_resolves_each_signal() {
        // A getter built from a fixed table; absent keys return None.
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| (*v).to_owned())
            }
        };

        // FORCE_COLOR is the explicit override and beats everything (incl. a
        // non-tty and NO_COLOR).
        assert_eq!(
            color_level_from(env(&[("FORCE_COLOR", "0"), ("NO_COLOR", "1")]), true),
            ColorLevel::NoColor
        );
        assert_eq!(
            color_level_from(env(&[("FORCE_COLOR", "1")]), false),
            ColorLevel::Ansi16
        );
        assert_eq!(
            color_level_from(env(&[("FORCE_COLOR", "2")]), false),
            ColorLevel::Ansi256
        );
        assert_eq!(
            color_level_from(env(&[("FORCE_COLOR", "3")]), false),
            ColorLevel::TrueColor
        );
        // NO_COLOR (any value) disables colour.
        assert_eq!(
            color_level_from(env(&[("NO_COLOR", ""), ("COLORTERM", "truecolor")]), true),
            ColorLevel::NoColor
        );
        // Not a terminal (piped) ⇒ no colour.
        assert_eq!(
            color_level_from(env(&[("COLORTERM", "truecolor")]), false),
            ColorLevel::NoColor
        );
        // COLORTERM must positively advertise 24-bit.
        assert_eq!(
            color_level_from(env(&[("COLORTERM", "truecolor")]), true),
            ColorLevel::TrueColor
        );
        assert_eq!(
            color_level_from(env(&[("COLORTERM", "24bit")]), true),
            ColorLevel::TrueColor
        );
        // TERM ladder.
        assert_eq!(
            color_level_from(env(&[("TERM", "xterm-256color")]), true),
            ColorLevel::Ansi256
        );
        assert_eq!(
            color_level_from(env(&[("TERM", "dumb")]), true),
            ColorLevel::NoColor
        );
        assert_eq!(
            color_level_from(env(&[("TERM", "xterm")]), true),
            ColorLevel::Ansi16
        );
        // A real terminal with no signals at all: the 256-colour floor, NOT
        // truecolor (the whole point — never assume 24-bit).
        assert_eq!(color_level_from(env(&[]), true), ColorLevel::Ansi256);
    }

    #[test]
    fn draw_degrades_truecolor_to_the_detected_level() {
        let draw_one = |level: ColorLevel, color: Color| -> Vec<u8> {
            let c = cell('x', color, Color::Reset, Modifier::EMPTY);
            let mut b = CrosstermBackend::new(Vec::new()).with_color_level(level);
            b.draw([(Position::new(0, 0), &c)]).unwrap();
            b.writer().clone()
        };
        let red = Color::Rgb(255, 0, 0);

        // TrueColor passes 24-bit through unchanged.
        let truecolor = draw_one(ColorLevel::TrueColor, red);
        // Ansi256 must emit the *degraded index*, identical to drawing the
        // already-degraded `Indexed` at full fidelity — and different from
        // the truecolor bytes.
        let as256 = draw_one(ColorLevel::Ansi256, red);
        assert_eq!(
            as256,
            draw_one(ColorLevel::TrueColor, Color::Indexed(red.to_indexed()))
        );
        assert_ne!(as256, truecolor, "256 must not emit the 38;2 truecolor SGR");
        // Ansi16 collapses to the nearest 0–15 index.
        let as16 = draw_one(ColorLevel::Ansi16, red);
        assert_eq!(
            as16,
            draw_one(ColorLevel::TrueColor, Color::Indexed(red.to_ansi16()))
        );
        // NoColor strips the colour entirely (distinct from every above).
        let none = draw_one(ColorLevel::NoColor, red);
        assert_ne!(none, truecolor);
        assert_ne!(none, as256);
    }
}
