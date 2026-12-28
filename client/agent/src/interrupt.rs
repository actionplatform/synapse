use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;

use crate::{Control, LOOK};

static ASKED: AtomicBool = AtomicBool::new(false);

/// Stops the agent of `control` when the terminal or the system asks this process to end.
pub fn stop_on_signal(control: Arc<Control>) -> io::Result<()> {
    listen()?;

    thread::spawn(move || {
        while !ASKED.load(Ordering::SeqCst) {
            thread::sleep(LOOK);
        }

        tracing::info!("stopping: the running tasks go back to the cluster");
        control.stop();
    });

    Ok(())
}

/// A signal that the process was told to ignore, such as with `nohup`, stays ignored.
#[cfg(unix)]
fn listen() -> io::Result<()> {
    extern "C" fn asked(_signal: libc::c_int) {
        ASKED.store(true, Ordering::SeqCst);
    }

    let checked = |answer: libc::c_int| if answer == 0 { Ok(()) } else { Err(io::Error::last_os_error()) };

    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };

        checked(unsafe { libc::sigaction(signal, std::ptr::null(), &mut action) })?;

        if action.sa_sigaction == libc::SIG_IGN {
            continue;
        }

        action.sa_sigaction = asked as *const () as libc::sighandler_t;
        action.sa_flags = libc::SA_RESTART;

        checked(unsafe { libc::sigemptyset(&mut action.sa_mask) })?;
        checked(unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) })?;
    }

    Ok(())
}

#[cfg(windows)]
fn listen() -> io::Result<()> {
    use windows_sys::core::BOOL;
    use windows_sys::Win32::System::Console::{SetConsoleCtrlHandler, CTRL_BREAK_EVENT, CTRL_C_EVENT};

    /// Windows ends the process as soon as the answer to a closed console returns.
    unsafe extern "system" fn asked(event: u32) -> BOOL {
        ASKED.store(true, Ordering::SeqCst);

        if event != CTRL_C_EVENT && event != CTRL_BREAK_EVENT {
            thread::sleep(crate::END_LIMIT);
        }

        1
    }

    if unsafe { SetConsoleCtrlHandler(Some(asked), 1) } == 0 {
        return Err(io::Error::last_os_error());
    }

    Ok(())
}
