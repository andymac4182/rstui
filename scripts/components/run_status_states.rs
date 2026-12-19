    {
        use rstui_ai::{RunState, RunEvent, RunStatus, MediaCard, MediaTransfer};
        let detail="A note ".repeat(400);
        let mut run=RunState::default();
        let id=run.start().unwrap();
        run.observe(id,RunEvent::Disconnected);
        paint!(RunStatus::new(&run).detail(&detail));
        let lines=vec![detail.as_str();100_000];
        let audio=MediaCard::new("interview.ogg","audio/ogg").transcript_lines(&lines,99_880);
        paint!(audio);
        paint!(audio.bytes(12345).transfer(MediaTransfer::Downloading(1234)));
    }
