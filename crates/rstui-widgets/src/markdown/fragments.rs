//! Styled characters and link ranges for one paragraph or table cell.
//! The renderer can skip navigation metadata unless a pointer needs it.
use super::{
    Markdown, MarkdownTheme, emphasis_style, find_emph_tok, refs,
    tokens::{self, Token},
};
use crate::inline_vec::InlineVec;
use rstui_core::Style;
use std::ops::Range;

pub(super) type Definitions = InlineVec<(refs::Key, refs::Destination), 4>;

#[derive(Default)]
pub(super) struct Link {
    pub(super) cells: Range<usize>,
    pub(super) index: usize,
    pub(super) href: refs::Destination,
}

#[derive(Default)]
pub(super) struct Text {
    pub(super) cells: InlineVec<(char, Style), 256>,
    pub(super) links: InlineVec<Link, 4>,
}

struct Context<'a> {
    theme: &'a MarkdownTheme,
    focused: Option<usize>,
    track: bool,
    index: usize,
}

impl Text {
    #[inline(never)]
    pub(super) fn parse(
        src: &str,
        md: &Markdown<'_>,
        defs: &Definitions,
        track: bool,
        index: &mut usize,
    ) -> Self {
        let chars = refs::prepare(src, !defs.is_empty(), |key| {
            defs.iter()
                .find(|(label, _)| label == &key)
                .map(|(_, dest)| dest.as_str())
        });
        let mut context = Context {
            theme: &md.theme,
            focused: md.focused_link,
            track,
            index: *index,
        };
        let mut out = Self::default();
        let mut tokens = InlineVec::<_, 256>::default();
        tokens::lex(&chars, |t| tokens.push(t));
        out.emit(&tokens, Style::new(), &mut context, true, 0);
        *index = context.index;
        out
    }

    /// Nested label formatting affects only the outer link's visible
    /// range. It must not advance the document link registry.
    #[inline(never)]
    fn inner(&mut self, src: &[char], style: Style, context: &mut Context<'_>, depth: usize) {
        if depth >= super::MAX_NESTING {
            self.cells.extend(src.iter().map(|&ch| (ch, style)));
            return;
        }
        let mut tokens = InlineVec::<_, 48>::default();
        tokens::lex(src, |t| tokens.push(t));
        self.emit(&tokens, style, context, false, depth + 1);
    }

    fn emit(
        &mut self,
        mut tokens: &[Token<'_>],
        style: Style,
        ctx: &mut Context<'_>,
        top: bool,
        depth: usize,
    ) {
        loop {
            let pair = if depth < super::MAX_NESTING {
                find_emph_tok(tokens)
            } else {
                None
            };
            for &token in &tokens[..pair.map_or(tokens.len(), |p| p.0)] {
                match token {
                    Token::Lit(c) | Token::Delim(c) => self.cells.push((c, style)),
                    Token::Code(text) => {
                        let code = style.patch(ctx.theme.code);
                        self.cells.extend(text.iter().map(|&c| (c, code)));
                    }
                    Token::Image(label) => {
                        self.inner(label, style.patch(ctx.theme.image), ctx, depth)
                    }
                    Token::Link { label, dest, email } => {
                        let index = ctx.index;
                        let mut link = style.patch(ctx.theme.link);
                        if top && ctx.focused == Some(index) {
                            link = link.patch(ctx.theme.link_focused);
                        }
                        let start = self.cells.len();
                        self.inner(label, link, ctx, depth);
                        if top {
                            ctx.index += 1;
                            if ctx.track && start < self.cells.len() {
                                self.links.push(Link {
                                    index,
                                    cells: start..self.cells.len(),
                                    href: tokens::href(dest, email),
                                });
                            }
                        }
                    }
                }
            }
            let Some((open, n, close, delimiter)) = pair else {
                break;
            };
            let style = emphasis_style(ctx.theme, style, n, delimiter);
            self.emit(&tokens[open + n..close], style, ctx, top, depth + 1);
            tokens = &tokens[close + n..];
        }
    }
}
