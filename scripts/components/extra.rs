// Multi-select, disabled, loading, numeric and pinned cases beyond the demos.
fn additional_states() {
    use rstui_core::{Buffer, KeyCode, Rect, Widget};
    let (w, h) = rstui_core::probe::grid(80, 16);
    let area = Rect::new(0, 0, w, h);
    let mut buf = Buffer::empty(area);
    macro_rules! paint {
        ($widget:expr) => {{
            buf.reset();
            $widget.render(area, &mut buf);
            std::hint::black_box(&buf);
        }};
    }
    let rows = rstui_core::VirtualAxis::uniform(1_000_000, 1);
    let cols = rstui_core::VirtualAxis::measured([14, 22, 39, 15, 7, 15, 50]);
    paint!(
        rstui_widgets::VirtualList::new(&rows, |row, rect, b| {
            assert!(row.index >= 301_000);
            "room".render(rect, b);
        })
        .offset(301_000)
    );
    paint!(
        rstui_widgets::VirtualGrid::new(&rows, &cols, |_, _, r, b| "cell".render(r, b))
            .pinned(1, 1, 1, 1)
            .offsets(500_000, 10)
    );

    struct Events;
    impl rstui_widgets::CellSource for Events {
        fn row_count(&self) -> usize {
            1_000_000
        }
        fn cell(&self, r: usize, c: u64) -> rstui_widgets::CellValue<'_> {
            if c == 0 {
                rstui_widgets::CellValue::Text("event")
            } else {
                rstui_widgets::CellValue::Integer((c + r as u64) as i64)
            }
        }
    }
    let mut table = rstui_widgets::TableModel::new(
        &Events,
        (0..100).map(|i| rstui_widgets::Column::new(i, "Value", 10)),
    )
    .unwrap();
    table.columns.pin(0, rstui_widgets::Pin::Start);
    table.select(&Events, 400_002, 5, false);
    table.select(&Events, 400_015, 12, true);
    paint!(
        rstui_widgets::VirtualTable::new(&Events, &table)
            .offsets(400_000, 35)
            .pinned_rows(1, 1)
    );
    // EXTRA_WIDGET_STATES
    paint!(rstui_widgets::ColumnMenu::new(&table.columns).window(5, Some(6)));

    let mut search = rstui_widgets::ComboState::new(
        (0..10_000)
            .map(|i| rstui_widgets::Choice::new(i, format!("Channel {i}")).disabled(i == 515)),
    )
    .multiple(true);
    search.search("channel 5");
    search.set_selected([5, 51]);
    search.loading();
    paint!(rstui_widgets::Combobox::new(&search));
    paint!(rstui_widgets::Checkbox::plain("Public").state(rstui_widgets::CheckState::Mixed));

    let mut form = rstui_widgets::FormState::new();
    form.register(5, "Subject");
    form.touch(5);
    form.validate(5, Err("Please add a subject".into()));
    paint!(rstui_widgets::FieldFeedback::new(form.field(5).unwrap()));
    paint!(rstui_widgets::ErrorSummary::new(&form).window(0, Some(5)));

    paint!(
        rstui_widgets::ResourceStatus::new(rstui_widgets::ResourcePhase::CachedError)
            .detail("Disconnected")
            .retry("r retry")
    );

    let number = rstui_widgets::NumberField::new(3, -100, 100);
    paint!(rstui_widgets::NumberInput::new(&number).focused(true));
    let range = rstui_widgets::RangeState::new(-200, 100, [-10, 0, 35]);
    paint!(rstui_widgets::RangeSlider::new(&range));

    let doc = rstui_widgets::Markdown::new("# Guide\n\nSee [details](#details).\n\n## Details")
        .prepare(80);
    paint!(doc.view(1));

    let mut prompt = rstui_keymap::ShortcutRecorder::new(rstui_keymap::Action::Help);
    let mut keys = rstui_keymap::Keymaps::new();
    prompt.handle(
        rstui_core::KeyEvent::from_code(KeyCode::Char('q')),
        &mut keys,
    );
    paint!(&prompt);
}
