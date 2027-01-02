//! Mostly Linux: installing Cinder for the user (`--install`), the one-time privileged setup of the root helper (one
//! pkexec password prompt), re-applying the tune, and uninstalling.
//! Windows installs and uninstalls with its own setup program, which Settings can start.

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

/// Windows' portable copy (or a build): one the setup program didn't put in place, so there's no uninstaller for it.
/// Looked up once: Settings asks for every frame.
pub fn portable() -> bool {
    #[cfg(windows)]
    {
        static IS: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| !crate::sys::installed_copy());
        *IS
    }
    #[cfg(not(windows))]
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
    pub fn installed() -> bool {
        false
    }
    pub fn offer_install() -> bool {
        false
    }
    pub fn program() -> std::io::Result<PathBuf> {
        std::env::current_exe()
    }
    pub fn boot_option_due() -> bool {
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
        let saved = crate::tune::load_config(&crate::settings::tune_path(), None).unwrap_or_default();
        // the processor's settings go on the power plan either way, and the case fans last: the NVIDIA task's part writes
        // the file the hardware service follows. The first problem is the one shown
        let (graphics, cpu) = (graphics(nv, amd, &saved), crate::powerplan::apply_saved());
        let fans = if crate::hw::setup::fans_mine(crate::hw::setup::found().fans.as_deref()) { crate::hw::setup::apply_fans() } else { Ok(()) };
        match (graphics, cpu.and(fans)) {
            (Restart::Ok, Err(e)) => Restart::Failed(e),
            (r, _) => r,
        }
    }
    /// How applying went for the graphics cards, from each maker's own answer (None: its switch is off).
    #[cfg(windows)]
    fn graphics(nv: Option<Restart>, amd: Option<Restart>, saved: &crate::tune::Cfg) -> Restart {
        match (nv, amd) {
            // a PC with one kind of card: the other switch's "nothing to tune" isn't news, unless there's a tune for it
            (Some(Restart::Failed(_)), Some(Restart::Ok)) if !crate::tune::nv_on(saved) => Restart::Ok,
            (Some(Restart::Ok), Some(Restart::Failed(e))) if crate::tune::has_amd(saved) => Restart::Failed(e),
            (Some(r), _) | (None, Some(r)) => r,
            (None, None) => Restart::Ok, // graphics tuning is off in Settings: only the processor's settings apply
        }
    }
    #[cfg(all(test, windows))]
    #[test]
    fn a_tune_that_wasnt_applied_is_said_whichever_card_its_for() {
        let failed = || Some(Restart::Failed("why".into()));
        let ok = || Some(Restart::Ok);
        let cfg = |json: &str| serde_json::from_str::<crate::tune::Cfg>(json).unwrap();
        for (nv, amd, saved, fails) in [
            (ok(), failed(), r#"{"power_w": 10}"#, true),
            (ok(), failed(), r#"{"nvidia_alpha": true, "nv_power_w": 200}"#, false), // an NVIDIA card only, AMD's switch left on
            (failed(), ok(), r#"{"nvidia_alpha": true}"#, true),
            (failed(), ok(), r#"{"power_w": 10}"#, false),
            (None, failed(), "{}", true),
            (failed(), None, "{}", true),
            (None, None, "{}", false),
        ] {
            assert_eq!(matches!(graphics(nv, amd, &cfg(saved)), Restart::Failed(_)), fails, "{saved}");
        }
    }
    pub fn install() -> Result<PathBuf, String> {
        Err("On Windows, install Cinder with its setup program".into())
    }
    /// The Settings button: starts the setup program's own uninstaller, which undoes what Cinder set on the PC, asks
    /// for permission where it needs it, and ends a Cinder that is still open. Only started, not waited for: it
    /// removes the program this runs in.
    pub fn uninstall() -> Result<(), String> {
        #[cfg(windows)]
        {
            let dir = crate::sys::installed_dir().ok_or("Couldn't find Cinder's uninstaller")?;
            // (cinder.iss renames it; the first name is Inno Setup's, should that have failed)
            let exe = Some(dir.join("uninstall.exe")).filter(|p| p.exists()).unwrap_or_else(|| dir.join("unins000.exe"));
            // /SILENT: Cinder has asked already; the progress window stays. Not from Cinder's own folder, which
            // couldn't be deleted while a program works in it
            let started = std::process::Command::new(&exe).args(["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/PAWNIO=ask"]).current_dir(std::env::temp_dir()).spawn();
            started.map_err(|e| format!("Couldn't start Cinder's uninstaller: {e}. Try Windows' Settings > Apps > Installed apps"))?;
            crate::diag::log("uninstalling");
            Ok(())
        }
        #[cfg(not(windows))]
        Err(NO.into())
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
# helpers from before 1.0 didn't note what they tuned. One that ran since the PC started may have set the graphics card and
# the processor, so the new one is told to put back what the tune doesn't have any more
boot=$(cat /proc/sys/kernel/random/boot_id)
if ! grep -qs cinder/gpu-tuned /etc/cinder/cinder-helper && grep -qs "$boot" /var/lib/cinder/cpu-stock.json /var/lib/hwstats/cpu-stock.json; then
    echo "$boot" > /var/lib/cinder/gpu-tuned
    echo "$boot" > /var/lib/cinder/cpu-tuned
fi
# uninstalled since the PC started: what was tuned then still is, so the notes UNINSTALL kept of that go back
for f in cpu-stock.json gpu-tuned cpu-tuned; do
    if [ -f /run/cinder-uninstalled/$f ]; then cp /run/cinder-uninstalled/$f /var/lib/cinder/$f; fi
done
rm -rf /run/cinder-uninstalled
chown root:root /etc/cinder/cinder-helper.new
chmod 755 /etc/cinder/cinder-helper.new
mv -f /etc/cinder/cinder-helper.new /etc/cinder/cinder-helper
# SELinux (Fedora, Bazzite) won't let a service run a file labeled as config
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
if [ "$5" = 1 ]; then rm -f /var/lib/cinder/held; elif [ -f /var/lib/cinder/held ]; then echo setup > /var/lib/cinder/held; fi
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

    /// Runs as root via pkexec: stops the service (which hands the fans back) and removes everything Setup added, but
    /// for a note of a crash (/var/lib/cinder/held) and, until the PC restarts, those in /run/cinder-uninstalled.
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
# the saved tune stays for a reinstall, so a crash since it was applied is remembered too: clocks and voltage are then
# held back until the user applies it (see tune::hold_at_start)
boot=$(cat /proc/sys/kernel/random/boot_id)
hold=
if [ -f /var/lib/cinder/held ] || { [ -f /var/lib/cinder/running ] && ! grep -qs "$boot" /var/lib/cinder/running; }; then hold=1; fi
# the graphics card and the processor stay tuned until the PC restarts, and so do the notes of what to put back
install -d -m 755 /run/cinder-uninstalled
for f in cpu-stock.json gpu-tuned cpu-tuned; do cp /var/lib/cinder/$f /run/cinder-uninstalled/ 2>/dev/null; done
rm -rf /var/lib/cinder
if [ "$hold" ]; then install -d -m 755 /var/lib/cinder; echo setup > /var/lib/cinder/held; fi
systemctl daemon-reload
exit 0"#;

    /// This program's file. Linux calls one that was replaced or deleted while it runs "<path> (deleted)": then it's
    /// the file now in its place, or None when there's none.
    fn own_file() -> std::io::Result<Option<PathBuf>> {
        let exe = std::env::current_exe()?;
        if exe.exists() {
            return Ok(Some(exe));
        }
        Ok(exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")).map(PathBuf::from).filter(|p| p.exists()))
    }

    /// This program's file, to start it again or to find what lies beside it, else the installed copy (the download
    /// Cinder was installed from may be deleted while its window is still open).
    pub fn program() -> std::io::Result<PathBuf> {
        Ok(own_file()?.unwrap_or_else(|| install_dir().join("cinder")))
    }

    pub fn bundled_helper() -> Option<PathBuf> {
        let p = program().ok()?.parent()?.join("cinder-helper");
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

    /// Whether Setup would add the kernel boot option that unlocks AMD graphics tuning. (Integrated graphics have
    /// nothing to tune, so it adds none for them, and where it has done so once it leaves the boot options alone.)
    pub fn boot_option_due() -> bool {
        crate::tune::overdrive_off() && crate::sys::amd_graphics_card() && !Path::new(BOOT_OPTION).exists()
    }

    /// The background service was set up, running or not. (Tests never see the one that's really installed.)
    pub fn installed() -> bool {
        !cfg!(test) && Path::new(UNIT_PATH).exists()
    }

    /// True when the root helper isn't running this app's version, or its service or rule is missing or out of date.
    pub fn needed() -> bool {
        if bundled_helper().is_none() {
            return false;
        }
        let status = fs::read(crate::tune::STATUS_FILE).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        status.and_then(|s| s["src"].as_u64()) != Some(crate::tune::HELPER_SRC)
            || boot_option_due()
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
        let out = with_agent(NO_AGENT, || pkexec(SETUP, &args, &bytes))?;
        result(&out, "Setup")
    }

    /// In all of pkexec's messages for having nothing to ask for the password with: none is running, or (started from
    /// the desktop, without a terminal) its own text prompt couldn't start either.
    const NO_AGENT: &str = "authentication agent";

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
            Some(126) => Err(format!("{what} was canceled")),
            _ => {
                let all = String::from_utf8_lossy(&out.stderr);
                crate::diag::log(&format!("{what} failed: {}", all.trim()));
                Err(format!("{what} failed: {}", why_failed(&all)))
            }
        }
    }

    /// The reason in pkexec's or the script's error output, in words that help: not the closing lines that point at
    /// the system's logs. (By its text, as pkexec's exit code for a refusal is also the shell's for a missing command.)
    fn why_failed(stderr: &str) -> String {
        let reason = stderr.lines().map(str::trim).rfind(|l| !l.is_empty() && !l.starts_with("See ") && *l != "This incident has been reported.");
        match reason {
            Some(l) if l.contains(NO_AGENT) => "nothing on this desktop could ask for your password. Sign out and back in, then try again.".into(),
            Some(l) if l.ends_with("Not authorized") => "the password wasn't accepted, or this account may not change the system. Try again with an administrator's password.".into(),
            Some(l) => l.into(),
            None => "the system gave no reason. Restart the PC, then try again.".into(),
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
        // a canceled prompt closes the pipe early; the exit code says what happened
        std::thread::scope(|s| {
            s.spawn(move || {
                let _ = pipe.write_all(stdin);
            });
            child.wait_with_output().map_err(|e| format!("pkexec failed: {e}"))
        })
    }

    /// Blocking: restart cinder.service (allowed without a password by the polkit rule), which re-applies the tune.
    pub fn restart_service() -> Restart {
        match Command::new("systemctl").args(["restart", "--no-ask-password", "cinder.service"]).output() {
            Ok(o) if o.status.success() => Restart::Ok,
            Ok(o) => refused_restart(&String::from_utf8_lossy(&o.stderr)),
            Err(e) => Restart::Failed(e.to_string()),
        }
    }

    /// What systemctl's error output asks for. The reason is its first line; "See system logs…" comes after it.
    /// Setup stands in for Apply where a password is needed and systemctl couldn't ask for it. Where it did ask (it does
    /// on Ubuntu 22.04, in spite of --no-ask-password), "Access denied" is the user's no: another prompt would only nag.
    fn refused_restart(stderr: &str) -> Restart {
        let all = stderr.to_lowercase();
        if all.contains("access denied") {
            return Restart::Failed("the password prompt was canceled, or the password wasn't accepted. Your settings are saved and apply when the PC restarts.".into());
        }
        if ["authenticat", "not found"].iter().any(|s| all.contains(s)) {
            return Restart::NeedsSetup;
        }
        Restart::Failed(stderr.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("systemctl didn't say why").into())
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
        // (not `program`: an older copy that's installed already isn't what the user asked to install)
        let exe = own_file().map_err(err)?.ok_or("Couldn't install: the file Cinder was started from is gone. Download Cinder again and install it from there.")?;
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
        crate::diag::log(&format!("installed {}", crate::NAME));
        Ok(dir)
    }

    /// `cinder --uninstall` and the Settings button: removes the background service (one password prompt) and
    /// everything `install` added. Settings and logs stay.
    pub fn uninstall() -> Result<(), String> {
        // also after a Setup that stopped halfway: the helper may be there without the unit
        if Path::new(UNIT_PATH).exists() || Path::new("/etc/cinder").exists() || Path::new(BOOT_OPTION).exists() {
            result(&with_agent(NO_AGENT, || pkexec(UNINSTALL, &[], &[]))?, "Uninstall")?;
        }
        crate::overlay::remove().map_err(|e| format!("Couldn't remove the game overlay: {e}"))?;
        let fps = crate::fps::undo();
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
        fps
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
            // Setup's own lines, on a mask in either form the kernel shows it in
            let line = |start: &str| SETUP.lines().map(str::trim).find(|l| l.starts_with(start)).unwrap();
            let (test, arg) = (line("if [ $(( cur &"), line("arg=\"amdgpu.ppfeaturemask="));
            for (cur, want) in [("0xfff7bfff", "amdgpu.ppfeaturemask=0xfff7ffff"), ("4294426623", "amdgpu.ppfeaturemask=0xfff7ffff"), ("0xfff7ffff", "on already")] {
                let out = Command::new("sh").args(["-c", &format!("cur={cur}; arg='on already'; {test} {arg}; fi; printf %s \"$arg\"")]).output().unwrap();
                assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{cur}");
            }
        }

        #[test]
        fn what_an_older_helper_tuned_can_go_back_to_stock() {
            // Setup's own lines, in a folder; a new helper is known by the name of the note it keeps
            assert!(include_str!("helper.rs").contains("\"/var/lib/cinder/gpu-tuned\""));
            let block = &SETUP[SETUP.find("boot=$(cat").unwrap()..];
            let block = &block[..block.find("\nfi\n").unwrap() + 4];
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
            let (now, before) = (format!("{{\"boot\":\"{}\"}}", boot.trim()), "{\"boot\":\"an-earlier-one\"}".to_string());
            let (old, new) = (&b"\x7fELF\0/var/lib/cinder/cpu-stock.json\0"[..], &b"\x7fELF\0/var/lib/cinder/gpu-tuned/var/lib/cinder/cpu-tuned\0"[..]);
            for (helper, stock, noted) in [
                (Some(old), Some(("cinder", &now)), true),
                (Some(old), Some(("cinder", &before)), false), // it hasn't run since the PC started
                (Some(new), Some(("cinder", &now)), false),    // it keeps its own notes: what other programs set stays
                (None, None, false),                           // a first Setup
                (None, Some(("hwstats", &now)), true),
            ] {
                let d = crate::tune::TestDir::new("setup-notes");
                for dir in ["etc/cinder", "var/lib/cinder", "var/lib/hwstats"] {
                    fs::create_dir_all(d.join(dir)).unwrap();
                }
                if let Some(bytes) = helper {
                    fs::write(d.join("etc/cinder/cinder-helper"), bytes).unwrap();
                }
                if let Some((app, text)) = stock {
                    fs::write(d.join("var/lib").join(app).join("cpu-stock.json"), text).unwrap();
                }
                let script = block.replace("/etc/", &format!("{}/etc/", d.display())).replace("/var/", &format!("{}/var/", d.display()));
                assert!(Command::new("sh").args(["-c", &format!("set -e\n{script}")]).status().unwrap().success());
                for note in ["gpu-tuned", "cpu-tuned"] {
                    assert_eq!(fs::read_to_string(d.join("var/lib/cinder").join(note)).ok(), noted.then(|| boot.clone()), "{stock:?}");
                }
            }
        }

        /// Runs a root script's own lines, from the one that starts with `from` up to `to`, on the system in `d`. $5 is
        /// `applying`.
        fn run_part(d: &Path, script: &str, from: &str, to: &str, applying: &str) {
            let part = &script[script.find(from).unwrap()..];
            // in that folder and by relative paths: they delete, and a temp folder's own path may have a space in it
            let part = ["/etc/", "/var/", "/run/"].iter().fold(part[..part.find(to).unwrap()].to_string(), |p, top| p.replace(top, &top[1..]));
            let stop = if script.starts_with("set -e\n") { "set -e\n" } else { "" };
            let out = Command::new("sh").args(["-c", &format!("{stop}{part}"), "sh", "", "", "", "", applying]).current_dir(d).output().unwrap();
            assert!(out.status.success(), "{}: {}", out.status, String::from_utf8_lossy(&out.stderr));
        }

        fn uninstall_and_set_up(d: &Path, applying: &str) {
            run_part(d, UNINSTALL, "boot=$(cat", "systemctl daemon-reload", "");
            assert!(!d.join("var/lib/cinder/running").exists() && !d.join("var/lib/cinder/cpu-stock.json").exists());
            fs::create_dir_all(d.join("var/lib/cinder")).unwrap();
            // (there's no helper in /etc/cinder any more, as at a first Setup)
            run_part(d, SETUP, "boot=$(cat", "chown root:root", applying);
            run_part(d, SETUP, "if [ \"$5\"", "systemctl restart", applying);
            assert!(!d.join("run/cinder-uninstalled").exists(), "used once");
        }

        /// A folder with what the service left in /var/lib/cinder.
        fn left_behind(tag: &str, files: &[(&str, &str)]) -> crate::tune::TestDir {
            let d = crate::tune::TestDir::new(tag);
            for dir in ["etc/cinder", "var/lib/cinder", "run"] {
                fs::create_dir_all(d.join(dir)).unwrap();
            }
            for (file, text) in files {
                fs::write(d.join("var/lib/cinder").join(file), text).unwrap();
            }
            d
        }

        #[test]
        fn a_reinstall_still_holds_back_a_tune_that_crashed_the_pc() {
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
            let boot = boot.trim();
            // what the service left → clocks and voltage are held back after Set up?
            for (files, hold) in [
                (&[("held", boot), ("cpu-stock.json", "{}")][..], true),     // held already
                (&[("held", "an-earlier-boot")][..], true),
                (&[("running", "an-earlier-boot")][..], true), // it crashed and the service hasn't run since
                (&[("running", boot)][..], false),             // only the service died
                (&[("cpu-stock.json", "{}")][..], false),      // a clean stop
            ] {
                for applying in ["0", "1"] {
                    let d = left_behind("setup-again-held", files);
                    uninstall_and_set_up(&d, applying);
                    let read = |name: &str| fs::read_to_string(d.join("var/lib/cinder").join(name)).ok();
                    let held = crate::tune::hold_at_start(read("running").as_deref().map(str::trim), read("held").as_deref().map(str::trim), boot);
                    // Apply that leads to Set up is the user's own word: it ends the hold
                    assert_eq!(held, hold && applying == "0", "{files:?} {applying}");
                    assert_eq!(read("held").is_some(), held, "{files:?} {applying}");
                }
            }
        }

        #[test]
        fn a_reinstall_before_a_restart_still_knows_the_processors_own_settings() {
            let boot = fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
            let stock = format!("{{\"boot\":\"{}\",\"turbo\":true}}", boot.trim());
            for files in [&[("cpu-stock.json", stock.as_str()), ("cpu-tuned", boot.as_str())][..], &[("cpu-stock.json", stock.as_str())][..], &[][..]] {
                let d = left_behind("setup-again-notes", files);
                uninstall_and_set_up(&d, "0");
                // all of them come back as they were, and none that wasn't there: a part Cinder never tuned is left alone
                for name in ["cpu-stock.json", "cpu-tuned", "gpu-tuned"] {
                    let had = files.iter().find(|f| f.0 == name).map(|f| f.1.to_string());
                    assert_eq!(fs::read_to_string(d.join("var/lib/cinder").join(name)).ok(), had, "{name}");
                }
            }
        }

        #[test]
        fn a_refused_restart_asks_for_the_password() {
            // systemctl's words since v249, where every reason but a missing unit is followed by a hint
            let hint = "See system logs and 'systemctl status cinder.service' for details.\n";
            let asks = "Failed to restart cinder.service: Interactive authentication required.\n";
            assert!(matches!(refused_restart(&format!("{asks}{hint}")), Restart::NeedsSetup));
            assert!(matches!(refused_restart("Failed to restart cinder.service: Unit cinder.service not found.\n"), Restart::NeedsSetup));
            let failed = |stderr: &str| match refused_restart(stderr) {
                Restart::Failed(e) => e,
                _ => panic!("{stderr}"),
            };
            let job = "Job for cinder.service failed because the control process exited with error code.";
            assert_eq!(failed(&format!("\n{job}\nSee \"systemctl status cinder.service\" and \"journalctl -xeu cinder.service\" for details.\n")), job);
            assert_eq!(failed(""), "systemctl didn't say why");
            // systemctl's own prompt was canceled: no second one
            assert!(failed(&format!("Failed to restart cinder.service: Access denied\n{hint}")).starts_with("the password prompt was canceled"));
        }

        #[test]
        fn a_failed_setup_says_so_and_why() {
            use std::os::unix::process::ExitStatusExt;
            let run = |code: i32, stderr: &str| result(&std::process::Output { status: ExitStatusExt::from_raw(code << 8), stdout: Vec::new(), stderr: stderr.into() }, "Setup");
            assert_eq!(run(0, "a warning"), Ok(()));
            assert_eq!(run(126, "Error executing command as another user: Request dismissed"), Err("Setup was canceled".into()));
            for (stderr, want) in [
                ("Error executing command as another user: Not authorized\n\nThis incident has been reported.\n", "Setup failed: the password wasn't accepted, or this account may not change the system. Try again with an administrator's password."),
                ("Error executing command as another user: No authentication agent found.\n", "Setup failed: nothing on this desktop could ask for your password. Sign out and back in, then try again."),
                ("Error creating textual authentication agent: Error opening current controlling terminal for the process (`/dev/tty'): No such device or address\n", "Setup failed: nothing on this desktop could ask for your password. Sign out and back in, then try again."),
                ("Job for cinder.service failed because a timeout was exceeded.\nSee \"systemctl status cinder.service\" and \"journalctl -xeu cinder.service\" for details.\n", "Setup failed: Job for cinder.service failed because a timeout was exceeded."),
                ("The helper didn't arrive intact, so nothing was changed\n", "Setup failed: The helper didn't arrive intact, so nothing was changed"),
                ("\n", "Setup failed: the system gave no reason. Restart the PC, then try again."),
            ] {
                assert_eq!(run(127, stderr), Err(want.into()));
            }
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
