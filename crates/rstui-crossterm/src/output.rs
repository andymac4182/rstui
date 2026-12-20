//! Optional bounded pipeline for terminal output.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::thread::{self, JoinHandle};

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
    send: Option<SyncSender<Vec<u8>>>,
    back: Receiver<Returned>,
    worker: Option<JoinHandle<W>>,
    failure: Option<io::ErrorKind>,
}

impl<W: Write + Send + 'static> OutputThread<W> {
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
        let worker = thread::Builder::new()
            .name("rstui-output".into())
            .spawn(move || {
                while let Ok(mut bytes) = input.recv() {
                    let result = writer.write_all(&bytes).and_then(|()| writer.flush());
                    bytes.clear();
                    // Always return the buffer, including after a failed write.
                    // The terminal guard may still need to submit a restore.
                    if done.send(Returned { bytes, result }).is_err() {
                        break;
                    }
                }
                writer
            })?;
        Ok(Self {
            staged: Vec::with_capacity(capacity),
            spares: (0..frames).map(|_| Vec::with_capacity(capacity)).collect(),
            limit: frames,
            send: Some(send),
            back,
            worker: Some(worker),
            failure: None,
        })
    }
}

impl<W> OutputThread<W> {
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
