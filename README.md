# [Cinder]

A fast, lightweight hardware monitor and tuner for Linux and Windows 11. It's built in Rust and compiles to a native binary with no garbage collector, so it stays responsive and uses less than 200 MB of RAM.

It tracks temperatures, power, clocks, fans, memory, drives, network, and per-program CPU and GPU use, with history graphs, alerts and recordings.

**On Linux**, it can also tune your graphics card and processor, control case fans by temperature, and show an in-game overlay.

**On Windows**, it can tune AMD Radeon graphics cards. This is experimental and off by default.

**Status: beta.** See [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md) for what has actually been tested.
Friends testing it: see [TESTING.md](TESTING.md).

## Download

Builds are on the GitHub Releases page:

- Windows 10/11 (x64): `Cinder-<version>-Setup-x64.exe`, or the portable zip.
- Linux (x86-64, glibc 2.34 or newer: Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9, SteamOS 3.5 and later):
  `Cinder-<version>-linux-x86_64.tar.gz`. Extract it, open `cinder` and click Install (or run `./install.sh`).

## Command line

```
cinder                 open the app
cinder --safe-mode     draw in software and leave out graphics driver libraries, until "Try normal mode"
cinder --self-test     read every sensor once, print PASS or FAIL (exit code 0 or 1)
cinder --install       (Linux) add to the app menu and start at login
cinder --uninstall     (Linux) undo --install and remove the background service
cinder --version
```

## Privacy

Cinder makes no network connections. **Create test report** saves a zip to the Desktop with personal details
(user and computer names, home folder, email and MAC addresses) removed; sending it is up to you.

## Building

Needs Rust 1.88 or newer.

```bash
cargo build --release
cargo test
```

Linux builds need only a C toolchain (`build-essential`): graphics and windowing libraries are loaded at run time.
Packages: `packaging/package-linux.sh` and `packaging/windows/package.ps1` (needs Inno Setup 6 or newer).
CI builds and tests both platforms on every push, and a `v*` tag makes a draft pre-release.

## How it's put together

- `src/sys/linux.rs` and `src/sys/windows.rs`: everything platform-specific (sensors, graphics cards, processes,
  notifications, login items, single instance).
- `src/sampler.rs`: the sample format, alerts, recording, and the background thread that feeds the UI.
- `src/nvml.rs`: NVIDIA's NVML, loaded at run time, so nothing needs CUDA or a particular vendor.
- `src/helper.rs`: the Linux root service (`cinder.service`) that applies tunes and drives fans. The app
  installs it through pkexec and checks its fingerprint; it only reads its settings from a file the user owns.
- `src/tune.rs`: GPU and CPU tuning shared by the app and the service.
- `src/sys/adlx.rs`: AMD graphics tuning on Windows through AMD's ADLX library, loaded at run time. After editing
  its function tables, run `python3 tools/check_adlx_vtables.py <ADLX SDK>/SDK/Include`.
- `src/diag.rs`: logs, crash reports, safe mode, the self-test and test reports.

## License

MIT. The bundled Inter font is under the SIL Open Font License (`assets/fonts/Inter-LICENSE.txt`).
