    // Keep a long rolling window alive between paints. Recording, eviction
    // and whole-frame draw are also measured by rstui-devtools/tests/history.
    {
        use rstui_devtools::{DevTools,PerfMeter};
        use rstui_runtime::FrameMetrics;
        use std::time::Duration;
        thread_local! {
            static HISTORY: PerfMeter = {
                let meter=PerfMeter::with_capacity(100_000);
                for frame in 0..100_000 {
                    let total = Duration::from_nanos(frame*5);
                    meter.record(&FrameMetrics {
                        frame, total, input_latency:total, produced:frame%5!=0,
                        events_coalesced:1+(frame%19) as u32,
                        logic:total/6,view:total/3,flush:total/2,
                    });
                }
                meter
            };
        }
        HISTORY.with(|meter|{
            meter.record(&FrameMetrics::default());
            for tab in 0..4 {
                paint!(DevTools::new(meter).tab(tab));
            }
        });
    }
