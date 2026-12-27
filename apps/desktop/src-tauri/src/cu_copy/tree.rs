//! A program that is ended together with all that it has started.

use std::io;
use std::process::{Child, Command, ExitStatus};

pub(super) struct Tree {
    program: Child,
    #[cfg(windows)]
    job: Option<std::os::windows::io::OwnedHandle>,
}

impl Tree {
    /// `command` has its pipes already.
    pub fn start(command: &mut Command) -> io::Result<Self> {
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(command, 0);
        let program = command.spawn()?;
        Ok(Self {
            #[cfg(windows)]
            job: job_with(&program),
            program,
        })
    }

    pub fn program(&mut self) -> &mut Child {
        &mut self.program
    }

    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.program.try_wait()
    }

    pub fn wait(&mut self) -> io::Result<ExitStatus> {
        self.program.wait()
    }

    /// Does not wait until they are gone. An `adb` could go on for as long as a large file takes. A server of adb that was
    /// there before is not one of them.
    pub fn kill(&mut self) {
        #[cfg(unix)]
        {
            use rustix::process::{kill_process_group, Pid, Signal};
            if let Some(group) = i32::try_from(self.program.id())
                .ok()
                .and_then(Pid::from_raw)
            {
                let _ = kill_process_group(group, Signal::KILL);
            }
        }
        #[cfg(windows)]
        if let Some(job) = &self.job {
            use std::os::windows::io::AsRawHandle;
            use windows_sys::Win32::System::JobObjects::TerminateJobObject;
            // SAFETY: the job is open for as long as it is owned here.
            unsafe { TerminateJobObject(job.as_raw_handle(), 1) };
        }
        let _ = self.program.kill();
    }
}

/// Everything that `program` starts from now on belongs to its job too. The job does not end them when it is closed: a
/// server of adb that a copy had to start goes on for the engine. `None` when Windows refuses; then only the program itself
/// is ended.
#[cfg(windows)]
fn job_with(program: &Child) -> Option<std::os::windows::io::OwnedHandle> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr::null;
    use windows_sys::Win32::System::JobObjects::{AssignProcessToJobObject, CreateJobObjectW};
    // SAFETY: both handles are open, and nobody else owns that of the job.
    unsafe {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return None;
        }
        let job = OwnedHandle::from_raw_handle(job);
        let is_in = AssignProcessToJobObject(job.as_raw_handle(), program.as_raw_handle()) != 0;
        is_in.then_some(job)
    }
}
