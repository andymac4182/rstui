//! Prepare a long tool output once, then borrow its visible lines.
use super::{Tool, ToolUiPart, body_text};
use rstui_core::Rect;
use rstui_widgets::{Markdown, MarkdownDocument};
use std::borrow::Cow;

/// A tool card with a preformatted, wrapped body. Prepare at the outer
/// card width, including its border. `view` draws directly from this data,
/// including on the first frame without a shared cache.
///
/// ```
/// use rstui_ai::{model::{ToolState,ToolUiPart},tool::ToolDocument};
/// use rstui_core::{Buffer,Rect,Widget};
/// let output = ToolUiPart {
///     tool_name: "build".to_owned(), tool_call_id: "a".to_owned(),
///     state: ToolState::OutputAvailable,
///     input: None, output: Some(serde_json::json!({"passed":42})), error_text: None,
/// };
/// let doc = ToolDocument::new(&output, 80);
/// let mut screen = Buffer::empty(Rect::new(0,0,80,24));
/// doc.view().open(true).scroll_rows(1).render(screen.area(), &mut screen);
/// ```
pub struct ToolDocument<'a> {
    part: Cow<'a, ToolUiPart>,
    body: Option<MarkdownDocument>,
    width: u16,
}

impl<'a> ToolDocument<'a> {
    /// Borrow a tool call for as long as its contents are stable.
    #[must_use]
    pub fn new(part: &'a ToolUiPart, width: u16) -> Self {
        Self::build(Cow::Borrowed(part), width)
    }

    /// Take an owned tool call so the application can keep it in state.
    #[must_use]
    pub fn from_owned(part: ToolUiPart, width: u16) -> Self {
        Self::build(Cow::Owned(part), width)
    }

    fn build(part: Cow<'a, ToolUiPart>, width: u16) -> Self {
        let mut doc = Self {
            part,
            body: None,
            width: 0,
        };
        doc.reflow(width);
        doc
    }

    /// Rebuild only when the available width changes. A smaller frame
    /// without a reflow clips existing rows horizontally.
    pub fn reflow(&mut self, width: u16) {
        if width == self.width {
            return;
        }
        self.width = width;
        let inner = Tool::frame().inner(Rect::new(0, 0, width, 4));
        self.body = if inner.is_empty() {
            None
        } else {
            let mut scratch = super::CaptionedBody::default();
            let text = body_text(&self.part, &mut scratch);
            (!text.is_empty()).then(|| Markdown::new(text).prepare(inner.width))
        };
    }

    /// Wrapped body row count, without the header and frame.
    #[must_use]
    pub fn line_count(&self) -> usize {
        self.body.as_ref().map_or(0, MarkdownDocument::line_count)
    }

    /// Last usable body offset when expanded to this area.
    #[must_use]
    pub fn max_scroll(&self, area: Rect) -> usize {
        self.view().open(true).body_rect(area).map_or(0, |body| {
            self.line_count().saturating_sub(usize::from(body.height))
        })
    }

    /// Recover the original input without copying an owned value.
    #[must_use]
    pub fn into_part(self) -> Cow<'a, ToolUiPart> {
        self.part
    }

    /// Borrow the header and prepared body with the usual [Tool] defaults.
    #[must_use]
    pub fn view(&self) -> Tool<'_> {
        let mut tool = Tool::new(&self.part);
        tool.body = self
            .body
            .as_ref()
            .map_or(super::Body::Empty, super::Body::Prepared);
        tool
    }
}
