//! Optional bounded pipeline for terminal output.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::task::{Poll, Waker};
use std::thread::{self, JoinHandle};

// Feedback describes submissions only. The return channel remains
// responsible for the buffers and the exact I/O errors.
#[derive(Clone, Debug)]
struct Slots(Arc<Mutex<Queue>>);

#[derive(Debug)]
struct Queue {
    limit: usize,
    pending: usize,
    stopped: bool,
    listener: Option<Waker>,
}

impl Slots {
    fn new(limit: usize) -> Self {
        Self(Arc::new(Mutex::new(Queue {
            limit,
            pending: 0,
            stopped: false,
            listener: None,
        })))
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, Queue> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn poll(&self, waker: Option<&Waker>) -> Poll<()> {
        let mut queue = self.queue();
        if queue.pending < queue.limit || queue.stopped {
            return Poll::Ready(());
        }
        if let Some(task) = waker {
            if queue
                .listener
                .as_ref()
                .is_none_or(|last| !last.will_wake(task))
            {
                let previous = queue.listener.replace(task.clone());
                drop(queue);
                drop(previous);
            }
        }
        Poll::Pending
    }

    fn notify(&self, stopped: bool) {
        let mut queue = self.queue();
        if stopped {
            queue.stopped = true;
        } else {
            queue.pending -= 1;
        }
        let task = queue.listener.take();
        drop(queue);
        if let Some(task) = task {
            task.wake();
        }
    }
}

// A writer panic must also unblock an asynchronous wait for room.
struct Worker(Slots);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.notify(true);
    }
}

struct Returned {
    bytes: Vec<u8>,
    result: io::Result<()>,
}

/// A bounded frame queue with one writer. By default at most one frame
/// is outstanding. This lets the input loop update the model while a
/// terminal write is blocked. A slow terminal still limits presentation.
///
/// Writing stages bytes on the calling thread. [`Write::flush`] publishes
/// the staged frame to the queue. It waits for an earlier write only
/// when the queue is full. Use [`Self::drain`] to wait for the underlying
/// writer, including its own flush. The worker
/// writes in order and never discards intermediate terminal diffs.
///
/// The queue uses one reusable byte buffer per slot plus the staging
/// buffer. By default this is two buffers. Reserve for the largest frame
/// you expect. A larger frame can grow either buffer. Drop joins the
/// worker and waits for submitted writes. To include any unsubmitted
/// bytes and observe late errors use [`Self::finish`].
///
/// ```
/// use std::io::Write;
/// use rstui_crossterm::OutputThread;
/// let mut output = OutputThread::new(Vec::new(), 4096)?;
/// output.write_all(b"first")?;
/// output.flush()?;
/// output.write_all(b"second")?;
/// assert_eq!(output.finish()?, b"firstsecond");
/// # Ok::<(), std::io::Error>(())
/// ```
pub struct OutputThread<W> {
    staged: Vec<u8>,
    // The worker and both channels share exactly `limit` buffers.
    // Staging can run concurrently with any submitted terminal writes.
    spares: Vec<Vec<u8>>,
    limit: usize,
    slots: Slots,
    send: Option<SyncSender<Vec<u8>>>,
    back: Receiver<Returned>,
    worker: Option<JoinHandle<W>>,
    failure: Option<io::ErrorKind>,
}

