//! Compare two applications after each input and reduce a failing trace.
//!
//! Use the normal [`Harness`] for both apps. [`replay`] compares styled cells,
//! cursor and exit state. [`replay_with`] also accepts domain events and
//! checks such as [`compare_hits`]. Supply deterministic implementations of
//! any commands. Both apps run their own effects, including during reduction.
//!
//! ```
//! use rstui_runtime::{App, Cmd, Frame, Harness, differential::{replay, sample, Step}};
//! use rstui_core::KeyCode;
//! struct Empty;
//! impl App for Empty {
//!     type Message = ();
//!     fn update(&mut self, _: ()) -> Cmd<()> { Cmd::none() }
//!     fn view(&self, _: &mut Frame<'_>) {}
//! }
//! let pool = [Step::key(KeyCode::Down), Step::resize(80, 25), Step::Tick];
//! let trace: Vec<_> = sample(42, &pool).take(100).cloned().collect();
//! let mut reference = Harness::new(Empty, 40, 12);
//! let mut actual = Harness::new(Empty, 40, 12);
//! replay(&mut reference, &mut actual, &trace).unwrap();
//! ```

use crate::{App, Event, Harness};
use rstui_core::{Cell, KeyCode, KeyEvent, Position, Rect, Size, TestBackend};
use std::fmt;

/// An input shared by apps with potentially different message types.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// An input event. A resize also changes the test surface.
    Input(Event),
    /// Advance one deterministic [timer period](Harness::tick).
    Tick,
}

impl Step {
    /// One unmodified key press.
    #[must_use]
    pub const fn key(code: KeyCode) -> Self {
        Self::Input(Event::Key(KeyEvent::from_code(code)))
    }

    /// Change the test surface and deliver a resize event.
    #[must_use]
    pub const fn resize(width: u16, height: u16) -> Self {
        Self::Input(Event::Resize(Size::new(width, height)))
    }

    /// Apply this input to one app. A paste clones its owned string.
    pub fn apply<A: App>(&self, app: &mut Harness<A>) {
        match self {
            Self::Input(Event::Resize(size)) => app.resize(size.width, size.height),
            Self::Input(event) => app.handle(event.clone()),
            Self::Tick => app.tick(),
        }
    }
}

/// What diverged at a given frame. The first app supplies expected values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Difference {
    /// One app exited and the other is still running.
    Running {
        /// Reference state.
        expected: bool,
        /// Observed state.
        actual: bool,
    },
    /// The display rectangles differ.
    Area {
        /// Reference rectangle.
        expected: Rect,
        /// Observed rectangle.
        actual: Rect,
    },
    /// First unequal symbol or style in row-major order.
    Cell {
        /// Absolute position on the display.
        at: Position,
        /// Reference cell.
        expected: Cell,
        /// Observed cell.
        actual: Cell,
    },
    /// The position of a visible cursor, or `None` for a hidden cursor.
    Cursor {
        /// Reference cursor.
        expected: Option<Position>,
        /// Observed cursor.
        actual: Option<Position>,
    },
    /// First position where the two hit tests disagree.
    Hit(Position),
    /// An app-specific assertion, for example the selected row ID.
    Check(&'static str),
}

/// The first mismatch in a replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divergence {
    /// Number of inputs applied. Zero identifies the initial frame.
    pub after: usize,
    /// The observed discrepancy.
    pub difference: Difference,
}

impl fmt::Display for Divergence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "after {} inputs, {:?}", self.after, self.difference)
    }
}
impl std::error::Error for Divergence {}

/// Check the whole rendered surface, even cells outside the damage region.
/// Compares style as well as text. No snapshots or change lists are built.
///
/// # Errors
/// Return the first mismatching rectangle, cell or visible cursor.
pub fn compare_screens(reference: &TestBackend, subject: &TestBackend) -> Result<(), Difference> {
    let left = reference.buffer();
    let right = subject.buffer();
    let area = left.area();
    if area != right.area() {
        return Err(Difference::Area {
            expected: area,
            actual: right.area(),
        });
    }
    for (i, (&expected, &actual)) in left.cells().iter().zip(right.cells()).enumerate() {
        if expected != actual {
            // There are no cells, and therefore no division, at zero width.
            let width = usize::from(area.width);
            let at = Position::new(area.x + (i % width) as u16, area.y + (i / width) as u16);
            return Err(Difference::Cell {
                at,
                expected,
                actual,
            });
        }
    }
    let expected = reference.visible_cursor();
    let actual = subject.visible_cursor();
    if expected != actual {
        return Err(Difference::Cursor { expected, actual });
    }
    Ok(())
}

