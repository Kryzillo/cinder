# Changelog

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
