//! The Windows setup program's two optional ticks: frame rates in games, and PawnIO with Cinder's hardware service.
//! Both need an administrator, so the setup program runs `--setup-extras` as the user, which leaves out what this PC
//! already has and brings up one permission prompt for the rest. In the app both stay where they were: the Frame rates
//! switch, and Settings → Hardware sensors.

/// PawnIO's own installer: the release the setup program downloads from its author's page on GitHub. Nothing else is
/// run: the bytes must have this SHA-256.
#[cfg_attr(not(windows), allow(dead_code))]
pub const DRIVER_SHA256: &str = "1f519a22e47187f70a1379a48ca604981c4fcf694f4e65b734aaa74a9fba3032";

/// What didn't work, as bits of the exit code (cinder.iss says them in words); `RESTART` isn't a failure.
#[cfg_attr(not(windows), allow(dead_code))]
const FPS: i32 = 1;
#[cfg_attr(not(windows), allow(dead_code))]
const DRIVER: i32 = 2;
#[cfg_attr(not(windows), allow(dead_code))]
const SERVICE: i32 = 4;
#[cfg_attr(not(windows), allow(dead_code))]
const RESTART: i32 = 8;
/// Tells the elevated step's own answer from Windows' error codes and a crash's; not passed on.
#[cfg(windows)]
const OURS: i32 = 64;
/// Anything else that went wrong: none of the bits.
#[cfg(windows)]
const BROKE: i32 = 100;

/// What is asked for: frame rates, the hardware service, and PawnIO's installer where PawnIO isn't there yet.
#[derive(Debug, Default, PartialEq)]
struct Ask {
    fps: bool,
    hw: bool,
    driver: Option<String>,
}

/// `[fps] [hw [<PawnIO's installer>]]`, in that order and nothing else.
#[cfg_attr(not(windows), allow(dead_code))]
fn ask(args: &[&str]) -> Option<Ask> {
    let (fps, rest) = args.strip_prefix(&["fps"]).map_or((false, args), |r| (true, r));
    let (hw, rest) = rest.strip_prefix(&["hw"]).map_or((false, rest), |r| (true, r));
    let driver = match rest {
        [] => None,
        // (a quote in it would end the argument early in the elevated start below)
        [path] if hw && !path.is_empty() && !path.contains('"') => Some(path.to_string()),
        _ => return None,
    };
    (fps || hw).then_some(Ask { fps, hw, driver })
}