impl<W: Write + Send + 'static> OutputThread<W> {
    /// Build a terminal backend which signals when the queue is full.
    /// This lets the runtime handle later drag reports before it paints
    /// the latest position. The writer still delivers all submitted diffs.
    ///
    /// ```
    /// use rstui_crossterm::OutputThread;
    /// let mut writer = OutputThread::new(Vec::new(), 4096)?;
    /// let backend = writer.backend();
    /// // Run the app with this backend, then check the final write.
    /// let bytes = writer.finish()?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    #[must_use]
    pub fn backend(&mut self) -> crate::CrosstermBackend<&mut Self> {
        crate::CrosstermBackend::new(self).with_output_ready(|out, wake| out.poll_frame_ready(wake))
    }

    /// Start a dedicated writer. Each buffer starts with `capacity` bytes.
    ///
    /// # Errors
    ///
    /// Returns the OS error if the worker thread could not be created.
    pub fn new(writer: W, capacity: usize) -> io::Result<Self> {
        Self::with_frames(writer, capacity, 1)
    }

    /// Allow up to `frames` outstanding submissions, including the one
    /// currently being written. Each buffer starts with `capacity` bytes.
    ///
    /// Use a small queue when an occasional large write blocks several
    /// input reports. A deeper queue costs memory and allows more latency
    /// between the state and the screen when a terminal is persistently
    /// slow. Terminal diffs stay ordered and are never dropped.
    ///
    /// # Errors
    ///
    /// Returns [`io::ErrorKind::InvalidInput`] unless `frames` is 1 to 32,
    /// or the OS error if the worker thread could not be created.
    pub fn with_frames(mut writer: W, capacity: usize, frames: usize) -> io::Result<Self> {
        if !(1..=32).contains(&frames) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let (send, input) = mpsc::sync_channel::<Vec<u8>>(frames);
        let (done, back) = mpsc::sync_channel(frames);
        let slots = Slots::new(frames);
        let progress = Worker(slots.clone());
        let worker = thread::Builder::new()
            .name("rstui-output".into())
            .spawn(move || {
                let worker = progress;
                while let Ok(mut bytes) = input.recv() {
                    let result = writer.write_all(&bytes).and_then(|()| writer.flush());
                    bytes.clear();
                    // Always return the buffer, including after a failed write.
                    // The terminal guard may still need to submit a restore.
                    if done.send(Returned { bytes, result }).is_err() {
                        break;
                    }
                    worker.0.notify(false);
                }
                writer
            })?;
        Ok(Self {
            staged: Vec::with_capacity(capacity),
            spares: (0..frames).map(|_| Vec::with_capacity(capacity)).collect(),
            limit: frames,
            slots,
            send: Some(send),
            back,
            worker: Some(worker),
            failure: None,
        })
    }
}

impl<W> OutputThread<W> {
    pub(crate) fn poll_frame_ready(&self, waker: Option<&Waker>) -> Poll<()> {
        if self.spares.is_empty() {
            self.slots.poll(waker)
        } else {
            Poll::Ready(())
        }
    }

    fn stopped(&mut self) -> io::Error {
        self.failure = Some(io::ErrorKind::BrokenPipe);
        io::ErrorKind::BrokenPipe.into()
    }

    // The return channel holds all outstanding buffers, so joining
    // without another receive cannot block a worker returning a buffer.
    fn close(&mut self) -> io::Result<W> {
        drop(self.send.take());
        self.worker
            .take()
            .expect("closed once")
            .join()
            .map_err(|_| self.stopped())
    }

    // Block only until a spare is available, or until the writer is
    // idle when draining. Pick up late errors from earlier frames even
    // when there are still free slots.
    fn collect(&mut self, drain: bool) -> io::Result<()> {
        let mut first = None;
        while self.spares.len() < self.limit {
            let returned = if drain || self.spares.is_empty() {
                self.back.recv().map_err(|_| self.stopped())?
            } else {
                match self.back.try_recv() {
                    Ok(frame) => frame,
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => return Err(self.stopped()),
                }
            };
            self.spares.push(returned.bytes);
            if let Err(error) = returned.result {
                self.failure.get_or_insert(error.kind());
                first.get_or_insert(error);
            }
        }
        if let Some(error) = first {
            return Err(error);
        }
        self.failure.map_or(Ok(()), |kind| Err(kind.into()))
    }

    /// Publish any pending bytes and wait for the last device flush.
    ///
    /// # Errors
    ///
    /// Reports an underlying error or a stopped worker. Failures remain
    /// visible even if cleanup previously ignored a flush error.
    pub fn drain(&mut self) -> io::Result<()> {
        let submitted = self.flush();
        let completed = self.collect(true);
        submitted.and(completed)
    }

    /// Drain submitted and staged bytes, join the worker and recover its writer.
    ///
    /// # Errors
    ///
    /// Returns a prior write error, flush error or worker failure.
    pub fn finish(mut self) -> io::Result<W> {
        let result = self.drain();
        result.and(self.close())
    }
}

impl<W> Write for OutputThread<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.staged.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.staged.is_empty() {
            return self.failure.map_or(Ok(()), |kind| Err(kind.into()));
        }
        let completed = self.collect(false);
        let Some(spare) = self.spares.pop() else {
            return Err(self.stopped());
        };
        let bytes = std::mem::replace(&mut self.staged, spare);
        self.slots.queue().pending += 1;
        self.send
            .as_ref()
            .expect("open")
            .send(bytes)
            .map_err(|_| self.stopped())?;
        completed
    }
}

