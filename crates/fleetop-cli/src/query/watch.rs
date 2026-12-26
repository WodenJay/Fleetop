use crate::output::Error;
use fleetop_core::daemon::{Client, Monitoring, Status, StatusOptions};
use std::{
    io::{self, IsTerminal},
    iter::Peekable,
    process::ExitCode,
    time::{Duration, Instant},
    vec::IntoIter,
};

pub(super) const HELP: &str =
    "  --watch           Refresh in place, append frames when redirected, or print
                    one JSON object per line with --json. Ctrl+C stops this
                    watch. Without --watch, show one result.
  --interval SEC    Positive seconds between rounds (fractions allowed;
                    default: 1). Requires --watch. Does not change sampling.
  --count N         Stop after N rounds (positive integer; default: unlimited).
                    Requires --watch.";

#[cfg(windows)]
fn handle_interrupt() -> io::Result<()> {
    use windows_sys::Win32::System::Console::{CTRL_C_EVENT, SetConsoleCtrlHandler};
    unsafe extern "system" fn interrupt(event: u32) -> i32 {
        if event == CTRL_C_EVENT {
            std::process::exit(130);
        }
        0
    }
    // SAFETY: the callback is valid for the rest of this CLI process.
    if unsafe {
        SetConsoleCtrlHandler(Some(interrupt), 1) == 0 || SetConsoleCtrlHandler(None, 0) == 0
    } {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn handle_interrupt() -> io::Result<()> {
    extern "C" fn interrupt(_: libc::c_int) {
        // SAFETY: _exit is async-signal-safe and closes the subscription.
        unsafe { libc::_exit(130) }
    }
    // SAFETY: interrupt has the signal handler ABI and static lifetime.
    if unsafe { libc::signal(libc::SIGINT, interrupt as *const () as libc::sighandler_t) }
        == libc::SIG_ERR
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Watch {
    pub(super) enabled: bool,
    interval: Option<Duration>,
    count: Option<u64>,
}

impl Watch {
    pub(super) fn flag(
        &mut self,
        arg: &str,
        args: &mut Peekable<IntoIter<String>>,
        errors: &mut Vec<Error>,
    ) -> bool {
        if arg == "--watch" {
            self.enabled = true;
            return true;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        if !matches!(key, "--interval" | "--count") {
            return false;
        }
        let value = inline
            .map(String::from)
            .or_else(|| args.next_if(|s| !s.starts_with("--") && s != "-h"))
            .unwrap_or_default();
        if key == "--interval" {
            let interval = value
                .parse()
                .ok()
                .and_then(|sec| Duration::try_from_secs_f64(sec).ok())
                .unwrap_or_default();
            if interval.is_zero() {
                errors.push(Error::input("--interval requires positive seconds."));
            }
            self.interval = Some(interval);
        } else {
            let count = value.parse().unwrap_or_default();
            if count == 0 {
                errors.push(Error::input("--count requires a positive integer."));
            }
            self.count = Some(count);
        }
        true
    }

    pub(super) fn run(
        &self,
        aliases: Vec<String>,
        mut query: StatusOptions,
        json: bool,
        disabled: impl Fn(Monitoring) -> Option<ExitCode>,
        display: impl Fn(&Status) -> ExitCode,
    ) -> io::Result<ExitCode> {
        handle_interrupt()?;
        let mut client = Client::start()?;
        query.watch = true;
        let mut subscription = client.subscribe(aliases).with_options(query);
        let mut frame = subscription.next_status()?;
        let interactive = !json && io::stdout().is_terminal();
        let interval = self.interval.unwrap_or(Duration::from_secs(1));
        let mut remaining = self.count;
        loop {
            let start = Instant::now();
            if interactive {
                print!("\x1b[H\x1b[2J");
            }
            if let Some(code) = disabled(frame.monitoring()) {
                return Ok(code);
            }
            let code = display(&frame);
            if let Some(n) = &mut remaining {
                *n -= 1;
                if *n == 0 {
                    return Ok(code);
                }
            }
            frame = subscription.refresh_after(interval.saturating_sub(start.elapsed()))?;
        }
    }

    pub(super) fn validate(&self, errors: &mut Vec<Error>) {
        if !self.enabled {
            if self.interval.is_some() {
                errors.push(Error::input("--interval requires --watch."));
            }
            if self.count.is_some() {
                errors.push(Error::input("--count requires --watch."));
            }
        }
    }
}
