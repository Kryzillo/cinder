# Building Cinder

## Building

Needs Rust 1.95 or newer.

```bash
cargo build --release
cargo test
```

`cargo test` never reads the PC's own launchers or home folder; a few tests look at its hardware, and only read. The
checks that go further (the real drives, programs and game library, with a throwaway home folder) are `#[ignore]`d and
run by name:
[TESTING.md](../TESTING.md#for-developers-checks-on-a-real-pc) lists them.

Linux builds need only a C toolchain (`build-essential`): graphics and windowing libraries are loaded at run time.
Packages: `packaging/package-linux.sh` and `packaging/windows/package.ps1` (needs Inno Setup 6.3 or newer).
CI builds and tests both platforms on every push to `main` and every pull request, and checks that the Linux programs
need no newer glibc than 2.34. A `v*` tag makes a draft release; it must match the version in `Cargo.toml`, and
[docs/release-notes](release-notes/README.md) has to have that version's notes.
A tag with a hyphen, such as `v1.1.0-pre.1`, is marked as a pre-release.

After a change to `Cargo.lock` or to the features in `Cargo.toml`, run `python3 tools/licenses.py` and commit
`THIRD-PARTY-LICENSES.txt`; CI fails otherwise.

A Windows crash report lists addresses and where `cinder.exe` starts. To read one, rename the release's
`Cinder-<version>-windows-x64.pdb` to `cinder.pdb`, put it beside that release's `cinder.exe`, and look up each address
minus that start with a symbolizer (a tool that turns addresses into function names).

## How it's put together

- `src/sys/linux.rs` and `src/sys/windows.rs`: everything platform-specific (sensors, graphics cards, processes,
  notifications, login items, single instance).
- `src/sampler.rs`: the sample format, alerts, recording, and the background thread that feeds the UI.
- `src/nvml.rs`: NVIDIA's monitoring library (NVML), loaded at run time, so Cinder builds and runs without CUDA or an
  NVIDIA card.
- `src/igcl.rs`: Intel's graphics driver library on Windows, loaded at run time. After editing its structs, check
  them with `tools/check_igcl_layout.c`.
- `src/sys/adlx.rs`: AMD graphics card tuning on Windows through AMD's ADLX library, loaded at run time. After
  editing its function tables, run `python3 tools/check_adlx_vtables.py <ADLX SDK>/SDK/Include`.
- `src/nvtask.rs`: NVIDIA tuning's background task on Windows.
- `src/hw/`: Windows' hardware service, which reads the processor's and the motherboard's sensors through the PawnIO
  driver. `intel.rs`, `amd.rs` and `superio.rs` decode the registers and are tested against made-up hardware;
  `pawnio.rs` talks to the driver; `service.rs` is the service; `setup.rs` sets it up and removes it.
  [docs/windows-driver](windows-driver/README.md) has its design, what it supports and its limits.
  `boards.rs`, used on both systems, is the record of sensor chips and boards behind the names on the Sensors page.
- `src/tune.rs`: graphics card and processor tuning shared by the app and the background service.
  `src/powerplan.rs`: processor tuning on Windows, through the power plan.
- `src/history.rs`: the thermal throttling history, fed by the sampler. `src/sys/linux/throttle.rs`: where Linux
  reports throttling. `src/activity.rs`: which game, stress test or drive benchmark was running.
- `src/stress.rs`: the stress-test runner and its safety stops. `src/stress/cpu.rs`: the processor load.
  `src/stress/gpu.rs`: the graphics load, which is Cinder started again as `cinder --gpu-stress` with its own
  window (`src/stress/gpu/child*`), so a driver fault there can't take Cinder down. That mode is internal: it only
  runs when Cinder started it, and ends by itself soon after the test's length.
- `src/vrr.rs`: variable refresh rate diagnosis from what each source reported. `src/sys/linux/drm.rs`: the
  kernel's variable refresh properties, the only place Cinder opens the graphics device (read-only, for the
  Display page). `src/nvapi.rs`: NVIDIA's display state on Windows.
