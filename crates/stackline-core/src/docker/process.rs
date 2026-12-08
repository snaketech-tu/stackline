//! Child processes that carry Docker traffic (`ssh`), and how they are kept
//! from outliving Stackline.
//!
//! Every child is killed when its handle is dropped, a [`ProcessGroup`] kills
//! all of its children at once, and on Windows every child also belongs to a
//! job object that the system closes when Stackline exits in any way, a crash
//! or a kill from the Task Manager included. Without that, an `ssh` forward
//! would keep the server's Docker reachable after Stackline is gone.

use std::io;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::{Arc, Mutex, Weak};
use std::task::{Context, Poll};

use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader, ReadBuf};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

/// Environment variables a child must not inherit.
const SECRETS: [&str; 2] = ["STACKLINE_TOKEN", "SWARMDASH_TOKEN"];

/// Prepares a command for running in the background: no console window on
/// Windows, killed when dropped, and without Stackline's secrets.
pub fn background(mut cmd: Command) -> Command {
    cmd.kill_on_drop(true);
    for k in SECRETS {
        cmd.env_remove(k);
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// Children that are stopped together, e.g. every `ssh` of one connection.
#[derive(Default)]
pub struct ProcessGroup {
    members: Mutex<Vec<Weak<Mutex<Child>>>>,
}

impl ProcessGroup {
    /// Takes over a child. It is killed with the group, or when the returned
    /// handle is dropped, whichever comes first.
    pub fn adopt(&self, child: Child) -> Arc<Mutex<Child>> {
        #[cfg(windows)]
        job::contain(&child);
        let child = Arc::new(Mutex::new(child));
        let mut members = self.members.lock().unwrap();
        members.retain(|m| m.strong_count() > 0);
        members.push(Arc::downgrade(&child));
        child
    }

    /// Kills every child of the group that still runs.
    pub fn kill_all(&self) {
        for m in self.members.lock().unwrap().drain(..) {
            if let Some(child) = m.upgrade() {
                let _ = child.lock().unwrap().start_kill();
            }
        }
    }

    /// How many children of the group are alive.
    pub fn alive(&self) -> usize {
        self.members.lock().unwrap().iter().filter_map(Weak::upgrade).filter(|c| matches!(c.lock().unwrap().try_wait(), Ok(None))).count()
    }
}

/// The last lines a child printed on stderr, for error messages.
#[derive(Clone, Default)]
pub struct StderrTail(Arc<Mutex<String>>);

impl StderrTail {
    const KEEP: usize = 4096;

    /// Reads the child's stderr in the background.
    pub fn follow(&self, child: &mut Child) {
        let Some(err) = child.stderr.take() else { return };
        let sink = self.0.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let mut s = sink.lock().unwrap();
                s.push_str(&line);
                s.push('\n');
                if s.len() > 2 * Self::KEEP {
                    let cut = s.len() - Self::KEEP;
                    let cut = (cut..s.len()).find(|i| s.is_char_boundary(*i)).unwrap_or(s.len());
                    s.drain(..cut);
                }
            }
        });
    }

    /// The last non-empty line.
    pub fn last(&self) -> Option<String> {
        let s = self.0.lock().unwrap();
        s.lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
    }

    /// Everything kept, trimmed.
    pub fn text(&self) -> String {
        self.0.lock().unwrap().trim().to_string()
    }
}

/// A byte stream over the stdin and stdout of a child process, such as
/// `ssh host docker system dial-stdio`. The child is killed when the stream
/// is dropped.
pub struct ChildStream {
    stdout: ChildStdout,
    stdin: ChildStdin,
    _child: Arc<Mutex<Child>>,
}

impl ChildStream {
    /// Starts `cmd` with piped stdio, as a member of `group`.
    pub fn spawn(cmd: Command, group: &ProcessGroup, stderr: &StderrTail) -> io::Result<ChildStream> {
        let mut cmd = background(cmd);
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = cmd.spawn()?;
        stderr.follow(&mut child);
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("the child process has no stdio"));
        };
        Ok(ChildStream { stdout, stdin, _child: group.adopt(child) })
    }
}

impl AsyncRead for ChildStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdout).poll_read(cx, buf)
    }
}

impl AsyncWrite for ChildStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.stdin).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.stdin).poll_shutdown(cx)
    }
}

/// One job object for the whole process. Windows closes its handle when
/// Stackline exits, which kills every process in it.
#[cfg(windows)]
mod job {
    use std::sync::OnceLock;

    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JobObjectExtendedLimitInformation, SetInformationJobObject,
    };

    struct Job(HANDLE);
    // The handle is only passed to thread-safe system calls.
    unsafe impl Send for Job {}
    unsafe impl Sync for Job {}

    fn job() -> Option<&'static Job> {
        static JOB: OnceLock<Option<Job>> = OnceLock::new();
        JOB.get_or_init(|| {
            // SAFETY: plain Win32 calls with valid arguments; the handle is
            // never closed, the system closes it when the process ends.
            unsafe {
                let h = CreateJobObjectW(std::ptr::null(), std::ptr::null());
                if h.is_null() {
                    tracing::warn!("could not create a job object: {}", std::io::Error::last_os_error());
                    return None;
                }
                let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
                let size = std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
                if SetInformationJobObject(h, JobObjectExtendedLimitInformation, (&raw const info).cast(), size) == 0 {
                    tracing::warn!("could not configure the job object: {}", std::io::Error::last_os_error());
                    return None;
                }
                Some(Job(h))
            }
        })
        .as_ref()
    }

    /// Puts a child into the job, so it ends when Stackline ends.
    pub fn contain(child: &tokio::process::Child) {
        let (Some(job), Some(handle)) = (job(), child.raw_handle()) else { return };
        // SAFETY: both handles are valid for the duration of the call.
        if unsafe { AssignProcessToJobObject(job.0, handle as HANDLE) } == 0 {
            tracing::warn!("could not tie ssh to Stackline's lifetime: {}", std::io::Error::last_os_error());
        }
    }
}
