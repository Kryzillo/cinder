# Windows hardware access: where to find what

Documents for Cinder Beta 0.21.0 pre-release 1, which adds hardware readings on Windows through the PawnIO driver and
a small Windows service of Cinder's own. Pre-release 3 added the sensor chip's voltages; what that changed is in
[support.md](support.md), section 3, [limits.md](limits.md), section 3, and [testing.md](testing.md), "Pre-release 3".

Only the processor readings and one motherboard chip have run on real Windows hardware: one Intel laptop (Core i7-12800HX) and one AMD desktop (Ryzen 5 5600, ITE IT8688E; `testing.md`, "Results"). Every Windows hardware path is compiled and unit-tested against
simulated hardware; the service, its set-up and its removal have also run against a real PawnIO in a virtual
machine that has no sensors (`testing.md`, "Results").

## The twelve deliverables

| # | Asked for | Answered in |
|---|---|---|
| 1 | Architecture overview | [design.md](design.md): "What this adds", "Parts", "Availability", "Lifecycle" |
| 2 | Driver design and security model | [design.md](design.md): "Security model", "Reading rules". The driver itself is PawnIO, not Cinder's. |
| 3 | List of new and modified files | This page, below |
| 4 | Supported AMD and Intel functionality | [support.md](support.md): sections 1 and 2 |
| 5 | Supported motherboard and Super I/O hardware | [support.md](support.md): section 3 |
| 6 | Windows/Linux feature parity comparison | [support.md](support.md): section 4 (compatibility matrix) and section 5 (after this work). Before: [audit.md](audit.md), section 1 |
| 7 | Driver installation and removal instructions | [install.md](install.md), written for users |
| 8 | Signing and distribution requirements | [signing.md](signing.md) |
| 9 | Test results | [testing.md](testing.md): "Results". The same file says what the automated tests cover and has the plan for real hardware. |
| 10 | Known limitations | [limits.md](limits.md): sections 1 to 6; section 7 says where each of the owner's objectives stands |
| 11 | Outstanding security concerns | [limits.md](limits.md): "Outstanding security concerns" |
| 12 | Recommended next steps | [limits.md](limits.md): "Recommended next steps" |

Background, written before the code: [audit.md](audit.md) (what Cinder did in Beta 0.20.0, and the problems found in
the Linux code) and [research.md](research.md) (what public sources say about drivers, signing and registers, with
dates).

## New and modified files

Against Beta 0.20.0 (`git diff --name-status`), without the documents.

**New: the hardware service (`src/hw/`)**

| File | What it is |
|---|---|
| `src/hw/mod.rs` | The module's list of parts. |
| `src/hw/bus.rs` | The three small interfaces every reader asks through, and the made-up buses the tests use. |
| `src/hw/cpuid.rs` | Which processor this is. |
| `src/hw/intel.rs` | The Intel reader and its register list. |
| `src/hw/amd.rs` | The AMD reader and its register and address lists. |
| `src/hw/superio.rs` | The motherboard sensor chip reader and its chip list. |
| `src/hw/pawnio.rs` | Talking to the PawnIO driver; the shared locks; the built-in modules. |
| `src/hw/service.rs` | The Windows service: one pass a second, the status file, the log, when it stops, and the watchdog that ends a loop that stands still. |
| `src/hw/setup.rs` | What is installed, the states, set-up and removal behind Windows' permission prompt, and their sentences. |
| `src/hw/status.rs` | The status file's fields and layout number. |
| `src/hw/boards.rs` | Since Beta 0.21.0 itself, used on both systems: the record of sensor chips and boards, and what each input is called. |

**New: other**

| File | What it is |
|---|---|
| `packaging/windows/pawnio-modules.ps1` | Fetches the three PawnIO modules for a build, by size and SHA-256. |
| `assets/pawnio/LGPL-2.1.txt` | The modules' license text. |

**Modified: the app**

| File | What changed |
|---|---|
| `src/main.rs` | The service's start modes. |
| `src/app.rs` | The look at the service every 2 s, starting it, the set-up jobs and their messages. |
| `src/settings.rs` | The setting for the motherboard chip (`hw_board`, off). |
| `src/sampler.rs` | The table of what is missing and why; the service's readings in a sample; total power; the average clock; the hotter of the processor's two temperatures, and what holds the processor back, for everything that records them. |
| `src/sys/windows.rs` | Windows' sampler takes the service's readings; the Sensors rows. |
| `src/sys/linux.rs` | Linux fills the same table; the energy zone and the clock for power; the hottest core's own reading. |
| `src/tune.rs` | The Intel decoding takes any register reader; the energy zone by name; power between two readings; a PL2 below PL1 is refused. |
| `src/helper.rs` | Linux service: private status file, fans handed back, missing temperatures, power across sleep. |
| `src/pages/prefs.rs` | The Hardware sensors card. |
| `src/pages/cputune.rs`, `overview.rs`, `sensors.rs`, `stress.rs`, `overlay.rs`, `sessions.rs`, `tuning.rs`, `history.rs`, `mod.rs` | Pages say why a reading is missing, from the table; the processor's power limits; the overlay's processor lines on Windows; "hottest die" on AMD; a thermal zone named as the zone's. |
| `src/stress.rs`, `src/history.rs`, `src/sessions.rs` | The stress test's heat stop and the thermal history go by the hotter of the processor's reading and its hottest core's; history and sessions record a limiting thermal zone when the processor itself reports nothing. |
| `src/overlay.rs`, `src/shots.rs` | The overlay's lines; the pictures of the pages. |
| `src/diag.rs` | The self-test line and the test report's files for the service. |
| `src/nvtask.rs` | Its retry helper is now also used by the hardware service's set-up. |

**Modified: build and packaging**

| File | What changed |
|---|---|
| `build.rs` | Switches the modules on when all three files are there. |
| `Cargo.toml`, `Cargo.lock` | The version, and the Windows interfaces the service needs. |
| `.github/workflows/build.yml` | The Windows job fetches the modules before it tests and builds. |
| `.gitignore` | Keeps the module files out of the repository. |
| `tools/licenses.py`, `THIRD-PARTY-LICENSES.txt` | The modules' notice and license. |
| `packaging/windows/cinder.iss` | The uninstaller removes the service. |
| `packaging/windows/README.txt` | Says so. |

**Documents**

`docs/windows-driver/` (this folder), and `CHANGELOG.md`, `README.md`, `SUPPORT_MATRIX.md`, `TESTING.md` and
`RELEASE_PLAN.md` where they speak of this work.