impl<W> Drop for OutputThread<W> {
    fn drop(&mut self) {
        if self.worker.is_some() {
            let _ = self.close();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);

    struct Gated {
        started: SyncSender<u8>,
        release: Receiver<()>,
    }

    impl Write for Gated {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.started.send(bytes[0]).unwrap();
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.release
                .recv_timeout(WAIT)
                .map_err(|_| io::ErrorKind::TimedOut.into())
        }
    }

    struct Notify(SyncSender<()>);
    impl std::task::Wake for Notify {
        fn wake(self: Arc<Self>) {
            self.0.try_send(()).unwrap();
        }
    }

    #[test]
    fn full_writer_wakes_only_the_latest_task_after_the_device_flushes() {
        let (started, observed) = mpsc::sync_channel(1);
        let (control, release) = mpsc::sync_channel(1);
        let mut q = OutputThread::new(Gated { started, release }, 32).unwrap();
        let slots = q.slots.clone();
        assert!(slots.poll(None).is_ready());
        let (first, stale) = mpsc::sync_channel(1);
        let (current, notified) = mpsc::sync_channel(1);
        let a = Waker::from(Arc::new(Notify(first)));
        let b = Waker::from(Arc::new(Notify(current)));
        for i in 0..64 {
            q.write_all(&[i]).unwrap();
            q.flush().unwrap();
            assert_eq!(observed.recv_timeout(WAIT).unwrap(), i);
            assert!(slots.poll(Some(&a)).is_pending());
            assert!(slots.poll(Some(&b)).is_pending());
            assert!(slots.poll(None).is_pending());
            assert!(notified.try_recv().is_err());
            control.send(()).unwrap();
            notified.recv_timeout(WAIT).unwrap();
            assert!(slots.poll(None).is_ready());
            assert!(stale.try_recv().is_err());
        }
        q.finish().unwrap();
        assert!(slots.poll(None).is_ready());
    }

    #[test]
    fn a_stopped_writer_wakes_the_task_and_reports_broken_pipe() {
        struct Fails(Receiver<()>);
        impl Write for Fails {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                self.0.recv_timeout(WAIT).unwrap();
                panic!("writer stopped");
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }

        let (control, release) = mpsc::sync_channel(1);
        let mut writer = OutputThread::new(Fails(release), 32).unwrap();
        writer.write_all(b"lost frame").unwrap();
        writer.flush().unwrap();
        let (task, wake) = mpsc::sync_channel(1);
        let waker = Waker::from(Arc::new(Notify(task)));
        assert!(writer.poll_frame_ready(Some(&waker)).is_pending());
        control.send(()).unwrap();
        wake.recv_timeout(WAIT).unwrap();
        assert!(writer.poll_frame_ready(None).is_ready());
        assert!(matches!(writer.finish(), Err(error) if error.kind() == io::ErrorKind::BrokenPipe));
    }

    #[test]
    fn drag_handlers_run_before_the_writer_is_released() {
        use rstui_core::{
            Event, EventSource, Frame, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent,
            MouseEventKind, Size, Style,
        };
        use rstui_runtime::{App, Cmd};

        // The first wait expires for a tick. The output slot is still
        // full. Each subsequent timed poll delivers one input report.
        struct Pointer {
            tick_due: bool,
            x: u16,
        }
        impl EventSource for Pointer {
            type Error = io::Error;

            fn poll_event(&mut self, wait: Option<Duration>) -> io::Result<Option<Event>> {
                if wait == Some(Duration::ZERO) {
                    return Ok(None);
                }
                if std::mem::take(&mut self.tick_due) {
                    std::thread::sleep(wait.expect("a scheduled tick"));
                    return Ok(None);
                }
                self.x += 1;
                let kind = match self.x {
                    // Finish one drag, change channels and grab again
                    // before the writer can accept another paint.
                    1 | 6 => MouseEventKind::Down(MouseButton::Left),
                    2..=3 | 7..=9 => MouseEventKind::Drag(MouseButton::Left),
                    4 | 10 => MouseEventKind::Up(MouseButton::Left),
                    5 => return Ok(Some(KeyEvent::from_code(KeyCode::Down).into())),
                    _ => return Ok(None),
                };
                Ok(Some(
                    MouseEvent::new(kind, (self.x, 0).into(), KeyModifiers::NONE).into(),
                ))
            }
        }

        struct Drag {
            position: u16,
            release: SyncSender<()>,
        }
        impl App for Drag {
            type Message = u16;
            fn tick_rate(&self) -> Option<Duration> {
                Some(Duration::from_millis(1))
            }
            fn on_tick(&self) -> Option<u16> {
                assert_ne!(
                    self.position, 0,
                    "a blocked writer must not start a timer paint"
                );
                None
            }
            fn on_event(&self, event: Event) -> Option<u16> {
                match event {
                    Event::Mouse(mouse) => Some(mouse.position.x),
                    Event::Key(key) if key.code == KeyCode::Down => Some(5),
                    _ => None,
                }
            }
            fn update(&mut self, x: u16) -> Cmd<u16> {
                assert_eq!(x, self.position + 1);
                self.position = x;
                if x == 10 {
                    // Unblock the startup frame, then allow the final flush.
                    self.release.send(()).unwrap();
                    self.release.send(()).unwrap();
                    Cmd::quit()
                } else {
                    Cmd::none()
                }
            }
            fn view(&self, frame: &mut Frame<'_>) {
                assert!(matches!(self.position, 0 | 10));
                frame
                    .buffer_mut()
                    .set_cell((self.position, 0).into(), 'X', Style::new());
            }
        }

        let (started, _writes) = mpsc::sync_channel(16);
        let (control, release) = mpsc::sync_channel(2);
        let mut writer = OutputThread::new(Gated { started, release }, 128).unwrap();
        let backend = writer.backend().with_fixed_size(Size::new(20, 1));
        let app = Drag {
            position: 0,
            release: control,
        };
        let mut pointer = Pointer {
            tick_due: true,
            x: 0,
        };
        let result = rstui_runtime::run(app, backend, &mut pointer).unwrap();
        assert!(!pointer.tick_due);
        assert_eq!(result.position, 10);
        writer.finish().unwrap();
    }

