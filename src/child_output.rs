//! Reads what a child process prints, up to the moment it exits.
//!
//! A process the child leaves behind keeps the child's pipes open.
//! Reading them to the end of the file would wait for that process as well, so cargo-fc keeps a
//! writing end of its own and marks where the output ends once the child has exited.

use std::io::{self, PipeReader, PipeWriter, Read, Write as _};
use std::process::{Child, Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Marks the end of the output.
///
/// UTF-8 never contains this byte, and one that a program prints anyway only counts as the mark
/// once the child has exited.
const END: u8 = 0xFF;

/// A running child whose output ends when it exits.
pub(crate) struct CapturedChild {
    child: Child,
    exited: Arc<AtomicBool>,
    writers: Vec<PipeWriter>,
    stderr: ChildOutput,
    /// Present when it is captured, and otherwise inherited from cargo-fc.
    stdout: Option<ChildOutput>,
}

/// One output stream of a [`CapturedChild`].
pub(crate) struct ChildOutput {
    pipe: PipeReader,
    exited: Arc<AtomicBool>,
    ended: bool,
}

/// Starts `command` and captures its stderr, and its stdout if `capture_stdout` is set.
pub(crate) fn spawn(mut command: Command, capture_stdout: bool) -> io::Result<CapturedChild> {
    let exited = Arc::new(AtomicBool::new(false));
    let mut writers = Vec::new();
    let mut pipe = || -> io::Result<(ChildOutput, PipeWriter)> {
        let (pipe, writer) = io::pipe()?;
        writers.push(writer.try_clone()?);
        let output = ChildOutput {
            pipe,
            exited: Arc::clone(&exited),
            ended: false,
        };
        Ok((output, writer))
    };

    let (stderr, writer) = pipe()?;
    command.stderr(writer);
    let stdout = if capture_stdout {
        let (stdout, writer) = pipe()?;
        command.stdout(writer);
        Some(stdout)
    } else {
        None
    };
    Ok(CapturedChild {
        child: command.spawn()?,
        exited,
        writers,
        stderr,
        stdout,
    })
}

impl CapturedChild {
    /// Lets `read` read stderr and the captured stdout until the child exits, and returns the
    /// child's status with the result.
    pub(crate) fn read<T>(
        self,
        read: impl FnOnce(ChildOutput, Option<ChildOutput>) -> T,
    ) -> io::Result<(ExitStatus, T)> {
        let Self {
            mut child,
            exited,
            writers,
            stderr,
            stdout,
        } = self;
        std::thread::scope(|scope| {
            // Both at once, because the child blocks on a full pipe.
            let status = scope.spawn(move || {
                let status = child.wait()?;
                exited.store(true, Ordering::Release);
                for mut writer in writers {
                    match writer.write_all(&[END]) {
                        // Nobody reads this stream any more.
                        Err(err) if err.kind() == io::ErrorKind::BrokenPipe => {}
                        result => result?,
                    }
                }
                io::Result::Ok(status)
            });
            let result = read(stderr, stdout);
            let status = status
                .join()
                .map_err(|_| io::Error::other("the thread that waits for the child panicked"))??;
            Ok((status, result))
        })
    }
}

impl Read for ChildOutput {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.ended {
            return Ok(0);
        }
        let read = self.pipe.read(buf)?;
        if self.exited.load(Ordering::Acquire)
            && let Some(end) = buf.iter().take(read).position(|byte| *byte == END)
        {
            self.ended = true;
            return Ok(end);
        }
        Ok(read)
    }
}
