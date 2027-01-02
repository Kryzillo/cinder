//! Windows: NVIDIA tuning (beta). NVIDIA's library only lets an administrator change settings and Cinder runs
//! without admin rights, so a one-time setup (one Windows permission prompt) copies cinder.exe into an admin-only
//! folder (%ProgramFiles%\Cinder\NVIDIA) and registers a scheduled task that runs that copy as SYSTEM (at sign-in,
//! and again if it stops) with `--nvidia-daemon <tune.json>`. The task reads only that file, clamps every value into the card's own ranges (the
//! shared `tune::nv_*` code the Linux helper uses) and writes its status into its own folder, never into one the
//! user can write. The app's Apply just rewrites tune.json; the task notices within 2 s.

use serde_json::{Value, json};

pub const TASK: &str = "Cinder NVIDIA tuning";

/// The scheduled task. Written as XML, as schtasks' switches would stop it after 3 days and on battery power.
/// Started every minute as well as at sign-in (ignored while it runs), so a task that died mid-curve, however it
/// ended, comes back and takes the fans over again.
pub fn task_xml(exe: &str, tune: &str) -> String {
    let esc = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;");
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>Applies Cinder's NVIDIA tuning (beta). Turning NVIDIA tuning off in Cinder removes it.</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>
    <TimeTrigger><Repetition><Interval>PT1M</Interval><StopAtDurationEnd>false</StopAtDurationEnd></Repetition><StartBoundary>2020-01-01T00:00:00</StartBoundary><Enabled>true</Enabled></TimeTrigger>
  </Triggers>
  <Principals><Principal id="System"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
  </Settings>
  <Actions Context="System"><Exec><Command>{}</Command><Arguments>--nvidia-daemon "{}"</Arguments></Exec></Actions>
</Task>
"#,
        esc(exe),
        esc(tune)
    )
}

/// A tune.json path the elevated side accepts: on a local drive, named tune.json, and nothing that could break out of
/// the task's quotes or be expanded by Task Scheduler (%VAR%).
pub fn tune_arg_ok(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() > 3
        && b.len() < 1024
        && b[0].is_ascii_alphabetic()
        && b[1..3] == *b":\\"
        && p.ends_with(r"\tune.json")
        && !p.split('\\').any(|s| s == "..")
        && !p.chars().any(|c| c == '"' || c == '%' || c == '/' || c.is_control())
}

/// The background task, as the Tuning page sees it.
#[derive(Debug, PartialEq)]
pub enum Setup {
    Missing,
    /// Set up by another Cinder version (this one's files may differ): set up again.
    Outdated(String),
    /// Set up, but not running (it stops if NVIDIA's library never loads, and is started again within a minute).
    Stopped,
    /// Running, but for another Windows account's tune.
    OtherAccount,
    Running,
}

/// `status`: the task's status file plus "nv_setup", the version that set it up (see `status`).
pub fn setup_state(status: &Value, now: u64) -> Setup {
    match status["nv_setup"].as_str() {
        None => Setup::Missing,
        // before the version: setting it up here takes it from the other account, whatever version that one has
        _ if status["nv_other"] == true => Setup::OtherAccount,
        Some(v) if v != env!("CARGO_PKG_VERSION") => Setup::Outdated(v.chars().take(24).collect()),
        _ if alive(status, now) => Setup::Running,
        _ => Setup::Stopped,
    }
}

/// The task wrote its status file lately: it does so once a minute, and whenever something changes.
fn alive(status: &Value, now: u64) -> bool {
    status["at"].as_u64().is_some_and(|at| now.abs_diff(at) <= 90)
}