    #[test]
    fn stage_next_frame_during_a_blocked_device_flush_and_reuse_both_buffers() {
        let (started, observer) = mpsc::sync_channel(1);
        let (control, release) = mpsc::sync_channel(1);
        let mut q = OutputThread::new(Gated { started, release }, 128).unwrap();
        let buffers = [q.staged.as_ptr(), q.spares[0].as_ptr()];
        q.write_all(&[0; 128]).unwrap();
        for i in 0..64 {
            q.flush().unwrap();
            assert_eq!(observer.recv_timeout(WAIT).unwrap(), i);
            assert!(q.spares.is_empty());
            assert_eq!(q.staged.as_ptr(), buffers[usize::from(i + 1) % 2]);
            if i < 63 {
                q.write_all(&[i + 1; 128]).unwrap();
            }
            assert!(observer.try_recv().is_err());
            control.send(()).unwrap();
        }
        q.drain().unwrap();
        assert_eq!(q.spares.len(), 1);
        q.finish().unwrap();
    }

    #[derive(Default)]
    struct Short {
        bytes: Vec<u8>,
        interrupted: bool,
        ends: Vec<usize>,
    }

    impl Write for Short {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.interrupted, true) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            let n = bytes.len().min(3);
            self.bytes.extend_from_slice(&bytes[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> io::Result<()> {
            self.ends.push(self.bytes.len());
            Ok(())
        }
    }

    #[test]
    fn partial_writes_and_growing_frames_keep_order_across_idle_turns() {
        let mut q = OutputThread::new(Short::default(), 2).unwrap();
        let mut expected = Vec::new();
        let mut ends = Vec::new();
        for len in [3, 1, 512, 4, 4096, 17] {
            q.flush().unwrap();
            let s = vec![len as u8; len];
            q.write_all(&s).unwrap();
            q.write_all(b".").unwrap();
            expected.extend_from_slice(&s);
            expected.push(b'.');
            ends.push(expected.len());
            if len != 17 {
                q.flush().unwrap();
            }
        }
        let output = q.finish().unwrap();
        assert_eq!(output.bytes, expected);
        assert_eq!(output.ends, ends);
    }

    #[derive(Default)]
    struct FailOnce {
        restore: Arc<Mutex<Vec<u8>>>,
        failed: bool,
    }

    impl Write for FailOnce {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if !std::mem::replace(&mut self.failed, true) {
                return Err(io::ErrorKind::WriteZero.into());
            }
            self.restore.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn a_late_write_failure_survives_cleanup_and_does_not_prevent_restore() {
        let writer = FailOnce::default();
        let buf = writer.restore.clone();
        let mut q = OutputThread::new(writer, 64).unwrap();
        q.write_all(b"frame").unwrap();
        q.flush().unwrap();
        q.write_all(b"restore").unwrap();
        assert_eq!(q.flush().unwrap_err().kind(), io::ErrorKind::WriteZero);
        assert_eq!(q.finish().err().unwrap().kind(), io::ErrorKind::WriteZero);
        assert_eq!(&*buf.lock().unwrap(), b"restore");
    }

    #[test]
    fn drop_joins_even_with_a_pending_frame() {
        let writer = FailOnce {
            failed: true,
            ..Default::default()
        };
        let buf = writer.restore.clone();
        let mut q = OutputThread::new(writer, 24).unwrap();
        q.write_all(b"restore").unwrap();
        q.flush().unwrap();
        drop(q);
        assert_eq!(&*buf.lock().unwrap(), b"restore");
    }

    struct FailAtFlush {
        panic: bool,
    }

    impl Write for FailAtFlush {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            assert!(!self.panic, "sink panic");
            Err(io::ErrorKind::ConnectionReset.into())
        }
    }

    #[test]
    fn final_device_failure_is_visible_without_another_frame() {
        for (panic, kind) in [
            (false, io::ErrorKind::ConnectionReset),
            (true, io::ErrorKind::BrokenPipe),
        ] {
            let mut q = OutputThread::new(FailAtFlush { panic }, 16).unwrap();
            q.write_all(b"frame").unwrap();
            q.flush().unwrap();
            assert_eq!(q.finish().err().unwrap().kind(), kind);
        }
    }

    #[test]
    fn a_full_queue_waits_for_one_write_and_recycles_all_buffers() {
        let (started, observer) = mpsc::sync_channel(32);
        let (control, release) = mpsc::sync_channel(32);
        let mut q = OutputThread::with_frames(Gated { started, release }, 128, 32).unwrap();
        let mut initial = q.spares.iter().map(Vec::as_ptr).collect::<Vec<_>>();
        initial.push(q.staged.as_ptr());
        for byte in 0..32 {
            q.write_all(&[byte; 128]).unwrap();
            q.flush().unwrap();
        }
        // No writer has been released. The 33rd frame can be staged,
        // but submitting it needs a buffer back from the first frame.
        assert!(q.spares.is_empty());
        assert_eq!(observer.recv_timeout(WAIT).unwrap(), 0);
        q.write_all(&[32; 128]).unwrap();
        control.send(()).unwrap();
        q.flush().unwrap();
        assert_eq!(q.staged.as_ptr(), initial[32]);
        for byte in 1..=32 {
            assert_eq!(observer.recv_timeout(WAIT).unwrap(), byte);
            control.send(()).unwrap();
        }
        q.drain().unwrap();
        assert_eq!(q.spares.len(), 32);
        for bytes in &q.spares {
            assert!(bytes.is_empty());
            assert!(initial.contains(&bytes.as_ptr()));
        }
        q.finish().unwrap();
    }

    #[test]
    fn queue_depth_bounds_are_checked_before_allocation() {
        for frames in [0, 33, usize::MAX] {
            let result = OutputThread::with_frames(io::sink(), usize::MAX, frames);
            assert_eq!(result.err().unwrap().kind(), io::ErrorKind::InvalidInput);
        }
    }

    #[test]
    fn errors_in_a_deeper_queue_still_drain_the_restore() {
        let writer = FailOnce::default();
        let buf = writer.restore.clone();
        let mut q = OutputThread::with_frames(writer, 64, 4).unwrap();
        q.write_all(b"frame").unwrap();
        q.flush().unwrap();
        // The device error can surface on any following flush.
        for message in [b"next".as_slice(), b"restore"] {
            q.write_all(message).unwrap();
            if let Err(error) = q.flush() {
                assert_eq!(error.kind(), io::ErrorKind::WriteZero);
            }
        }
        assert_eq!(q.finish().err().unwrap().kind(), io::ErrorKind::WriteZero);
        assert_eq!(&*buf.lock().unwrap(), b"nextrestore");
    }

    #[test]
    fn drop_waits_for_all_submitted_bytes_even_when_the_queue_is_full() {
        let writer = FailOnce {
            failed: true,
            ..Default::default()
        };
        let buf = writer.restore.clone();
        let mut q = OutputThread::with_frames(writer, 16, 8).unwrap();
        for i in 0..8 {
            q.write_all(&[i]).unwrap();
            q.flush().unwrap();
        }
        drop(q);
        assert_eq!(&*buf.lock().unwrap(), &[0, 1, 2, 3, 4, 5, 6, 7]);
    }
}