/// `--setup-extras …` as the user, and `--setup-extras-now <account SID> …` elevated. None for any other start.
#[cfg(windows)]
pub fn run_mode(args: &[String]) -> Option<i32> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args[..] {
        ["--setup-extras", ref rest @ ..] => Some(ask(rest).map_or(BROKE, win::start)),
        ["--setup-extras-now", sid, ref rest @ ..] => Some(ask(rest).map_or(BROKE, |a| {
            // as for the service's own set-up: a file another program keeps busy can't hold up an elevated process for ever.
            // (3 minutes for PawnIO's installer, 2 for the service)
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(360));
                std::process::exit(BROKE);
            });
            match win::now(sid, a) {
                0 => 0,
                code => code | OURS,
            }
        })),
        _ => None,
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use crate::hw::setup::{MIN_DRIVER, found, version};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// In Program Files, while PawnIO's installer runs.
    const DRIVER_DIR: &str = r"Cinder\PawnIO setup";

    fn driver_there() -> bool {
        found().driver.and_then(|v| version(&v)).is_some_and(|v| v >= MIN_DRIVER)
    }

    /// The account is read here: whoever gives Windows permission may be another one.
    pub fn start(mut a: Ask) -> i32 {
        let Some(sid) = crate::fps::my_sid() else { return if a.fps { FPS } else { 0 } | if a.hw { SERVICE } else { 0 } };
        a.fps &= !crate::fps::is_allowed(&sid);
        a.hw &= !(driver_there() && found().service.as_deref() == Some(env!("CARGO_PKG_VERSION")));
        if !a.fps && !a.hw {
            return 0;
        }
        let mut args = format!("--setup-extras-now {sid}");
        if a.fps {
            args += " fps";
        }
        if a.hw {
            args += " hw";
            if let Some(path) = &a.driver {
                args += &format!(" \"{path}\"");
            }
        }
        match crate::nvtask::run_elevated(&args).map_err(|code| code as i32) {
            Ok(()) => 0,
            Err(1223) => 1223, // the user said no
            Err(code) if code & !(FPS | DRIVER | SERVICE | RESTART) == OURS => code & !OURS,
            Err(code) => {
                crate::diag::log(&format!("setup: the extras ended with code {code}"));
                BROKE
            }
        }
    }

    pub fn now(sid: &str, a: Ask) -> i32 {
        let run = |mode: fn(&[String]) -> Option<i32>, args: &[&str]| mode(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>()) == Some(0);
        let mut code = 0;
        if a.fps && !run(crate::fps::run_mode, &["--fps-setup", sid]) {
            code |= FPS;
        }
        if !a.hw {
            return code;
        }
        if !driver_there() {
            match a.driver.ok_or_else(|| "no installer".to_string()).and_then(|path| install(&path)) {
                Ok(true) => code |= RESTART,
                Ok(false) => {}
                Err(e) => {
                    crate::diag::log(&format!("setup: PawnIO wasn't installed: {e}"));
                    return code | DRIVER;
                }
            }
        }
        // a service that is there already keeps its settings (the motherboard's chip, case fan control)
        let had = found();
        let args: &[&str] = match &had.fans {
            Some(tune) => &["--hw-setup", "fans", tune],
            None if had.board == Some(true) => &["--hw-setup", "board"],
            None => &["--hw-setup"],
        };
        if run(crate::hw::setup::run_mode, args) { code } else { code | SERVICE }
    }

    /// Runs PawnIO's installer. True: Windows wants a restart to finish it.
    fn install(path: &str) -> Result<bool, String> {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        if crate::update::sha256(&bytes) != DRIVER_SHA256 {
            return Err("it isn't the file Cinder expects".into());
        }
        // from a folder only administrators can write in, so what runs is what was checked
        let dir = crate::nvtask::program_files().ok_or("no Program Files")?.join(DRIVER_DIR);
        let exe = dir.join("PawnIO_setup.exe");
        let done = (|| {
            std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            std::fs::write(&exe, &bytes).map_err(|e| e.to_string())?;
            let mut p = Command::new(&exe).args(["-install", "-silent"]).spawn().map_err(|e| e.to_string())?;
            let since = Instant::now();
            loop {
                match p.try_wait().map_err(|e| e.to_string())?.map(|s| s.code()) {
                    Some(Some(0)) => return Ok(false),
                    Some(Some(3010)) => return Ok(true),
                    Some(code) => return Err(format!("its installer ended with {code:?}")),
                    None if since.elapsed() > Duration::from_secs(180) => return Err("its installer didn't finish in 3 minutes".into()),
                    None => std::thread::sleep(Duration::from_millis(200)),
                }
            }
        })();
        // (an installer that just ended can stay locked for a moment)
        crate::nvtask::retry(|| std::fs::remove_dir_all(&dir).is_ok() || !dir.exists());
        // (Cinder's own folder there only if nothing else of Cinder's is in it)
        let _ = dir.parent().map(std::fs::remove_dir);
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_was_ticked_is_asked_for() {
        let path = r"C:\Users\x y\AppData\Local\Temp\is-1.tmp\PawnIO_setup.exe";
        assert_eq!(ask(&["fps"]), Some(Ask { fps: true, ..Default::default() }));
        assert_eq!(ask(&["hw"]), Some(Ask { hw: true, ..Default::default() }));
        assert_eq!(ask(&["fps", "hw", path]), Some(Ask { fps: true, hw: true, driver: Some(path.into()) }));
        for bad in [&[] as &[&str], &["x"], &["hw", "fps", "x"], &["fps", path], &["hw", "a\" fps"], &["hw", ""], &["hw", path, "x"]] {
            assert_eq!(ask(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_setup_program_downloads_the_driver_this_program_runs() {
        let iss = include_str!("../packaging/windows/cinder.iss");
        let min = crate::hw::setup::MIN_DRIVER.map(|n| n.to_string()).join(".");
        assert!(iss.contains(&format!("https://github.com/namazso/PawnIO.Setup/releases/download/{min}/PawnIO_setup.exe")));
        assert!(iss.contains(DRIVER_SHA256) && iss.contains(&format!("StrToVersion('{min}.0'")));
        // an update from inside Cinder runs it with /SILENT: nobody ticked anything, so nothing is asked or set up
        let ticked = &iss[iss.find("function Ticked(").unwrap()..];
        assert!(ticked[..ticked.find("end;").unwrap()].contains("not WizardSilent and WizardIsTaskSelected"));
        assert_eq!(iss.matches("WizardIsTaskSelected").count(), 1);
        for (bit, said) in [(FPS, "Frame rates"), (DRIVER, "PawnIO"), (SERVICE, "hardware service"), (RESTART, "Restart the PC")] {
            let at = iss.find(&format!("Code and {bit} <> 0")).unwrap();
            assert!(iss[at..].lines().take(2).any(|l| l.contains(said)), "{bit}");
        }
    }
}