- `src/drivekey.rs`: a drive's name across restarts, a salted hash of its model, size and serial number. Every
  saved history names drives by it.
- `src/health.rs`: drive and memory health: a thread of its own that reads every 10 minutes and when a drive comes or
  goes, the verdicts and warnings, and the daily readings. `src/sys/linux/health.rs` (UDisks2 through busctl, the
  kernel's sensors, EDAC) and `src/sys/windows/health.rs` (drive queries, the firmware's tables, the event log) do the
  reading.
- `src/crashes.rs`: the crashes and errors in the system's logs and what each is filed under;
  `src/sys/linux/crashes.rs` (journalctl) and `src/sys/windows/crashes.rs` (wevtutil) read the logs. `src/trail.rs`:
  the sensor log.
- `src/battery.rs`: batteries: readings, wear and history. `src/sys/linux/battery.rs` and `src/sys/windows/battery.rs`
  do the reading.
- `src/degrade.rs`: whether a game or a drive does worse than in this PC's own earlier sessions; arithmetic only, over
  what `sessions.rs` and `storage.rs` saved.
- `src/bench.rs`: the drive benchmark's runner, limits, notes and saved runs. `src/bench/engine.rs`: its read and
  write loops. `src/sys/linux/volumes.rs`, `src/sys/windows/volumes.rs` and `src/bench/win.rs`: which filesystems
  may be used, and the temporary file.
- `src/storage.rs`: the drive activity history: per-minute lines in monthly files, slow periods, and reading a
  range back. `src/procio.rs`: what each program read and wrote.
- `src/games.rs`: the game library, scanned on a thread of its own, with one file per launcher in `src/games/`
  (`steam.rs`, `epic.rs`, `gog.rs`, `xbox.rs`, `roblox.rs`, `bsg.rs`, `minecraft.rs`, `heroic.rs`), `art.rs` for covers as pixels and `covers.rs` for the
  Epic Games covers that are downloaded.
- `src/sessions.rs`: game sessions: which library game is running, and the recorder that keeps its readings.
  `src/sys/linux/gameprocs.rs` and `src/sys/windows/gameprocs.rs`: the running programs.
- `src/helper.rs`: the Linux background service (`cinder.service`, runs as root) that applies tunes and drives
  fans. The app installs it through pkexec and checks the installed copy's checksum. The service takes its settings
  from one file only, which must belong to the user and not be writable by anyone else.
- `src/overlay.rs`, `src/hud.rs` and `src/fps.rs`: the game overlay's layout and MangoHud files, the overlay
  window on Windows, and its frame counter (Windows' event trace), which game sessions use too.
- `src/format.rs`: drives and formatting. `src/display.rs` and `src/edid.rs`: monitors and the data read from them.
  `src/smbios.rs`: memory modules.
- `src/net.rs`: the Network page's speed test (the system's curl, six connections each way, against Cloudflare) and
  the adapter list. `src/netmon.rs`: latency, the adapters' counters and events, and their history.
  `src/netprocs.rs`: what each program moves. `src/sys/linux/net.rs` and `src/sys/windows/net.rs` do the reading.
- `src/update.rs`: updates from GitHub's releases: which release and which file, the download and its checks, and
  putting it in place. On Windows a copy of Cinder (`cinder-update.exe --finish-update`, internal) waits for Cinder to
  close, runs the setup program and opens Cinder again. `src/pages/update.rs` draws it.
- `src/diag.rs`: logs, crash reports, safe mode, the self-test, test reports and bug reports.
- `src/live.rs`: end-to-end checks for a real Linux PC, compiled only for tests and all `#[ignore]`d: the sampler's
  loop and what it saves, a game session from start to end, what a pass costs, what a support report gives away.
- `src/theme.rs`: the light and dark palettes, type sizes and fonts.
