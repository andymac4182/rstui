    // Very long peer messages must be clipped in place.
    {
        use rstui_widgets::{SyncPhase, SyncStatus, SyncAction};
        let detail="Delivery failed λ ".repeat(4096);
        for phase in [SyncPhase::Waiting(u64::MAX), SyncPhase::Conflict,
            SyncPhase::ConfirmDiscard, SyncPhase::Reload] {
            paint!(SyncStatus::new(phase,usize::MAX)
                .detail(&detail).attempts(u32::MAX).focus(Some(SyncAction::Retry)));
        }
    }
