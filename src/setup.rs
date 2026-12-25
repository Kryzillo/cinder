//! Linux only: installing Cinder for the user (`--install`), the one-time privileged setup of the root helper (one
//! pkexec password prompt), re-applying the tune, and uninstalling. Windows installs with its own setup program.

#[cfg(target_os = "linux")]
pub use linux::*;

/// How Setup turned on GPU overdrive ("grub", "grubby ARG", "manual ARG"…), so uninstalling can undo it (Linux).
pub const BOOT_OPTION: &str = "/var/lib/cinder/boot-option";

/// Whether the root helper ships next to the app (Linux builds; not Windows).
pub fn bundled_helper_present() -> bool {
    #[cfg(target_os = "linux")]
    return linux::bundled_helper().is_some();
    #[cfg(not(target_os = "linux"))]
    false
}

pub enum Restart {
    Ok,
    NeedsSetup,
    Failed(String),
}

#[cfg(not(target_os = "linux"))]
mod other {
    use super::Restart;
    use std::path::PathBuf;
    const NO: &str = "Only used on Linux";
    pub fn needed() -> bool {
        false
    }
    pub fn offer_install() -> bool {
        false
    }
    pub fn run(_applying: bool) -> Result<(), String> {
        Err(NO.into())
    }
    /// Windows has no service: the AMD tune and the processor's power-plan settings are applied right here, the
    /// NVIDIA tune by its own task.
    pub fn restart_service() -> Restart {
        #[cfg(windows)]
        return apply_windows();
        #[cfg(not(windows))]
        Restart::Failed(NO.into())
    }
    #[cfg(windows)]
    fn apply_windows() -> Restart {
        use std::sync::atomic::Ordering::Relaxed;
        let nv = crate::app::WIN_NVIDIA.load(Relaxed).then(crate::nvtask::apply_saved);
        let amd = crate::app::WIN_TUNING.load(Relaxed).then(crate::sys::adlx::apply_saved);
        // a PC with one kind of card: the other switch's "nothing to tune" isn't news
        let graphics = match (nv, amd) {
            (Some(Restart::Failed(_)), Some(Restart::Ok)) if !crate::tune::load_config(&crate::settings::tune_path(), None).is_ok_and(|c| crate::tune::nv_on(&c)) => Restart::Ok,
            (Some(r), _) | (None, Some(r)) => r,
            (None, None) => Restart::Ok, // graphics tuning is off in Settings: only the processor's settings apply
        };
        // the processor's settings go on the power plan either way; the first problem is the one shown
        match (graphics, crate::powerplan::apply_saved()) {
            (Restart::Ok, Err(e)) => Restart::Failed(e),
            (r, _) => r,
        }
    }
    pub fn install() -> Result<PathBuf, String> {
        Err("On Windows, install Cinder with its setup program".into())
    }
    pub fn uninstall() -> Result<(), String> {
        Err("On Windows, uninstall Cinder from Settings > Apps".into())
    }
}
#[cfg(not(target_os = "linux"))]
pub use other::*;

#[cfg(target_os = "linux")]
mod linux {
    use super::{BOOT_OPTION, Restart};
    use crate::settings::{self, APP_ID};
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};

    pub const HELPER_DST: &str = "/etc/cinder/cinder-helper";
    const UNIT_PATH: &str = "/etc/systemd/system/cinder.service";
    const RULE_PATH: &str = "/etc/polkit-1/rules.d/49-cinder.rules";

    /// Runs as root via pkexec. The helper binary arrives on stdin, so root never opens a path the user can change;
    /// $1 = its size in bytes, $2 = polkit rule, $3 = unit, $4 = 1 if there's an AMD graphics card to tune, $5 = 1 when it
    /// stands in for Apply (the password-free restart was refused). Also replaces HW Stats (Cinder's old name): its service,
    /// files and boot option, keeping the CPU's stock values it recorded.
    const SETUP: &str = r#"set -e
umask 022
if [ ! -d /run/systemd/system ]; then
    echo "Cinder's background service needs systemd, which this system doesn't use, so nothing was changed" >&2
    exit 3
