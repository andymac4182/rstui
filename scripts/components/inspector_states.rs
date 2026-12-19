    // Recent events and a pinned record in a large, filtered history.
    {
        use rstui_devtools::{Diagnostic, EventLog, Inspector, InspectorPanel, InspectorState};
        use rstui_widgets::LogLevel;
        thread_local! {
            static EVENTS: EventLog = {
                let mut events = EventLog::with_capacity(100_000);
                for i in 0..100_000 {
                    let mut event = Diagnostic::new(
                        if i % 3 == 0 { LogLevel::Warn } else { LogLevel::Info },
                        "channels", "poll",
                    ).here();
                    event.correlation = Some(i);
                    events.record(event);
                }
                events.set_filter(LogLevel::Warn, "poll");
                events
            };
        }
        EVENTS.with(|events| {
            let panels: &[&dyn InspectorPanel] = &[events];
            let mut navigation = InspectorState::default();
            paint!(Inspector::new(panels, &navigation));
            navigation.select(70_000);
            paint!(Inspector::new(panels, &navigation).paused(true).status("WARN • poll"));
        });
    }