/// Compare the hit target of every cell in `area`, in reading order.
/// Both callbacks can return borrowed values or stable IDs.
///
/// # Errors
/// Return the first position where the two targets differ.
pub fn compare_hits<T: PartialEq>(
    area: Rect,
    mut reference: impl FnMut(Position) -> T,
    mut subject: impl FnMut(Position) -> T,
) -> Result<(), Difference> {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let at = Position::new(x, y);
            if reference(at) != subject(at) {
                return Err(Difference::Hit(at));
            }
        }
    }
    Ok(())
}

/// Replay the same sequence from the current state of both harnesses.
///
/// # Errors
/// Return the first discrepancy, leaving both harnesses at that frame.
pub fn replay<A: App, B: App>(
    reference: &mut Harness<A>,
    subject: &mut Harness<B>,
    steps: &[Step],
) -> Result<(), Divergence> {
    replay_with(
        reference,
        subject,
        steps,
        |a, b, step| {
            step.apply(a);
            step.apply(b);
        },
        |_, _| Ok(()),
    )
}

/// Compare the initial state and every subsequent frame, including exit.
/// Pass the same domain operation to both apps in `apply`. The optional
/// checks in `inspect` run after equal screens and exit states, including
/// at step zero. They can compare hit targets or the app model.
///
/// # Errors
/// Return the first discrepancy, leaving both harnesses at that frame.
pub fn replay_with<A: App, B: App, T>(
    reference: &mut Harness<A>,
    subject: &mut Harness<B>,
    steps: &[T],
    mut apply: impl FnMut(&mut Harness<A>, &mut Harness<B>, &T),
    mut inspect: impl FnMut(&Harness<A>, &Harness<B>) -> Result<(), Difference>,
) -> Result<(), Divergence> {
    for after in 0..=steps.len() {
        if after > 0 {
            apply(reference, subject, &steps[after - 1]);
        }
        let expected = reference.is_running();
        let actual = subject.is_running();
        if expected != actual {
            return Err(Divergence {
                after,
                difference: Difference::Running { expected, actual },
            });
        }
        compare_screens(reference.backend(), subject.backend())
            .and_then(|()| inspect(reference, subject))
            .map_err(|difference| Divergence { after, difference })?;
        if !expected {
            break;
        }
    }
    Ok(())
}

/// Deterministically sample inputs with replacement. Use `.take(n)` for a
/// bounded trace. An empty pool yields no items. Repeating an input in the
/// pool increases its share. The stream uses fixed 64-bit arithmetic so
/// failures can be replayed on a different platform with the same seed.
pub fn sample<T>(seed: u64, pool: &[T]) -> impl Iterator<Item = &T> {
    let mut state = seed;
    std::iter::from_fn(move || {
        if pool.is_empty() {
            return None;
        }
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        // Scale the high bits to the pool size.
        let i = ((u128::from(state) * pool.len() as u128) >> 64) as usize;
        Some(&pool[i])
    })
}

/// Reduce a failing trace by removing chunks and then individual inputs.
/// Returns `None` if the original trace passes. For a deterministic predicate
/// no single input can be removed from the result without losing the failure.
/// Other, shorter failing traces may exist.
///
/// Supply a fresh model for every trial. Match the original discrepancy when
/// possible so a different failure cannot replace it. This debugging step
/// clones inputs into two reusable buffers and can replay many times.
/// Pass just the prefix through [`Divergence::after`] to avoid unnecessary
/// work after the first error.
///
/// ```
/// use rstui_runtime::differential::minimize;
/// let trace = [3, 5, 1, 2, 4];
/// let reduced = minimize(&trace, |v| v.windows(2).any(|w| w == [1, 2]));
/// assert_eq!(reduced, Some(vec![1, 2]));
/// ```
pub fn minimize<T: Clone>(steps: &[T], mut reproduces: impl FnMut(&[T]) -> bool) -> Option<Vec<T>> {
    if !reproduces(steps) {
        return None;
    }
    if steps.is_empty() || reproduces(&[]) {
        return Some(Vec::new());
    }
    let mut best = steps.to_vec();
    let mut trial = Vec::with_capacity(steps.len());
    let mut chunk = best.len().div_ceil(2);
    loop {
        let mut start = 0;
        while start < best.len() {
            let end = start.saturating_add(chunk).min(best.len());
            trial.clear();
            trial.extend_from_slice(&best[..start]);
            trial.extend_from_slice(&best[end..]);
            if reproduces(&trial) {
                std::mem::swap(&mut best, &mut trial);
                // Removing this chunk can make earlier inputs redundant.
                start = 0;
            } else {
                start = end;
            }
        }
        if chunk == 1 {
            return Some(best);
        }
        chunk = chunk.div_ceil(2).min(best.len().max(1));
    }
}
