# Changelog

## 3.0.0-beta.2

Fixes from the first round of beta testing.

- Windows: libraries load only from System32 (a portable copy in Downloads can't be tricked into running a planted
  DLL or program); drive volume labels are no longer shown; the uninstaller only closes its own copy of Cinder.
- Test reports: no crash on names with accents or emoji next to an e-mail address; Windows names are removed in any
  letter case and path style; fan and preset names you typed are left out. "Copy system info" is scrubbed too.
- Linux background service: case fans you set run at full speed if no temperature can be read, and a hung service is
  restarted while the motherboard takes the fans back. Click Set up once more to update it.
- Settings descriptions no longer run under the controls; charts show a sensible scale for steady readings and
  "Waiting for data…" at start; PCs without a graphics card, fan or temperature sensor get a short note instead of
  rows of dashes; NVIDIA and Intel cards show one "GPU" temperature; unplugged motherboard inputs read
  "Not connected"; plainer messages on the Tuning and Game overlay pages.

## 3.0.0-beta.1

HW Stats is now **Cinder**, and runs on Windows as well as Linux.

- **Windows 10 and 11** (x64): monitoring of the processor, memory, drives, network, processes and graphics
  cards, with an installer (no administrator rights needed) and a portable zip. Tuning, fan control and the
  in-game overlay are Linux-only for now. Windows doesn't share CPU temperature and power without a kernel
  driver, so those are shown as unavailable.
- **More hardware on Linux**: AMD Ryzen temperatures (k10temp and zenpower), NVIDIA cards through the NVIDIA
  driver's NVML library, Intel graphics (i915 and xe), integrated graphics, laptops on battery, and a graphics
  card picker for computers with more than one.
- **Safe mode**: `--safe-mode`, or automatic after a failed start, draws in software and leaves out graphics
  driver libraries.
- **Test reports**: Settings → Troubleshooting → Create test report saves a zip with hardware details, logs and
  crash reports to the Desktop, with personal details removed. Nothing is ever uploaded.
- `--self-test` checks that sensors can be read and prints PASS or FAIL.
- Linux installer: `./install.sh` or the Install button. The background service moved to `cinder.service`;
  click Set up once to move over from HW Stats. Settings are carried over automatically.
- Any CPU vendor's frequency driver for CPU tuning (intel_pstate, amd-pstate, acpi-cpufreq), and the overdrive
  boot option on more distributions (GRUB, rpm-ostree, grubby, kernelstub).

## 2.3.0

Last HW Stats release (SteamOS only).