fi
install -d -m 755 /etc/cinder /var/lib/cinder
rm -f /etc/cinder/cinder-helper.new
cat > /etc/cinder/cinder-helper.new
if [ "$(stat -c %s /etc/cinder/cinder-helper.new)" != "$1" ]; then
    rm -f /etc/cinder/cinder-helper.new
    echo "The helper didn't arrive intact, so nothing was changed" >&2
    exit 1
fi
chown root:root /etc/cinder/cinder-helper.new
chmod 755 /etc/cinder/cinder-helper.new
mv -f /etc/cinder/cinder-helper.new /etc/cinder/cinder-helper
# SELinux (Fedora, Bazzite) won't let a service run a file labelled as config
# shortcut: chcon is undone by a full relabel; use semanage fcontext if that bites
if [ -e /sys/fs/selinux/enforce ] && command -v chcon >/dev/null; then chcon -t bin_t /etc/cinder/cinder-helper || true; fi
# polkit before 0.106 (Ubuntu 22.04 and its relatives) has no JavaScript rules: Apply then asks for a password
if [ -d /etc/polkit-1/rules.d ]; then
    printf '%s\n' "$2" > /etc/polkit-1/rules.d/49-cinder.rules
    chmod 644 /etc/polkit-1/rules.d/49-cinder.rules
fi
printf '%s\n' "$3" > /etc/systemd/system/cinder.service
chmod 644 /etc/systemd/system/cinder.service
# the motherboard fan controller's driver: load it now, and at every boot if it found a chip
modprobe nct6775 2>/dev/null || true
if grep -qs '^nct67' /sys/class/hwmon/hwmon*/name; then
    install -d -m 755 /etc/modules-load.d
    printf 'nct6775\n' > /etc/modules-load.d/cinder-nct6775.conf
    chmod 644 /etc/modules-load.d/cinder-nct6775.conf
fi
# core voltage and limit reasons are read (never written) through the kernel's msr driver, on Intel processors
if grep -qs GenuineIntel /proc/cpuinfo && modprobe msr 2>/dev/null; then
    install -d -m 755 /etc/modules-load.d
    printf 'msr\n' > /etc/modules-load.d/cinder-msr.conf
    chmod 644 /etc/modules-load.d/cinder-msr.conf
fi
# HW Stats: stop its service (which puts the fans back), keep its CPU stock values, remove its files
systemctl disable --now gpu-fan.service gpu-fanlink.service 2>/dev/null || true
if [ -f /var/lib/hwstats/cpu-stock.json ] && [ ! -f /var/lib/cinder/cpu-stock.json ]; then
    cp /var/lib/hwstats/cpu-stock.json /var/lib/cinder/cpu-stock.json
fi
rm -f /etc/gpu-tune/hwstats-helper /etc/gpu-tune/apply.py /var/lib/hwstats/cpu-stock.json /var/lib/hwstats/running /var/lib/hwstats/fan-modes
rmdir /etc/gpu-tune /var/lib/hwstats 2>/dev/null || true
rm -f /etc/systemd/system/gpu-fan.service /etc/systemd/system/gpu-fanlink.service /etc/polkit-1/rules.d/49-hwstats-gpu-fan.rules \
    /etc/modules-load.d/hwstats-nct6775.conf /etc/atomic-update.conf.d/hwstats.conf /etc/udev/rules.d/90-hwstats-rapl.rules
