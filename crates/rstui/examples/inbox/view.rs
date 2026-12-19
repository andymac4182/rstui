//! Full-screen geometry shared by pointer input, scrolling and drawing.
use super::{Inbox, Mode, NOTE};
use rstui::{core::format_inline, prelude::*, widgets::TableStyle};

const BG: Color = Color::Rgb(15, 23, 36);
const PANEL: Color = Color::Rgb(23, 35, 51);
const INK: Color = Color::Rgb(222, 232, 245);
const DIM: Color = Color::Rgb(151, 172, 198);
const MINT: Color = Color::Rgb(93, 225, 194);
const PICK: Color = Color::Rgb(37, 62, 87);

fn surface() -> Style {
    Style::new().fg(INK).bg(BG)
}
fn strong() -> Style {
    Style::new().fg(MINT).add_modifier(Modifier::BOLD)
}
fn row(area: Rect, n: u16) -> Rect {
    if n >= area.height {
        return Rect::default();
    }
    Rect::new(area.x, area.y.saturating_add(n), area.width, 1)
}
fn text(buf: &mut Buffer, rect: Rect, s: &str, style: Style) {
    if rect.is_empty() {
        return;
    }
    buf.set_style(rect, style);
    Paragraph::render_runs(
        std::iter::once((s, style)),
        Alignment::Left,
        None,
        rect,
        buf,
    );
}

pub(super) fn panes(area: Rect) -> (Rect, Rect, Rect) {
    let h = area.height.saturating_sub(4);
    let sidebar = if area.width >= 118 {
        (area.width / 3).min(112)
    } else {
        0
    };
    let width = area.width.saturating_sub(sidebar);
    let table = Rect::new(area.x, area.y.saturating_add(2), width, h);
    let details = Rect::new(area.x.saturating_add(width), table.y, sidebar, h);
    let w = area.width.saturating_sub(4).min(72);
    let h = area.height.saturating_sub(4).min(19);
    let dialog = Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    );
    (table, details, dialog)
}

