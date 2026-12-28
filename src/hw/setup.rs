//! Windows: setting up, updating and removing the hardware service, and what state it is in. Nothing here happens
//! without the user asking: PawnIO is installed by the user from its own site, and the service by a button that
//! brings up Windows' permission prompt.

use super::status::Status;

/// Where the user gets the driver. Cinder doesn't ship or install it.
pub const PAWNIO_SITE: &str = "https://pawnio.eu/";

/// What is on this PC, as far as an unprivileged look can tell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Found {
    /// PawnIO's version, when it is installed.
    pub driver: Option<String>,
    /// The Cinder version that set the service up, when it is set up.
    pub service: Option<String>,
    /// The service's last status document, however old.
    pub status: Option<Status>,
}

/// The hardware service, as the pages see it.
#[derive(Clone, Debug, PartialEq)]
pub enum State {
    /// PawnIO isn't installed: nothing can be read, set up or not.
    NoDriver,
    /// PawnIO is installed and the service isn't set up.
    Missing,
    /// Set up by another Cinder version: set it up again. It keeps reading meanwhile if it writes this layout.
    Outdated(String),
    /// Set up and not running (it stops when no Cinder window is open; the app starts it).
    Stopped,
    /// Running, but something keeps it from reading: its first error.
    Failed(String),
    Running,
}

pub fn state(found: &Found, now: u64) -> State {
    let live = found.status.as_ref().filter(|s| s.live(now));
    match (&found.driver, &found.service) {
        (None, _) => State::NoDriver,
        (Some(_), None) => State::Missing,
        (Some(_), Some(v)) if v != env!("CARGO_PKG_VERSION") => State::Outdated(v.chars().take(24).collect()),
        (Some(_), Some(_)) => match live {
            None => State::Stopped,
            Some(s) => s.errors.first().map_or(State::Running, |e| State::Failed(e.clone())),
        },
    }
}

/// A look at this PC: PawnIO's version from the registry, the service's version note and its status file. Cheap
/// enough for every few seconds; needs no rights.
pub fn found() -> Found {
    #[cfg(windows)]
    {
        win::found()
    }
    #[cfg(not(windows))]
    {
        Found::default()
    }
}

/// Set up (or update) the service: Windows asks for permission. `board`: also read the motherboard's sensor chip.
pub fn set_up(board: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        win::set_up(board)
    }
    #[cfg(not(windows))]
    {
        let _ = board;
        Err("The hardware service is for Windows.".into())
    }
}

/// Stop and remove the service and its folder. Windows asks for permission. Ok when it wasn't there.
pub fn remove() -> Result<(), String> {
    #[cfg(windows)]
    {
        win::remove()
    }
    #[cfg(not(windows))]
    {
        Ok(())
    }
}

/// Ask Windows to start the service if it is set up and not running. No permission prompt: the service lets a
/// signed-in user start it (and nothing more). Does nothing when it isn't set up.
pub fn start() {
    #[cfg(windows)]
    win::start();
}

/// The modes cinder.exe runs in for the service: `--hw-setup [board]` and `--hw-remove` (through Windows' permission
/// prompt) and `--hw-service` (started by Windows' service manager). None for any other start.
pub fn run_mode(args: &[String]) -> Option<i32> {
    #[cfg(windows)]
    {
        win::run_mode(args)
    }
    #[cfg(not(windows))]
    {
        let _ = args;
        None
    }
}

#[cfg(windows)]
mod win {
    use super::Found;

    pub fn found() -> Found {
        Found::default()
    }

    pub fn set_up(_board: bool) -> Result<(), String> {
        Err("not built yet".into())
    }

    pub fn remove() -> Result<(), String> {
        Ok(())
    }

    pub fn start() {}

    pub fn run_mode(_args: &[String]) -> Option<i32> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::status::LAYOUT;

    fn found(driver: bool, service: Option<&str>, status: Option<Status>) -> Found {
        Found { driver: driver.then(|| "2.2.0".to_string()), service: service.map(str::to_string), status }
    }

    #[test]
    fn each_state_from_what_is_found() {
        let ours = env!("CARGO_PKG_VERSION");
        let live = Status { hw: LAYOUT, at: 1000, ..Status::default() };
        assert_eq!(state(&found(false, Some(ours), Some(live.clone())), 1000), State::NoDriver);
        assert_eq!(state(&found(true, None, None), 1000), State::Missing);
        assert_eq!(state(&found(true, Some("0.20.0"), Some(live.clone())), 1000), State::Outdated("0.20.0".into()));
        assert_eq!(state(&found(true, Some(ours), None), 1000), State::Stopped);
        assert_eq!(state(&found(true, Some(ours), Some(live.clone())), 1060), State::Stopped);
        assert_eq!(state(&found(true, Some(ours), Some(live.clone())), 1001), State::Running);
        let failed = Status { errors: vec!["PawnIO refused Cinder's module.".into(), "second".into()], ..live };
        assert_eq!(state(&found(true, Some(ours), Some(failed)), 1001), State::Failed("PawnIO refused Cinder's module.".into()));
    }
}
