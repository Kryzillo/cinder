# [Cinder]

A fast, lightweight hardware monitor and tuner for Linux and Windows 11. It's built in Rust and compiles to a native binary with no garbage collector, so it stays responsive and uses less than 200 MB of RAM.

It tracks temperatures, power, clocks, fans, memory, drives, network, and per-program CPU and GPU use, with history graphs, alerts, recordings and a network speed test, in light or dark.

It can show an in-game overlay you design yourself: through MangoHud on Linux, and in a window above the game on Windows (borderless or windowed games; FPS after a one-time permission).

**On Linux**, it can also tune your graphics card and processor, and control case fans by temperature.

**On Windows**, it can tune AMD Radeon graphics cards. This is experimental and off by default. NVIDIA tuning (alpha, Linux and Windows) is off by default too and has not run on a real card yet.

**Status: beta.** See [SUPPORT_MATRIX.md](SUPPORT_MATRIX.md) for what has actually been tested.
Friends testing it: see [TESTING.md](TESTING.md).

## Download

**Latest: Beta 0.19.1**

| | |
|---|---|
| **Windows 10/11** (x64) | [Installer](https://github.com/Kryzillo/cinder/releases/download/v0.19.1/Cinder-0.19.1-Setup-x64.exe) · [Portable zip](https://github.com/Kryzillo/cinder/releases/download/v0.19.1/Cinder-0.19.1-windows-x64-portable.zip) |
| **Linux** (x86-64) | [Cinder-0.19.1-linux-x86_64.tar.gz](https://github.com/Kryzillo/cinder/releases/download/v0.19.1/Cinder-0.19.1-linux-x86_64.tar.gz): extract it, open `cinder` and click Install (or run `./install.sh`) |

Linux needs glibc 2.34 or newer: Ubuntu 22.04, Debian 12, Fedora 35, RHEL 9, SteamOS 3.5 and later.
[Checksums](https://github.com/Kryzillo/cinder/releases/download/v0.19.1/SHA256SUMS.txt) ·
[What's new](CHANGELOG.md) · [All releases](https://github.com/Kryzillo/cinder/releases)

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

Cinder connects to nothing on its own. The one exception is the Network page's speed test. It runs only when
you click Start, and it talks to Cloudflare's speed test server (`speed.cloudflare.com`), which sees your public
IP address like any website does. The GitHub buttons in Settings open your web browser.

**Create test report** and **Report a bug** save a zip to the Desktop with personal details removed (user and
computer names, home folder, email and MAC addresses). Sending it is up to you. **Open GitHub issue** fills in
an issue in your browser for you to check before you submit it.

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
- `src/igcl.rs`: Intel's graphics driver library on Windows, loaded at run time. After editing its structs, check them with
  `tools/check_igcl_layout.c`.
- `src/helper.rs`: the Linux root service (`cinder.service`) that applies tunes and drives fans. The app
  installs it through pkexec and checks its fingerprint; it only reads its settings from a file the user owns.
- `src/tune.rs`: GPU and CPU tuning shared by the app and the service.
- `src/sys/adlx.rs`: AMD graphics tuning on Windows through AMD's ADLX library, loaded at run time. After editing
  its function tables, run `python3 tools/check_adlx_vtables.py <ADLX SDK>/SDK/Include`.
- `src/diag.rs`: logs, crash reports, safe mode, the self-test, test reports and bug reports.
- `src/net.rs`: the Network page's speed test (the system's curl, six connections each way, against Cloudflare)
  and adapter list.
- `src/theme.rs`: the light and dark palettes, type sizes and fonts.

## License

MIT. The bundled Geist font is under the SIL Open Font License (`assets/fonts/Geist-LICENSE.txt`).