impl Inbox {
    pub(super) fn table(&self) -> Option<VirtualTable<'_>> {
        let board = self.resource().value?;
        let model = self.layout.as_ref()?;
        Some(
            VirtualTable::new(board, model)
                .offsets(self.top, self.left)
                .style(TableStyle {
                    body: Style::new(),
                    header: strong().bg(PANEL),
                    selected: Style::new().bg(PICK),
                    range: Style::new().fg(INK).bg(PICK),
                    active: strong(),
                }),
        )
    }

    pub(super) fn draw(&self, frame: &mut Frame<'_>) {
        let area = frame.area();
        if area.is_empty() {
            return;
        }
        let buf = frame.buffer_mut();
        let (grid, panel, dialog) = panes(area);
        let status = self.resource();
        let skin = surface();
        let muted = Style::new().fg(DIM);
        buf.set_style(area, skin);
        let count = self.layout.as_ref().map_or(0, TableModel::len);
        let total = status.value.map_or(0, CellSource::row_count);
        let title = format_inline!("  INBOX     {count} / {total} conversations");
        text(buf, row(area, 0), &title, strong().bg(PANEL));
        if area.height > 1 {
            if self.mode == Mode::Filter || !self.search.value().is_empty() {
                Input::new(&self.search)
                    .focused(self.mode == Mode::Filter)
                    .placeholder("Filter channel, subject or owner")
                    .style(skin)
                    .render(row(area, 1), buf);
            } else {
                text(
                    buf,
                    row(area, 1),
                    "  /  Filter by channel, subject or owner",
                    muted,
                );
            }
        }
        if let Some(table) = self.table() {
            table.render(grid, buf);
            if count == 0 {
                text(
                    buf,
                    row(grid, 1),
                    "  No matches. Press / to change the filter.",
                    muted,
                )
            }
        }
        if !panel.is_empty() {
            let inner = panel.inner(Margin::new(2, 1));
            buf.set_style(panel, skin.bg(PANEL));
            if let (Some(board), Some(id)) = (status.value, self.selected()) {
                text(buf, row(inner, 0), board.room(id), strong());
                text(
                    buf,
                    row(inner, 2),
                    board.subject(id),
                    skin.bg(PANEL).add_modifier(Modifier::BOLD),
                );
                let body = Rect::new(
                    inner.x,
                    inner.y.saturating_add(4),
                    inner.width,
                    inner.height.saturating_sub(10),
                );
                let used = Paragraph::render_plain(
                    board.body(id),
                    Style::new(),
                    Some(Wrap { trim: true }),
                    body,
                    buf,
                );
                let y = used.saturating_add(5);
                text(buf, row(inner, y), "PERSONAL NOTE", strong());
                let note = board.note(id);
                let line = row(inner, y.saturating_add(1));
                if !line.is_empty() {
                    let dest = Rect::new(
                        line.x,
                        line.y,
                        line.width,
                        inner.bottom().saturating_sub(line.y),
                    );
                    Paragraph::render_plain(
                        if note.is_empty() {
                            "Press n to add a note"
                        } else {
                            note
                        },
                        muted,
                        Some(Wrap { trim: true }),
                        dest,
                        buf,
                    );
                }
            }
        }
        if area.height >= 3 {
            let status_area = row(area, area.height - 2)
                .inner(Margin::new(if area.width >= 32 { 2 } else { 0 }, 0));
            let offline = status.value.is_some_and(|board| board.offline);
            let mut phase = rstui::phase(&status);
            let detail = if self.restoring {
                phase = ResourcePhase::Loading;
                "Opening saved feed"
            } else if !self.last_error.is_empty() {
                &self.last_error
            } else if offline {
                if !status.pending {
                    phase = ResourcePhase::Stale;
                }
                "Offline feed"
            } else {
                &self.cache_warning
            };
            ResourceStatus::new(phase)
                .detail(detail)
                .retry("[r] reload")
                .style(skin)
                .render(status_area, buf);
        }
        if area.height >= 2 {
            let keys = match self.mode {
                Mode::Browse => {
                    "  ↑↓ Move   / Filter   g Jump   s Sort   Space Star   n Note   r Reload   i Inspect   q Quit"
                }
                Mode::Inspect => "  r Reload    i or Esc Close    q Quit",
                Mode::Filter => "  Type to filter    Enter Keep    Esc Clear",
                Mode::Jump => "  Type to search    ↑↓ Move    Enter Open    Esc Cancel",
                Mode::Note(_) => "  Enter Save note    Esc Cancel",
            };
            text(buf, row(area, area.height - 1), keys, skin.bg(PANEL));
        }
        if self.mode == Mode::Inspect {
            self.inspect(buf, dialog);
        }
        if matches!(self.mode, Mode::Jump | Mode::Note(_)) {
            let popup = if self.mode == Mode::Jump {
                dialog
            } else {
                let h = dialog.height.min(4);
                Rect::new(
                    dialog.x,
                    dialog.y + (dialog.height - h) / 2,
                    dialog.width,
                    h,
                )
            };
            buf.clear_region(popup);
            buf.set_style(popup, skin.bg(PANEL));
            match self.mode {
                Mode::Jump => Combobox::new(&self.jump)
                    .placeholder("Find a conversation")
                    .highlight_style(strong().bg(PICK))
                    .render(dialog, buf),
                Mode::Note(id) => {
                    let popup = popup.inner(Margin::new(if popup.width >= 16 { 2 } else { 0 }, 0));
                    if let Some(board) = status.value {
                        text(buf, row(popup, 0), board.room(id), strong())
                    }
                    Input::new(&self.text)
                        .placeholder("Private note")
                        .focused(!status.saving)
                        .render(row(popup, 1), buf);
                    if let Some(f) = self.form.field(NOTE) {
                        FieldFeedback::new(f)
                            .hint("Up to 240 characters")
                            .render(row(popup, 2), buf);
                    }
                    if let Some(err) = self.form.submit_error() {
                        text(buf, row(popup, 3), err, Style::new().fg(Color::Red))
                    }
                }
                _ => {}
            }
        }
    }

    // Only show metadata. A request key may contain an account, signed
    // URL, search term or other information unsuitable for diagnostics.
    fn inspect(&self, buf: &mut Buffer, area: Rect) {
        use super::model::Source;
        let h = area.height.min(13);
        let area = Rect::new(area.x, area.y + (area.height - h) / 2, area.width, h);
        buf.clear_region(area);
        let skin = surface().bg(PANEL);
        buf.set_style(area, skin);
        let label = match self.config.source {
            Source::Demo => "Generated feed",
            Source::Offline(_) => "Saved feed",
            Source::File(_) => "Local file",
            #[cfg(feature = "http")]
            Source::Url(..) => "HTTP feed",
        };
        text(buf, row(area, 0), "  QUERY INSPECTOR", strong().bg(PICK));
        text(
            buf,
            row(area, 2),
            &format_inline!("  Source       {label}"),
            skin,
        );
        if let Some(entry) = self.data.inspect(std::time::Instant::now()).next() {
            let count = entry.resource.value.map_or(0, CellSource::row_count);
            text(
                buf,
                row(area, 3),
                &format_inline!("  Rows         {count}"),
                skin,
            );
            if let Some(age) = entry.age {
                text(
                    buf,
                    row(area, 4),
                    &format_inline!("  Updated      {}s ago", age.as_secs()),
                    skin,
                );
            } else {
                text(
                    buf,
                    row(area, 4),
                    "  Updated      Awaiting fresh data",
                    skin,
                );
            }
            let mut status = row(area, 5);
            if status.width >= 34 {
                text(buf, status, "  Status", skin);
                status.x += 15;
                status.width -= 15;
            }
            ResourceStatus::new(rstui::phase(&entry.resource))
                .style(strong())
                .render(status, buf);
        }
        let stats = self.data.stats();
        text(
            buf,
            row(area, 7),
            &format_inline!(
                "  Requests     {} loads   {} hits   {} shared",
                stats.loads,
                stats.hits,
                stats.shared
            ),
            skin,
        );
        text(
            buf,
            row(area, 8),
            &format_inline!(
                "  Cleanup      {} late replies   {} evictions",
                stats.discarded,
                stats.evictions
            ),
            skin,
        );
        if let Some(interval) = self.observer.as_ref().and_then(QueryObserver::tick_rate) {
            text(
                buf,
                row(area, 9),
                &format_inline!("  Refresh      Every {}s while active", interval.as_secs()),
                skin,
            );
        } else {
            let mode = if self.observer.is_some() {
                "Paused"
            } else {
                "Manual"
            };
            text(
                buf,
                row(area, 9),
                &format_inline!("  Refresh      {mode}"),
                skin,
            );
        }
        let cache = if !self.cache_warning.is_empty() {
            "Check warning"
        } else if self.config.cache.is_some() {
            "Enabled"
        } else {
            "Disabled"
        };
        text(
            buf,
            row(area, 10),
            &format_inline!("  Feed cache   {cache}"),
            skin,
        );
        text(
            buf,
            row(area, 12),
            "  r Reload     Esc Close",
            strong().bg(PICK),
        );
    }
}