/// Windows' stand-in for the Linux helper's status: AMD's (applied by the app) with the NVIDIA task's errors and hold.
pub fn merge(amd: Option<Value>, nv: Option<Value>) -> Option<Value> {
    let (amd, mut out) = match (amd, nv) {
        (a, None) => return a,
        (None, n) => return n,
        (Some(a), Some(n)) => (a, n),
    };
    let errors: Vec<Value> = amd["errors"].as_array().into_iter().chain(out["errors"].as_array()).flatten().cloned().collect();
    let held = amd["safe_start"] == true || out["safe_start"] == true;
    out["errors"] = json!(errors);
    out["safe_start"] = json!(held);
    Some(out)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::{Setup, TASK, alive, setup_state, task_xml, tune_arg_ok};
    use crate::nvml::{Device, Nvml};
    use crate::setup::Restart;
    use crate::sys::wide;
    use crate::tune::{self, NvState};
    use serde_json::{Value, json};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    fn now_ms() -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
    }

    /// %ProgramFiles%\Cinder\NVIDIA: only administrators can write there, so a normal program can't swap the file
    /// that runs elevated.
    fn dir() -> Option<PathBuf> {
        program_files().map(|p| p.join(r"Cinder\NVIDIA"))
    }

    /// Asked of Windows, not read from %ProgramFiles%, which the caller could change, nor taken to be on C:.
    pub fn program_files() -> Option<PathBuf> {
        use windows_sys::Win32::System::Com::CoTaskMemFree;
        use windows_sys::Win32::UI::Shell::{FOLDERID_ProgramFiles, SHGetKnownFolderPath};
        let mut p = null_mut();
        // SAFETY: Windows allocates the string, which is read up to its NUL and freed
        unsafe {
            let ok = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut p) == 0 && !p.is_null();
            let out = ok.then(|| String::from_utf16_lossy(std::slice::from_raw_parts(p, (0..).take_while(|&k| *p.add(k) != 0).count())));
            CoTaskMemFree(p.cast());
            out.filter(|s| !s.is_empty()).map(PathBuf::from)
        }
    }

    /// The task's status file, for test reports.
    pub fn status_path() -> Option<PathBuf> {
        dir().map(|d| d.join("status.json"))
    }

    /// The task's status plus "nv_setup": the Cinder version that set it up (absent when it isn't set up).
    pub fn status() -> Value {
        let Some(d) = dir() else { return json!({}) };
        let read = |name: &str| fs::read(d.join(name)).ok().filter(|b| b.len() <= 65536);
        let mut v = read("status.json").and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
        if let Some(ver) = read("version.txt") {
            v["nv_setup"] = json!(String::from_utf8_lossy(&ver).trim());
        }
        // the task is machine-wide but serves the tune file of the account that set it up
        let mine = crate::settings::tune_path();
        let other = v["tune"].as_str().is_some_and(|t| !t.eq_ignore_ascii_case(&mine.to_string_lossy()));
        v["nv_other"] = json!(other);
        v
    }

    /// Runs this cinder.exe with `args` through Windows' permission prompt and waits for it. Err: its exit code, or
    /// ERROR_CANCELLED when the user said no.
    pub(crate) fn run_elevated(args: &str) -> Result<(), u32> {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
        use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
        use windows_sys::Win32::UI::Shell::*;
        let exe = std::env::current_exe().map_err(|_| 2u32)?;
        let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(args));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            lpVerb: verb.as_ptr(),
            lpFile: file.as_ptr(),
            lpParameters: params.as_ptr(),
            nShow: 0, // SW_HIDE; it has no window anyway
            ..Default::default()
        };
        // SAFETY: the strings outlive the call; the process handle is ours to close
        unsafe {
            CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as _); // ShellExecuteEx wants COM
            if ShellExecuteExW(&mut info) == 0 {
                return Err(GetLastError());
            }
            if info.hProcess.is_null() {
                return Err(2);
            }
            WaitForSingleObject(info.hProcess, INFINITE);
            let mut code = 1u32;
            GetExitCodeProcess(info.hProcess, &mut code);
            CloseHandle(info.hProcess);
            if code == 0 { Ok(()) } else { Err(code) }
        }
    }

    const CANCELED: u32 = windows_sys::Win32::Foundation::ERROR_CANCELLED;

    /// Set up (or update, or restart) the background task. Windows asks for permission.
    pub fn set_up() -> Result<(), String> {
        let tune = crate::settings::tune_path().to_string_lossy().into_owned();
        if !tune_arg_ok(&tune) {
            return Err("NVIDIA tuning can't be set up for a settings folder in this place.".into());
        }
        run_elevated(&format!("--nvidia-setup \"{tune}\"")).map_err(|code| match code {
            CANCELED => "Windows didn't get permission, so NVIDIA tuning isn't set up.".into(),
            12 => "Couldn't copy Cinder into Program Files, so NVIDIA tuning isn't set up.".into(),
            13 => "Windows' Task Scheduler refused NVIDIA tuning's background task.".into(),
            14 => "NVIDIA tuning is set up but its background task didn't start. Sign out and back in to start it.".into(),
            c => format!("Setting up NVIDIA tuning stopped (code {c})."),
        })
    }

    /// Remove the background task, if it's there. Windows asks for permission.
    pub fn remove() -> Result<(), String> {
        if !dir().is_some_and(|d| d.join("cinder.exe").exists()) {
            return Ok(());
        }
        run_elevated("--nvidia-remove").map_err(|code| match code {
            CANCELED => "Windows didn't get permission, so NVIDIA tuning's background task is still installed. It no longer changes the card.".into(),
            c => format!("Couldn't remove NVIDIA tuning's background task (code {c})."),
        })
    }

    /// Apply: rewrite tune.json (the task applies the full tune when the file changes, which also ends a hold), then
    /// wait for the task to say it's done.
    pub fn apply_saved() -> Restart {
        let path = crate::settings::tune_path();
        let Ok(bytes) = fs::read(&path) else { return Restart::Failed("there's no saved tune yet".into()) };
        let since = now_ms();
        if let Err(e) = crate::settings::save_atomic(&path, &bytes) {
            return Restart::Failed(e.to_string());
        }
        for _ in 0..24 {
            std::thread::sleep(Duration::from_millis(250));
            if status()["applied_ms"].as_u64().is_some_and(|t| t >= since) {
                return Restart::Ok;
            }
        }
        Restart::Failed(match setup_state(&status(), tune::unix_now()) {
            Setup::Missing | Setup::Outdated(_) => "NVIDIA tuning isn't set up: turn it on in Settings, under Experimental Features, then set it up on the Tuning page".into(),
            Setup::OtherAccount => "NVIDIA tuning is set up for another Windows account: the Tuning page has the button".into(),
            _ => "NVIDIA tuning's background task didn't answer. Restarting the PC starts it again".into(),
        })
    }

    /// The elevated modes: `--nvidia-setup <tune.json>` and `--nvidia-remove` (started through Windows' permission
    /// prompt) and `--nvidia-daemon <tune.json>` (the scheduled task). And `--nvidia-mine`, which the uninstaller asks
    /// first, as the user (whoever gives permission may be another account): 0 unless the task is for another Windows
    /// account's tune. None for any other start.
    pub fn run_mode(args: &[String]) -> Option<i32> {
        let tune = args.get(1).map(String::as_str).filter(|a| args.len() == 2 && tune_arg_ok(a));
        Some(match (args.first()?.as_str(), tune) {
            ("--nvidia-setup", Some(t)) => setup(t),
            ("--nvidia-daemon", Some(t)) => daemon(Path::new(t)),
            ("--nvidia-remove", _) => remove_now(),
            ("--nvidia-mine", _) => i32::from(status()["nv_other"] == true),
            ("--nvidia-setup" | "--nvidia-daemon", None) => 10,
            _ => return None,
        })
    }

    fn schtasks(args: &[&str]) -> bool {
        crate::sys::quiet(r"System32\schtasks.exe").args(args).status().is_ok_and(|s| s.success())
    }

    /// Tries `f` for up to 5 s: an exe that was just stopped can stay locked for a moment.
    pub(crate) fn retry(mut f: impl FnMut() -> bool) -> bool {
        (0..20).any(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_millis(250));
            }
            f()
        })
    }

    /// Elevated: copy this exe into the admin-only folder and register and start the task.
    fn setup(tune: &str) -> i32 {
        let Some(dir) = dir() else { return 11 };
        let (exe, xml) = (dir.join("cinder.exe"), dir.join("task.xml"));
        let Ok(me) = std::env::current_exe() else { return 12 };
        // stop an older copy so its file can be replaced; again on each try, as its every-minute start may bring it back
        let replace = || {
            let _ = schtasks(&["/End", "/TN", TASK]);
            fs::copy(&me, &exe).is_ok()
        };
        if fs::create_dir_all(&dir).is_err() || !retry(replace) {
            return 12;
        }
        let _ = fs::write(dir.join("version.txt"), env!("CARGO_PKG_VERSION"));
        // UTF-16 with a byte order mark: what schtasks reads reliably
        let text: Vec<u8> = [0xFF, 0xFE].into_iter().chain(task_xml(&exe.to_string_lossy(), tune).encode_utf16().flat_map(u16::to_le_bytes)).collect();
        let made = fs::write(&xml, text).is_ok() && schtasks(&["/Create", "/TN", TASK, "/XML", &xml.to_string_lossy(), "/F"]);
        let _ = fs::remove_file(&xml);
        match (made, made && schtasks(&["/Run", "/TN", TASK])) {
            (false, _) => 13,
            (true, false) => 14,
            _ => 0,
        }
    }

    /// Whether the tune may have crashed the PC since it was last applied, by the notes in the task's folder.
    fn crashed(dir: &Path) -> bool {
        use crate::sys::adlx::{crashed_since, noted_start, shutdown_time};
        let boot = tune::unix_now().saturating_sub(crate::sys::uptime_s());
        noted_start(&dir.join("applied"), &dir.join("held"), boot, shutdown_time(), crashed_since) == tune::Start::Safe
    }

    /// Deletes the task's folder. With `hold` its note about that stays in it: the saved tune outlasts the task, so
    /// setting NVIDIA tuning up again must still hold the clock offsets back.
    pub(super) fn clear(dir: &Path, hold: bool) -> std::io::Result<()> {
        if !hold {
            return fs::remove_dir_all(dir);
        }
        tune::write_synced(&dir.join("held"), &tune::unix_now().to_string())?;
        for file in fs::read_dir(dir)? {
            let file = file?;
            if file.file_name() != "held" {
                fs::remove_file(file.path())?;
            }
        }
        Ok(())
    }

    /// Elevated: stop and delete the task, set the cards back to stock (nothing is left to undo a tune), delete the folder.
    fn remove_now() -> i32 {
        let _ = schtasks(&["/End", "/TN", TASK]);
        let _ = schtasks(&["/Delete", "/TN", TASK, "/F"]);
        // it was stopped, maybe mid-curve: every NVIDIA card runs its own fans again
        if let Some(nv) = Nvml::load() {
            for (d, ..) in nv.devices() {
                let _ = tune::nv_apply(&nv, d, &tune::Cfg::new()); // no keys: stock power limit, zero offsets
                tune::nv_release_fans(&nv, d);
            }
        }
        let Some(dir) = dir() else { return 0 };
        let hold = crashed(&dir);
        let gone = retry(|| !dir.exists() || clear(&dir, hold).is_ok());
        if let Some(parent) = dir.parent() {
            let _ = fs::remove_dir(parent); // only if it's empty
        }
        if gone { 0 } else { 14 }
    }

    type Curve = (Device, Vec<[i64; 2]>, NvState);

    /// The task (SYSTEM, no window): applies the NVIDIA part of `tune` at start and whenever the file changes, and
    /// runs the fan curve once a second. After an unclean shutdown the clock offsets stay at stock until the user
    /// applies again (like AMD on Windows and the Linux helper).
    fn daemon(path: &Path) -> i32 {
        use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let name = wide(r"Global\io.github.cinder_app.Cinder.NvidiaTuning");
        // SAFETY: plain call; the mutex stays open for the life of the process
        let taken = unsafe { CreateMutexW(null(), 0, name.as_ptr()).is_null() || GetLastError() == ERROR_ALREADY_EXISTS };
        // any program can take the name: only the status file, which takes an administrator to write, says a copy runs
        if taken && alive(&status(), tune::unix_now()) {
            return 0;
        }
        let Some(dir) = dir() else { return 11 };
        let write = |errors: &[String], held: bool, applied_ms: u64| {
            let errors: Vec<String> = errors.iter().map(|e| format!("NVIDIA: {e}")).collect();
            let v = json!({ "at": tune::unix_now(), "applied_ms": applied_ms, "errors": errors, "safe_start": held, "tune": path.to_string_lossy() });
            // (not `save_atomic`, which waits for the disk: that would hold up the fan curve, and this is out of date in a
            // minute anyway)
            let tmp = dir.join("status.tmp");
            let _ = fs::write(&tmp, v.to_string()).and_then(|()| fs::rename(&tmp, dir.join("status.json")));
        };
        // the driver may still be starting at sign-in
        let Some(nv) = (0..30).find_map(|i| {
            if i > 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            Nvml::load()
        }) else {
            write(&["the driver's library (nvml.dll) didn't load or didn't start".into()], false, 0);
            return 1;
        };
        // an older copy may have been stopped mid-curve, for a card this tune doesn't name
        for (d, ..) in nv.devices() {
            tune::nv_release_fans(&nv, d);
        }
        // Leave (the task restarted in the boot it last applied in) applies in full too: only what differs is set
        let mut held = crashed(&dir);
        let (mut seen, mut curve, mut pct, mut errors, mut applied_ms) = (None, None::<Curve>, None, Vec::new(), 0);
        let (mut tick, mut last_ms, mut retries, mut fan_fails) = (0u64, now_ms(), 0, 0u32);
        loop {
            // the clock jumped: the PC slept, or was shut down with Fast Startup, which keeps this task. The driver may
            // have dropped the tune, and the crash check needs a time after that shutdown, so apply again.
            let woke = now_ms().abs_diff(last_ms) > 5_000;
            if woke || retries > 0 || tick.is_multiple_of(2) {
                let mtime = fs::metadata(path).and_then(|m| m.modified()).ok();
                if tick == 0 || woke || retries > 0 || mtime != seen {
                    // a driver that's still starting (after sleep, say) gets half a minute to show the card
                    retries = if tick == 0 || woke || mtime != seen { 30 } else { retries - 1 };
                    // a change after the start is the user's Apply (or the switch going off), which ends a hold
                    held &= tick == 0 || mtime == seen;
                    seen = mtime;
                    (pct, fan_fails) = (None, 0);
                    let ready;
                    (errors, ready) = apply(&nv, path, &dir, &mut held, &mut curve);
                    if ready {
                        retries = 0;
                    }
                    applied_ms = now_ms();
                    write(&errors, held, applied_ms);
                    // still no card: after a driver update this copy of NVML never sees it again, so the task's
                    // every-minute trigger starts a fresh process
                    if !ready && retries == 0 && nv.devices().is_empty() {
                        return 1;
                    }
                }
            }
            if let Some((d, pts, st)) = &curve {
                match tune::nv_fan_step(&nv, *d, pts, st, pct) {
                    Ok(p) => {
                        pct = p;
                        if std::mem::take(&mut fan_fails) > 0 {
                            errors.retain(|e| !e.ends_with("trying again"));
                            write(&errors, held, applied_ms);
                        }
                    }
                    Err(e) => {
                        // the fans must not stay at the last speed: back to the card, and the curve tries again
                        let back = nv.auto_fans(*d, st.fans);
                        (pct, fan_fails) = (None, fan_fails + 1);
                        let line = tune::nv_fan_fail_text(&e, back);
                        if !errors.contains(&line) {
                            errors.retain(|e| !e.ends_with("trying again"));
                            errors.push(line);
                            write(&errors, held, applied_ms);
                        }
                        match tune::nv_fan_fail(fan_fails, back) {
                            tune::FanFail::Retry => {}
                            tune::FanFail::Stop => {
                                errors.retain(|e| !e.ends_with("trying again"));
                                errors.push(format!("{e}; the fan curve is off and the card runs its own fans"));
                                curve = None;
                                write(&errors, held, applied_ms);
                            }
                            // NVML is gone for this process: the task's every-minute trigger starts a fresh one,
                            // which hands the fans back or takes them again
                            tune::FanFail::Dead => return 1,
                        }
                    }
                }
            }
            if tick % 60 == 59 {
                write(&errors, held, applied_ms);
            }
            tick += 1;
            last_ms = now_ms();
            std::thread::sleep(Duration::from_secs(1));
        }
    }

    /// Applies the NVIDIA settings in the tune file (only with its switch on). Returns the problems, and
    /// false when the card isn't answering, which may pass.
    fn apply(nv: &Nvml, path: &Path, dir: &Path, held: &mut bool, curve: &mut Option<Curve>) -> (Vec<String>, bool) {
        let cfg = tune::load_config(path, None);
        let pci = cfg.as_ref().ok().filter(|c| tune::nv_on(c)).and_then(|c| Some(c.get("nv_pci")?.as_str()?.to_string()));
        let dev = pci.as_deref().and_then(|p| nv.by_pci(p));
        // the fans go back to the card unless a curve takes over below (also after an older copy was stopped mid-curve)
        for d in curve.take().map(|c| c.0).into_iter().chain(dev) {
            tune::nv_release_fans(nv, d);
        }
        let mut cfg = match cfg {
            Ok(c) if tune::nv_on(&c) => c,
            Ok(_) => return (Vec::new(), true), // opt-in: without the switch nothing changes
            Err(e) => return (vec![format!("{e}; nothing changed")], true),
        };
        let Some(d) = dev else { return (vec![format!("no card at {}", pci.unwrap_or_default().chars().take(16).collect::<String>())], false) };
        if !tune::nv_same_card(&cfg, &nv.pci_ids(d).unwrap_or_default()) {
            return (vec![tune::NV_OTHER_CARD.into()], true);
        }
        let st = tune::nv_state(nv, d, "");
        if st.power_range.is_none() && st.core_range.is_none() && st.fan_range.is_none() {
            return (vec!["the card's driver doesn't offer any controls".into()], false);
        }
        let (held_file, applied) = (dir.join("held"), dir.join("applied"));
        if *held && tune::RISKY.iter().any(|k| cfg.contains_key(*k)) {
            let _ = fs::write(&held_file, tune::unix_now().to_string());
            cfg.retain(|k, _| !tune::RISKY.contains(&k.as_str()));
        } else {
            *held = false;
            let _ = fs::remove_file(&held_file);
            // when the full tune went on, for the next start's crash check
            let _ = if tune::NV_KEYS.iter().any(|k| cfg.contains_key(*k)) { tune::write_synced(&applied, &tune::unix_now().to_string()) } else { fs::remove_file(&applied) };
        }
        let mut errs = tune::nv_apply(nv, d, &cfg);
        *curve = tune::nv_fan_curve(&cfg, &st, &mut errs).map(|c| (d, c, st));
        (errs, true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_definition() {
        let xml = task_xml(r"C:\Program Files\Cinder\NVIDIA\cinder.exe", r"C:\Users\A&B <x>\AppData\Roaming\Cinder\tune.json");
        assert!(xml.contains(r#"<Arguments>--nvidia-daemon "C:\Users\A&amp;B &lt;x&gt;\AppData\Roaming\Cinder\tune.json"</Arguments>"#), "{xml}");
        assert!(xml.contains(r"<Command>C:\Program Files\Cinder\NVIDIA\cinder.exe</Command>"));
        // SYSTEM, never stopped after a time limit or on battery, restarted if it dies
        for want in ["<UserId>S-1-5-18</UserId>", "<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>", "<StopIfGoingOnBatteries>false", "<Interval>PT1M</Interval>", "<MultipleInstancesPolicy>IgnoreNew"] {
            assert!(xml.contains(want), "{want}");
        }
    }

    #[test]
    fn tune_paths_the_task_accepts() {
        assert!(tune_arg_ok(r"C:\Users\A&B\AppData\Roaming\Cinder\tune.json"));
        assert!(tune_arg_ok(r"D:\Profiles\Jo Smith\Cinder\tune.json"));
        for bad in [
            r"Cinder\tune.json",
            r"\\server\share\tune.json",
            r"C:\Users\x\settings.json",
            r#"C:\Users\x" --other "\tune.json"#,
            r"C:\Users\%USERNAME%\tune.json",
            r"C:\Users\x\..\..\Windows\tune.json",
            "C:\\Users\\x\n\\tune.json",
            r"C:/Users/x/tune.json",
            "",
        ] {
            assert!(!tune_arg_ok(bad), "{bad}");
        }
    }

    #[test]
    fn setup_states() {
        let me = env!("CARGO_PKG_VERSION");
        assert_eq!(setup_state(&json!({}), 1000), Setup::Missing);
        assert_eq!(setup_state(&json!({"nv_setup": "3.0.0-beta.1", "at": 1000}), 1000), Setup::Outdated("3.0.0-beta.1".into()));
        assert_eq!(setup_state(&json!({"nv_setup": me}), 1000), Setup::Stopped);
        assert_eq!(setup_state(&json!({"nv_setup": me, "at": 990}), 1000), Setup::Running);
        assert_eq!(setup_state(&json!({"nv_setup": me, "at": 990, "nv_other": true}), 1000), Setup::OtherAccount);
        // another account's task from an older version: setting it up here moves it, so that comes first
        assert_eq!(setup_state(&json!({"nv_setup": "0.19.2", "at": 990, "nv_other": true}), 1000), Setup::OtherAccount);
        // it writes its status once a minute
        assert_eq!(setup_state(&json!({"nv_setup": me, "at": 930}), 1000), Setup::Running);
        assert_eq!(setup_state(&json!({"nv_setup": me, "at": 900}), 1000), Setup::Stopped); // stale status
        // a name taken by some other program doesn't stop the task: no copy of it has written its status lately
        assert!(alive(&json!({"at": 930}), 1000) && !alive(&json!({"at": 900}), 1000) && !alive(&json!({}), 1000));
    }

    #[cfg(windows)]
    #[test]
    fn a_task_set_up_again_still_holds_back_a_tune_that_crashed_the_pc() {
        use crate::sys::adlx::noted_start;
        use crate::tune::Start;
        let dir = crate::tune::TestDir::new("nvtask-clear");
        let fill = || {
            std::fs::create_dir_all(&*dir).unwrap();
            for file in ["cinder.exe", "version.txt", "status.json"] {
                std::fs::write(dir.join(file), "x").unwrap();
            }
            std::fs::write(dir.join("applied"), "1000").unwrap();
        };
        // the PC was last shut down before the tune went on, and has started since: it crashed
        let start = |shutdown| noted_start(&dir.join("applied"), &dir.join("held"), 2_000, Some(shutdown), |_| false);
        fill();
        assert_eq!(start(900), Start::Safe);
        clear(&dir, true).unwrap();
        let left: Vec<_> = std::fs::read_dir(&*dir).unwrap().map(|f| f.unwrap().file_name()).collect();
        assert_eq!(left, ["held"]);
        assert_eq!(start(2_500), Start::Safe, "whatever happened between the removal and the new setup");
        // removing it again keeps the note, and without a crash nothing stays
        clear(&dir, true).unwrap();
        assert!(dir.join("held").exists());
        fill();
        clear(&dir, false).unwrap();
        assert!(!dir.exists());
    }

    #[test]
    fn merged_status() {
        let amd = json!({"errors": ["power_w refused"], "safe_start": false});
        let nv = json!({"errors": ["NVIDIA: no card at 0000:01:00.0"], "safe_start": true, "at": 5, "nv_setup": "x"});
        let m = merge(Some(amd.clone()), Some(nv.clone())).unwrap();
        assert_eq!(m["errors"], json!(["power_w refused", "NVIDIA: no card at 0000:01:00.0"]));
        assert_eq!((m["safe_start"].clone(), m["at"].clone(), m["nv_setup"].clone()), (json!(true), json!(5), json!("x")));
        assert_eq!(merge(Some(amd.clone()), None), Some(amd));
        assert_eq!(merge(None, Some(nv.clone())), Some(nv));
        assert_eq!(merge(None, None), None);
    }
}