chmod 0400 /sys/class/powercap/*/energy_uj 2>/dev/null || true
systemctl daemon-reload
systemctl enable cinder.service
# clocks and voltage held back after a crash stay so until the user applies the tune (see tune::hold_at_start)
if [ "$5" != 1 ] && [ -f /var/lib/cinder/held ]; then echo setup > /var/lib/cinder/held; fi
systemctl restart cinder.service
# GPU tuning needs amdgpu's overdrive bit (0x4000), which only a kernel boot option sets
if [ -f /etc/default/grub.d/hwstats-overdrive.cfg ]; then
    cp /etc/default/grub.d/hwstats-overdrive.cfg /etc/default/grub.d/cinder-overdrive.cfg
    chmod 644 /etc/default/grub.d/cinder-overdrive.cfg
    rm -f /etc/default/grub.d/hwstats-overdrive.cfg
    update-grub >/dev/null 2>&1 || true
    echo grub > /var/lib/cinder/boot-option
elif [ "$4" = 1 ] && [ -d /sys/module/amdgpu ] && [ ! -f /var/lib/cinder/boot-option ]; then
    cur=$(cat /sys/module/amdgpu/parameters/ppfeaturemask 2>/dev/null || echo 0)
    if [ $(( cur & 0x4000 )) -eq 0 ]; then
        arg="amdgpu.ppfeaturemask=$(printf '0x%x' $(( cur | 0x4000 )))"
        cfg=/etc/default/grub.d/cinder-overdrive.cfg
        # optional: if no method works, the Tuning page explains how to add it by hand
        how=manual
        if command -v update-grub >/dev/null; then
            install -d -m 755 /etc/default/grub.d
            printf 'GRUB_CMDLINE_LINUX_DEFAULT="$GRUB_CMDLINE_LINUX_DEFAULT %s"\n' "$arg" > $cfg
            chmod 644 $cfg
            if update-grub >/dev/null 2>&1; then how=grub; else rm -f $cfg; fi
        elif command -v rpm-ostree >/dev/null; then
            rpm-ostree kargs --append-if-missing="$arg" >/dev/null 2>&1 && how=rpm-ostree
        elif command -v grubby >/dev/null; then
            grubby --update-kernel=ALL --args="$arg" >/dev/null 2>&1 && how=grubby
        elif command -v kernelstub >/dev/null; then
            kernelstub -a "$arg" >/dev/null 2>&1 && how=kernelstub
        fi
        # shortcut: Arch has no update-grub, and a grub.cfg there may be left over from before systemd-boot, so it's manual
        echo "$how $arg" > /var/lib/cinder/boot-option
    fi
fi
# SteamOS updates wipe /etc edits not on a keep list (the service file is kept by default)
if grep -qs '^ID=steamos' /etc/os-release; then
    install -d -m 755 /etc/atomic-update.conf.d
    printf '%s\n' /etc/cinder/cinder-helper /etc/polkit-1/rules.d/49-cinder.rules \
        /etc/modules-load.d/cinder-nct6775.conf /etc/modules-load.d/cinder-msr.conf /etc/default/grub.d/cinder-overdrive.cfg > /etc/atomic-update.conf.d/cinder.conf
    chmod 644 /etc/atomic-update.conf.d/cinder.conf
fi"#;

    /// Runs as root via pkexec: stops the service (which hands the fans back) and removes everything Setup added.
    const UNINSTALL: &str = r#"systemctl disable --now cinder.service 2>/dev/null
rm -f /etc/systemd/system/cinder.service /etc/polkit-1/rules.d/49-cinder.rules /etc/modules-load.d/cinder-nct6775.conf \
    /etc/modules-load.d/cinder-msr.conf /etc/atomic-update.conf.d/cinder.conf /etc/cinder/cinder-helper
rmdir /etc/cinder 2>/dev/null
set -- $(cat /var/lib/cinder/boot-option 2>/dev/null)
case "$1" in
    grub) rm -f /etc/default/grub.d/cinder-overdrive.cfg; update-grub >/dev/null 2>&1 ;;
    rpm-ostree) rpm-ostree kargs --delete-if-present="$2" >/dev/null ;;
    grubby) grubby --update-kernel=ALL --remove-args="$2" ;;
    kernelstub) kernelstub -d "$2" ;;
esac
rm -rf /var/lib/cinder
systemctl daemon-reload
exit 0"#;

    pub fn bundled_helper() -> Option<PathBuf> {
        let p = std::env::current_exe().ok()?.parent()?.join("cinder-helper");
        p.exists().then_some(p)
    }

    /// The login name, if it's safe to embed in the polkit rule's JavaScript.
    fn user() -> Option<String> {
        // SAFETY: getpwuid returns a pointer into static storage or null
        let pw = unsafe { libc::getpwuid(libc::getuid()) };
        if pw.is_null() {
            return None;
        }
        let name = unsafe { std::ffi::CStr::from_ptr((*pw).pw_name) }.to_str().ok()?.to_string();
        let mut b = name.bytes();
        let ok = b.next().is_some_and(|c| c.is_ascii_lowercase() || c == b'_') && b.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-');
        ok.then_some(name)
    }

    /// True if `p` can sit inside the unit's quoted ExecStart= as-is (no quotes, %-specifiers, $ or line breaks).
    fn unit_safe(p: &Path) -> bool {
        p.to_str().is_some_and(|s| s.bytes().all(|c| c.is_ascii_alphanumeric() || b"._/-".contains(&c)))
    }

    /// shortcut: no CapabilityBoundingSet/SystemCallFilter/ProtectClock yet; amdgpu, RAPL and hwmon writes need
    /// testing under them on real hardware first (ProtectKernelTunables would make /sys read-only, so never that)
    pub fn unit_text() -> String {
        let (cfg, uid) = (settings::tune_path(), crate::tune::my_uid());
        format!(
            "[Unit]\nDescription=Cinder tuning and fan control\nAfter=multi-user.target\n\n[Service]\nType=notify\n\
             ExecStart={HELPER_DST} daemon \"{}\" {uid}\nExecStopPost={HELPER_DST} release-fans\nRestart=on-failure\nRestartSec=5\nWatchdogSec=10\nRuntimeDirectory=cinder\nRuntimeDirectoryMode=0755\n\
             StateDirectory=cinder\nNoNewPrivileges=yes\nProtectSystem=strict\nProtectHome=read-only\nPrivateTmp=yes\nPrivateNetwork=yes\nRestrictAddressFamilies=AF_UNIX\n\
             LockPersonality=yes\nMemoryDenyWriteExecute=yes\nRestrictRealtime=yes\nSystemCallArchitectures=native\n\
             ProtectKernelModules=yes\nProtectKernelLogs=yes\nProtectHostname=yes\nProtectControlGroups=yes\nRestrictNamespaces=yes\nRestrictSUIDSGID=yes\n\n[Install]\nWantedBy=multi-user.target",
            cfg.display()
        )
    }

    /// Lets the desktop user restart cinder.service (re-apply the tune) without a password, from their own local,
    /// active session only, and nothing else.
    fn rule_text() -> String {
        format!(
            "polkit.addRule(function(action, subject) {{\n    if (action.id == \"org.freedesktop.systemd1.manage-units\" && action.lookup(\"unit\") == \"cinder.service\" &&\n        action.lookup(\"verb\") == \"restart\" && subject.user == \"{}\" && subject.local && subject.active) {{\n        return polkit.Result.YES;\n    }}\n}});",
            user().unwrap_or_default()
        )
    }

    /// True when the root helper isn't running this app's version, or its service or rule is missing or out of date.
    pub fn needed() -> bool {
        if bundled_helper().is_none() {
            return false;
        }
        let status = fs::read(crate::tune::STATUS_FILE).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        status.and_then(|s| s["src"].as_u64()) != Some(crate::tune::HELPER_SRC)
            // integrated graphics have nothing to tune, so Setup adds no boot option for them
            || (crate::tune::overdrive_off() && crate::sys::amd_graphics_card() && !Path::new(BOOT_OPTION).exists())
            || fs::read_to_string(UNIT_PATH).map_or(true, |u| u.trim() != unit_text().trim())
            // SteamOS keeps the rules folder root-only; polkit before 0.106 has no rules folder at all (Setup skips the rule)
            || (fs::metadata("/etc/polkit-1/rules.d").is_ok()
                && fs::read_to_string(RULE_PATH).map_or_else(|e| e.kind() != std::io::ErrorKind::PermissionDenied, |r| r.trim() != rule_text().trim()))
    }

    /// The helper's bytes, read only if it's a regular file (not a link) that nobody but this user can change, in a
    /// folder nobody else can change. These exact bytes are what root installs.
    fn read_owned(p: &Path) -> Result<Vec<u8>, String> {
        let uid = crate::tune::my_uid();
        let mine = |m: &fs::Metadata| m.uid() == uid && m.mode() & 0o022 == 0;
        let bad = || format!("{} must be a file only you can change, in a folder only you can change", p.display());
        let dir = p.parent().and_then(|d| fs::metadata(d).ok()).ok_or_else(bad)?;
        let mut f = fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(p).map_err(|_| bad())?;
        let meta = f.metadata().map_err(|_| bad())?;
        if !meta.is_file() || !mine(&meta) || !mine(&dir) {
            return Err(bad());
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).map_err(|e| format!("Couldn't read the helper: {e}"))?;
        Ok(buf)
    }

    /// Blocking: shows the system password prompt once and installs everything. Run on a worker thread. `applying`:
    /// it stands in for Apply, so it ends a hold on clocks and voltage like Apply does.
    pub fn run(applying: bool) -> Result<(), String> {
        let helper = bundled_helper().ok_or("The helper isn't installed next to the app")?;
        let bytes = read_owned(&helper)?;
        if user().is_none() {
            return Err("Your user name has characters the permission rule can't hold".into());
        }
        if !unit_safe(&settings::tune_path()) {
            return Err("Your home folder's path has characters the service file can't hold".into());
        }
        let amd = if crate::sys::amd_graphics_card() { "1" } else { "0" };
        let args = [bytes.len().to_string(), rule_text(), unit_text(), amd.to_string(), if applying { "1" } else { "0" }.to_string()];
        let out = with_agent("No authentication agent", || pkexec(SETUP, &args, &bytes))?;
        result(&out, "Setup")
    }

    /// Runs `run`, and up to three times more while its error output contains `no_agent` (nothing could show the
    /// password prompt).
    pub fn with_agent(no_agent: &str, mut run: impl FnMut() -> Result<std::process::Output, String>) -> Result<std::process::Output, String> {
        let mut out = run()?;
        for _ in 0..3 {
            if !String::from_utf8_lossy(&out.stderr).contains(no_agent) {
                break;
            }
            // KDE's password prompt stays tied to the previous desktop session after a trip through Game Mode;
            // restarting it re-registers it for this one
            let _ = Command::new("systemctl").args(["--user", "restart", "plasma-polkit-agent.service"]).status();
            std::thread::sleep(std::time::Duration::from_millis(700));
            out = run()?;
        }
        Ok(out)
    }

    fn result(out: &std::process::Output, what: &str) -> Result<(), String> {
        match out.status.code() {
            Some(0) => Ok(()),
            Some(126) => Err(format!("{what} was cancelled")),
            _ => Err(last_line(&out.stderr).unwrap_or_else(|| format!("{what} failed"))),
        }
    }

    fn pkexec(script: &str, args: &[String], stdin: &[u8]) -> Result<std::process::Output, String> {
        let mut child = Command::new("pkexec")
            .args(["/bin/sh", "-c", script, "sh"])
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start pkexec: {e}"))?;
        let mut pipe = child.stdin.take().ok_or("Couldn't talk to pkexec")?;
        // a cancelled prompt closes the pipe early; the exit code says what happened
        std::thread::scope(|s| {
            s.spawn(move || {
                let _ = pipe.write_all(stdin);
            });
            child.wait_with_output().map_err(|e| format!("pkexec failed: {e}"))
        })
    }

    fn last_line(b: &[u8]) -> Option<String> {
        String::from_utf8_lossy(b).lines().rev().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
    }

    /// Blocking: restart cinder.service (allowed without a password by the polkit rule), which re-applies the tune.
    pub fn restart_service() -> Restart {
        match Command::new("systemctl").args(["restart", "--no-ask-password", "cinder.service"]).output() {
            Ok(o) if o.status.success() => Restart::Ok,
            Ok(o) => {
                let err = last_line(&o.stderr).unwrap_or_default();
                if err.to_lowercase().contains("authenticat") || err.contains("not found") {
                    Restart::NeedsSetup
                } else {
                    Restart::Failed(err)
                }
            }
            Err(e) => Restart::Failed(e.to_string()),
        }
    }

    // ---- per-user install ----

    fn data_dir() -> PathBuf {
        // (tests never see the Cinder that's really installed)
        dirs::data_dir().filter(|_| !cfg!(test)).unwrap_or_else(|| settings::home().join(".local/share"))
    }

    pub fn install_dir() -> PathBuf {
        data_dir().join("cinder")
    }

    fn menu_entry() -> PathBuf {
        data_dir().join("applications").join(format!("{APP_ID}.desktop"))
    }

    fn icon_path() -> PathBuf {
        data_dir().join("icons/hicolor/scalable/apps").join(format!("{APP_ID}.svg"))
    }

    /// Running from a download rather than the install folder.
    pub fn offer_install() -> bool {
        let here = std::env::current_exe().ok().and_then(|e| e.parent().and_then(|d| d.canonicalize().ok()));
        here.is_some_and(|h| install_dir().canonicalize().ok() != Some(h))
    }

    fn refresh_menus() {
        let apps = data_dir().join("applications");
        let _ = Command::new("update-desktop-database").arg(&apps).stdout(Stdio::null()).stderr(Stdio::null()).status();
        for cmd in ["kbuildsycoca6", "kbuildsycoca5"] {
            let _ = Command::new(cmd).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        // a running desktop keeps the icon it loaded: GTK rescans a theme whose folder changed, and KDE reloads on the
        // signal its own icon settings send (one per icon size group), so the taskbar shows a new logo without a re-login
        let _ = Command::new("touch").arg("-c").arg(data_dir().join("icons/hicolor")).stdout(Stdio::null()).stderr(Stdio::null()).status();
        for group in 0..6 {
            let _ = Command::new("busctl").args(["--user", "emit", "/KIconLoader", "org.kde.KIconLoader", "iconChanged", "i", &group.to_string()]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }

    /// `cinder --install` and the in-app Install button: copies this program and its helper to
    /// ~/.local/share/cinder, adds the icon, the app menu entry and start at login, and removes HW Stats' copies.
    /// No password: the background service is set up from inside the app.
    pub fn install() -> Result<PathBuf, String> {
        let err = |e: std::io::Error| format!("Couldn't install: {e}");
        let exe = std::env::current_exe().map_err(err)?;
        let dir = install_dir();
        fs::create_dir_all(&dir).map_err(err)?;
        let mode = <fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755);
        // Set up refuses a helper in a folder others can write to; a umask of 002 would make this one group-writable
        fs::set_permissions(&dir, mode.clone()).map_err(err)?;
        let helper = exe.with_file_name("cinder-helper");
        // an update keeps "Open at login" as the user has it; a first install turns it on
        let autostart = !dir.join("cinder").exists() || crate::sys::autostart_enabled();
        // copy then rename, so a running copy keeps working until it restarts; both copies are made before either is
        // put in place, so a full disk can't leave a new app beside an old helper (nor half a copy)
        let mut ready = Vec::new();
        for (from, name) in [(exe.clone(), "cinder"), (helper, "cinder-helper")] {
            let to = dir.join(name);
            if !from.exists() || from.canonicalize().ok() == to.canonicalize().ok() {
                continue;
            }
            let tmp = dir.join(format!("{name}.new"));
            ready.push((tmp.clone(), to));
            if let Err(e) = fs::copy(&from, &tmp).and_then(|_| fs::set_permissions(&tmp, mode.clone())) {
                ready.iter().for_each(|r| _ = fs::remove_file(&r.0));
                return Err(err(e));
            }
        }
        // the programs last: whatever fails before them leaves the version that was there
        let entry = settings::desktop_entry(&dir.join("cinder"));
        let menus = settings::save_atomic(&icon_path(), include_bytes!("../assets/cinder.svg"))
            .and_then(|()| settings::save_atomic(&menu_entry(), entry.as_bytes()));
        if let Err(e) = menus {
            ready.iter().for_each(|r| _ = fs::remove_file(&r.0));
            return Err(err(e));
        }
        for (tmp, to) in ready {
            fs::rename(&tmp, &to).map_err(err)?;
        }
        // an extra: a login folder that can't be written is no reason to do without Cinder, or without an update
        if autostart && let Err(e) = settings::save_atomic(&crate::sys::autostart_path(), entry.as_bytes()) {
            crate::diag::log(&format!("couldn't set Open at login: {e}"));
        }
        // HW Stats, the old name
        let old = data_dir().join("hwstats");
        let apps = data_dir().join("applications/io.github.hwstats.desktop");
        let icon = data_dir().join("icons/hicolor/scalable/apps/io.github.hwstats.svg");
        let auto = crate::sys::autostart_path().with_file_name("io.github.hwstats.desktop");
        for f in [old.join("hwstats"), old.join("hwstats-helper"), apps, icon, auto] {
            let _ = fs::remove_file(f);
        }
        let _ = fs::remove_dir(old);
        refresh_menus();
        crate::diag::log("installed");
        Ok(dir)
    }

    /// `cinder --uninstall` and the Settings button: removes the background service (one password prompt) and
    /// everything `install` added. Settings and logs stay.
    pub fn uninstall() -> Result<(), String> {
        // also after a Setup that stopped halfway: the helper may be there without the unit
        if Path::new(UNIT_PATH).exists() || Path::new("/etc/cinder").exists() || Path::new(BOOT_OPTION).exists() {
            result(&pkexec(UNINSTALL, &[], &[])?, "Uninstall")?;
        }
        let dir = install_dir();
        for f in [dir.join("cinder"), dir.join("cinder-helper"), menu_entry(), icon_path(), crate::sys::autostart_path()] {
            match fs::remove_file(&f) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("Couldn't remove {}: {e}", f.display())),
                _ => {}
            }
        }
        let _ = fs::remove_dir(&dir);
        refresh_menus();
        crate::diag::log("uninstalled");
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn untrusted_text_is_refused() {
            assert!(unit_safe(Path::new("/home/deck/.config/cinder/tune.json")));
            for bad in ["/home/a b/x", "/home/%h/x", "/home/x\"y", "/home/x\nExecStartPre=/bin/sh", "/home/$USER/x"] {
                assert!(!unit_safe(Path::new(bad)), "{bad:?}");
            }
        }

        #[test]
        fn root_scripts_parse() {
            for script in [SETUP, UNINSTALL] {
                assert!(Command::new("sh").args(["-n", "-c", script]).status().unwrap().success());
            }
        }

        #[test]
        fn overdrive_mask_keeps_other_bits() {
            let out = Command::new("sh").args(["-c", "cur=0xfff7bfff; printf '0x%x %d' $(( cur | 0x4000 )) $(( cur & 0x4000 ))"]).output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), "0xfff7ffff 0");
        }

        #[test]
        fn helper_must_be_private() {
            use std::os::unix::fs::PermissionsExt;
            let dir = std::env::temp_dir().join(format!("cinder-setup-{}", std::process::id()));
            fs::create_dir_all(&dir).unwrap();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
            let f = dir.join("cinder-helper");
            fs::write(&f, b"bin").unwrap();
            fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(read_owned(&f).unwrap(), b"bin");
            fs::set_permissions(&f, fs::Permissions::from_mode(0o775)).unwrap(); // group-writable
            assert!(read_owned(&f).is_err());
            fs::set_permissions(&f, fs::Permissions::from_mode(0o755)).unwrap();
            let link = dir.join("link");
            std::os::unix::fs::symlink(&f, &link).unwrap();
            assert!(read_owned(&link).is_err());
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o777)).unwrap(); // anyone could swap it
            assert!(read_owned(&f).is_err());
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
