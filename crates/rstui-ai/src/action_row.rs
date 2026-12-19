//! Whole action buttons pinned to the end of one row. Never offer a
//! partially visible target. The label and any optional detail clip first.
use rstui_core::{Buffer, Modifier, Position, Rect, Style};

pub(crate) trait Button: Copy {
    fn label(self) -> &'static str;
}

pub(crate) struct Actions<A, const N: usize> {
    pub body: Rect,
    targets: [Option<(A, Rect)>; N],
}

impl<A: Button, const N: usize> Actions<A, N> {
    pub fn new(area: Rect, choices: [Option<A>; N]) -> Self {
        let mut body = Rect::new(area.x, area.y, area.width, area.height.min(1));
        let mut targets = [None; N];
        if !body.is_empty() {
            for (slot, choice) in targets.iter_mut().zip(choices.into_iter().flatten()) {
                let width = choice.label().chars().count() as u16 + 4;
                if width > body.width {
                    break;
                }
                *slot = Some((choice, Rect::new(body.right() - width, body.y, width, 1)));
                body.width = body.width.saturating_sub(width + 1);
            }
        }
        Self { body, targets }
    }

    pub fn at(&self, point: Position) -> Option<A> {
        self.targets
            .iter()
            .flatten()
            .find_map(|&(choice, rect)| rect.contains(point).then_some(choice))
    }

    pub fn paint(self, buf: &mut Buffer, style: Style) {
        for (choice, r) in self.targets.into_iter().flatten() {
            buf.set_fmt(
                r.position(),
                r.width,
                format_args!("[ {} ]", choice.label()),
                style.add_modifier(Modifier::REVERSED),
            );
        }
    }
}
