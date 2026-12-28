use std::collections::VecDeque;
use std::io::{self, Read};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::Duration;

use process_wrap::std::{CommandWrap, KillOnDrop};

use crate::constants;

pub(super) struct Process {
    stop: mpsc::Sender<()>,
    monitor: JoinHandle<()>,
}

impl Process {
    pub fn spawn(
        mut command: Command,
        on_exit: impl FnOnce(io::Result<ExitStatus>, String) + Send + 'static,
    ) -> io::Result<Self> {
        // A shared pipe preserves interleaved stdout/stderr and needs only one reader.
        let (reader, writer) = io::pipe()?;
        command
            .stdin(Stdio::null())
            .stdout(writer.try_clone()?)
            .stderr(writer);
        let mut command = CommandWrap::from(command);
        // Tool managers such as Rokit spawn another executable. Stop the entire
        // process group (Windows job), including that server, before reusing a port.
        #[cfg(unix)]
        command.wrap(process_wrap::std::ProcessGroup::leader());
        #[cfg(windows)]
        command.wrap(process_wrap::std::JobObject);
        let mut child = command.wrap(KillOnDrop).spawn()?;
        drop(command);
        let log = thread::Builder::new().spawn(move || read_tail(reader))?;
        let (stop, rx) = mpsc::channel();
        let monitor = thread::Builder::new().spawn(move || {
            let poll = Duration::from_millis(constants::SYNC_EXIT_POLL_MS);
            let result = loop {
                match rx.recv_timeout(poll) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break None,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                match child.try_wait() {
                    Ok(None) => continue,
                    Ok(Some(status)) => break Some(Ok(status)),
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) => break Some(Err(err)),
                }
            };
            // KillOnDrop kills and waits even on unwind or a failed thread spawn.
            drop(child);
            let tail = log.join().unwrap_or_default();
            if let Some(result) = result {
                on_exit(result, tail);
            }
        })?;
        Ok(Self { stop, monitor })
    }

    pub fn id(&self) -> ThreadId {
        self.monitor.thread().id()
    }

    pub fn stop(self) {
        let _ = self.stop.send(());
        let _ = self.monitor.join();
    }
}

fn read_tail(mut reader: impl Read) -> String {
    // Limit bytes, not lines. A child can emit arbitrarily long lines or invalid UTF-8.
    let mut tail = VecDeque::with_capacity(constants::SYNC_LOG_CAPACITY_BYTES);
    let mut buf = [0; constants::SYNC_LOG_CAPACITY_BYTES];
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let excess = (tail.len() + n).saturating_sub(constants::SYNC_LOG_CAPACITY_BYTES);
                tail.drain(..excess);
                tail.extend(&buf[..n]);
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(tail.make_contiguous())
        .trim()
        .to_owned()
}
