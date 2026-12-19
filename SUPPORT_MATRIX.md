# Support matrix

Only combinations Cinder has actually been run on are listed as tested. Everything else is untested, even when
the code is written for it. Last updated for **3.0.0-beta.1**.

Builds: x86-64 only. Linux binaries need glibc 2.34 or newer (Ubuntu 22.04, Debian 12, Fedora 35, RHEL/Alma/Rocky
9, SteamOS 3.5 and later); Debian 11 and Ubuntu 20.04 are too old. Windows needs Windows 10 version 1809 or newer. Nothing is compiled for a specific CPU model.

## Tested

| Where | Hardware | What was run | Result |
|---|---|---|---|
| SteamOS 3.9.8 (KDE Plasma 6, Wayland), real PC | Intel Core i7-12700KF, AMD Radeon RX 7900 XTX (amdgpu), ASUS board with nct6798 | `--self-test`, unit tests | Pass. Older HW Stats 2.3.0 (same monitoring and tuning code) is in daily use on this PC; the 3.0 app window and the new `cinder.service` setup have not been run on it yet. |
| Windows 11 Enterprise 26H2 (build 26300), Proxmox virtual machine | 4 virtual cores of an Intel Core i7-12650H, no graphics card (draws with Microsoft's software renderer) | `--self-test`, unit tests, app window, installer install and uninstall | Pass. Processor, memory, drives, network and processes read; no GPU, CPU temperature or CPU power, as expected in a VM. |

## Written but untested

These have code paths but have never been run on the real thing:

- **NVIDIA graphics cards** on Linux and Windows (NVML: temperature, power, clocks, fan, usage, VRAM, limit
  reasons). Never run against a real NVIDIA driver.
- **AMD graphics cards on Windows** (ADL sensor log: temperatures, hotspot, clocks, power, fan).
- **Intel graphics** on Linux (i915 and xe: clock, temperature, power, usage from fdinfo) and Windows (Direct3D
  kernel counters).
- **Any real graphics card on Windows.** Usage and VRAM from Windows' GPU performance counters are only tested
  to the point of returning nothing on a VM.
- **AMD Ryzen processors** (k10temp Tctl/Tccd, zenpower, amd-pstate tuning).
- **Laptops**: integrated graphics, battery power, hybrid graphics.
- **Computers with two or more graphics cards** (the picker in Settings → Troubleshooting).
- **Windows 10.** Only Windows 11 was tested.
- **Hybrid Intel CPUs on Windows** show all cores as one kind.
- **Linux distributions other than SteamOS**, X11 sessions, GNOME, and other desktops.
- **The background service and tuning on anything but the PC above**, including the boot-option methods for
  rpm-ostree (Fedora Atomic, Bazzite), grubby (Fedora, RHEL) and kernelstub (Pop!_OS).
- **High-DPI displays** at scales other than 100%.

## Not supported

- 32-bit and ARM computers, macOS.
- Tuning, fan control and the in-game overlay on Windows (monitoring only).
- CPU temperature and power on Windows (needs a kernel driver; see RELEASE_PLAN.md).
