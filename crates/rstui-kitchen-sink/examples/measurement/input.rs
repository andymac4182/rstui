//! Run either terminal driver with the same allocation and input clocks.
use rstui_runtime::{App, FrameObserver};
use std::error::Error;
use std::ffi::OsString;

pub(super) fn destination() -> Option<(OsString, bool)> {
    std::env::var_os("RSTUI_ASYNC_INPUT_TRACE")
        .map(|path| (path, true))
        .or_else(|| std::env::var_os("RSTUI_INPUT_TRACE").map(|path| (path, false)))
}

pub(super) fn run<A: App>(
    app: A,
    observer: &mut dyn FrameObserver,
    asynchronous: bool,
) -> Result<(), Box<dyn Error>>
where
    A::Message: Send + 'static,
{
    if asynchronous {
        #[cfg(feature = "async")]
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?
            .block_on(async {
                rstui_runtime::prepare_async_driver().await;
                rstui_crossterm::run_app_async_with_observer(app, Default::default(), observer)
                    .await
            })?;
        #[cfg(not(feature = "async"))]
        return Err("rebuild with --features async for an async input trace".into());
    } else {
        rstui_crossterm::run_app_with_observer(app, observer)?;
    }
    Ok(())
}
