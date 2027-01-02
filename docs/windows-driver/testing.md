# Windows hardware access: testing

For Cinder Beta 0.21.0 pre-release 1, written 2026-12-28. The counts in section 1 are of that version; what pre-release
3 added is under "Pre-release 3" at the end of that section and of "Results".

Two things are here: what the automated tests cover and what they can't show, and a plan for people who have real
hardware. What was actually run, and how it went, is in "Results" at the end.

Every Windows hardware path is compiled and unit-tested against simulated hardware. The Intel processor readings
have run on one real PC, a laptop ("Results" at the end); nothing else has run on real hardware.

## 1. What the automated tests cover

`cargo test` runs them; CI runs `cargo test --release --locked` on Linux and on Windows
(`.github/workflows/build.yml`). The numbers below are counts of `#[test]` in each file of this branch, taken with
`grep -c`.

**New code (`src/hw/`): 99 tests**

| File | Tests | What they are about |
|---|---|---|
| `intel.rs` | 23 | Which families are known; the readout width per model; temperatures from the limit and the readout; only the sensors CPUID reports are asked; no limit, no temperatures; units; power from two readings of a wrapping counter, never across a sleep, never over too short a stretch; a counter that reads zero; only a processor that is settled to give none is said to have no temperature or power; the Atoms without power; the limit register's fields; whether each limit is switched on; limit reasons and voltage by the Linux helper's decoding; a failed read is no reading; a missing register is asked once; a busy bus ends the pass; a pass that missed reads keeps its lists at their size and says so; a full pass asks only for listed registers. |
| `amd.rs` | 13 | Which families are known; Tctl's two ranges; the offsets by model name; a read of nothing or of all ones, and a network that isn't there; a die's valid mark; 125 °C or more dropped; a die that failed once is not written off; which dies exist is settled once; where each family and model keeps its dies; a busy network; power on processor 0; no energy counters, no asking; a full pass asks only for listed registers. |
| `superio.rs` | 26 | Each of the 13 chips found, named and read with only the allowed writes; fan and temperature decoding for both makers; six-input chips not asked for a seventh; ITE inputs read only when marked in use; unknown ids named and not read; empty ports; a monitoring device the firmware switched off; an address that can't be right; chips that must be left alone; a chip left in configuration mode; the lock bit cleared only when set; a chip that stops identifying; a chip that stops answering is found again when the caller allows and only then; a Nuvoton chip is searched for three times in a row and then left alone; an ITE chip is never searched for again; an ITE value read after something else moved the register number is no reading; a Nuvoton bank moved by something else between reads; an ITE bank that isn't 0; a port failure anywhere. |
| `pawnio.rs` | 12 | The shape of a request to the driver; names the driver would refuse are never sent; the control codes; the version number; an old driver told from a missing one; a refused register, a missing one and other failures kept apart; an answer only counts after success and at the size asked for; only this processor's module is picked; the shared locks' rules; the modules' register-writing function is named nowhere in Cinder; the modules are fetched by size and checksum before the build; a logical processor's place in its processor group. |
| `service.rs` | 12 | Only a true setting switches the board on; what counts as an open Cinder window; stopping 15 s after the last one, and never for not knowing; trying the driver again every 10 s; the text in Windows' Services list; a loop that stands still for two wake-ups in a row is stuck, one that woke late isn't; the watchdog writes no file, and a stop of the service's own is on the clock before its log line (both read from the source); cores and their logical processors from Windows' records; the status file written whole; the log's two small files. |
| `setup.rs` | 10 | Each state from what is found on the PC; only the four exact command lines are the service's; who may do what to the service; over-large files are not read; the order of set-up and removal; the quoted command line; the uninstaller's hook; a sentence for each way set-up or removal can stop; what a no at Windows' prompt leaves; a set-up or removal that a busy file holds up ends itself (read from the source). |
| `status.rs` | 2 | An old document, or one of another layout, is not used; missing readings are written as "none", and unknown fields are ignored. |
| `cpuid.rs` | 1 | Family and model worked out from CPUID's fields. |
| `bus.rs`, `mod.rs` | 0 | (The traits and the made-up buses the other tests use.) |

**Tests added to existing files: 30** (two more moved from `sys/linux.rs` to `sampler.rs`)

| File | Added | About |
|---|---|---|
| `sampler.rs` | 12 | Why readings are missing in each state of the service, and only what its document is without while it runs; the service's readings in a sample; finding the hardware again only when two looks agree; the processor's limit (Intel's own, a Ryzen's assumed); thermal zones kept apart from the processor's reasons; total power; the average clock; board rows. |
| `helper.rs` | 3 | Linux: the status file's owner and rights; a fan header whose speed can't be set; a fixed speed and a missing temperature. |
| `tune.rs` | 2 | Linux: the energy zone picked by name; power from two readings. |
| `sys/linux.rs` | 2 | Linux: missing readings say why; the stress test's heat limit. |
| `pages/prefs.rs` | 3 | The Settings card's words and its one action in every state; the motherboard switch shows what the service does once it is set up. |
| `stress.rs` | 1 | A processor test stops on the hotter of the whole processor's reading and its hottest core's. |
| `history.rs` | 1 | A thermal zone that limits while the processor itself reports nothing is recorded as the zone's. |
| `app.rs`, `diag.rs`, `pages/cputune.rs`, `pages/overlay.rs`, `pages/overview.rs`, `pages/sensors.rs` | 1 each | Set-up jobs and their messages; the test report; the pages following the service. |

All of `src/` has 904 `#[test]` on this branch, against 775 before this work (775 + 99 + 30).

Tests that were already there were extended as well, without changing these counts: among them what a fan card
says when the fans are missing for want of the service, and what the stress test says before it starts.

**Pre-release 3**: two more tests in `superio.rs` (28: Nuvoton's voltages doubled only where that chip halves them, the
clock battery only while its switch is on; ITE's only where the chip says it measures them, and none when measuring is
off) and seven in the new `boards.rs` (the record of chips and boards). The check that the reader writes only what is
allowed covers the new registers too.

## 2. What the simulated hardware proves, and what it doesn't

The readers never touch hardware directly. They ask through three small interfaces (`src/hw/bus.rs`). The service
puts PawnIO behind them; the tests put made-up hardware behind them:

- **Made-up registers** (`bus::fake`): a table of processor registers and management-network addresses that
  answers what the test put in, or fails the way the test says (missing, refused, busy).
- **A simulated sensor chip** (the `Sim` in `superio.rs`'s tests): it behaves like a Nuvoton or ITE chip as the
  references describe one. It answers only after its key, has configuration registers, a lock bit, banks and
  monitoring registers, and it **keeps a list of every byte written to it**. The tests check that list against
  the writes that are allowed.

**What this proves:**

- The arithmetic: given these register values, Cinder shows this temperature, power, speed, limit or voltage.
- The rules: a failed read is never a number; nothing outside the fixed lists is asked for; nothing but the allowed
  bytes is written to a chip; a chip that doesn't identify itself is not read.
- The decisions: which state the Settings card shows, when the service stops, what each failure says.

**What it does not prove:**

- That the references are right about a real processor or chip, or that a given board is wired the way they
  assume. The simulated chip was written from the same references as the reader; an error in them is in both.
- That PawnIO, its modules and Windows behave as their documentation and source say. The code that talks to
  Windows and to PawnIO (the Windows-only parts of `pawnio.rs`, `service.rs` and `setup.rs`: opening the driver,
  loading a module, the service's start and stop, its watchdog, the set-up behind the permission prompt and its
  time limit) is compiled for Windows and is not run by any automated test. For set-up, removal and the watchdog
  the tests check the order of the steps in the source text, not their effect.
- That each test catches the fault it was written for. The tests that came with the last two rounds of fixes were
  not run against the code as it was before those fixes; that they would fail there is by reading.
- Anything about timing on a real PC: other programs on the same ports, the firmware, sleep.
- That nothing odd happens to a real board when the chip is read.

Simulated results are not a hardware test, and nothing in Cinder's documents presents them as one.

## 3. Manual plan for people with real hardware

Every case is useful by itself. Only case C2 sets a fan speed; none sets a power limit or a voltage. Do only what you are
comfortable with, and never switch off a Windows protection for a test: if something doesn't work with Secure Boot
or Memory Integrity on, that is the result.

### Before each case

1. Write down: the processor, the motherboard's exact model and BIOS version, the Windows version, whether Memory
   Integrity is on (Windows Security → Device security → Core isolation), and which monitoring or fan programs are
   installed.
2. Have something to compare with. Best: the hardware monitor page of the PC's firmware (BIOS), photographed.
   Also good: another monitoring program you trust. Run it **after** Cinder, not at the same time, unless the case
   says otherwise.
3. Install PawnIO 2.2.0 or newer from https://pawnio.eu/ and this version of Cinder. In Cinder: **Settings →
   Hardware sensors → Set up…** (`install.md`).
4. After each case: **Settings → Troubleshooting → Create test report**.

### Case A: Intel desktop

| Step | Look at | Correct result |
|---|---|---|
| 1. Open Settings → Hardware sensors | The card | "Running", and "Processor: Intel thermal and energy registers." |
| 2. Let the PC idle for a minute | Overview and Sensors: processor temperature | Within a few degrees of the other program's package temperature at the same load. Never 0, never above the processor's limit. |
| 3. Tuning → Processor | Each thread's temperature | The two threads of one core show the same value. The values move with load. |
| 4. Same tab | The temperature limit | The processor's own (100 °C on most desktop models; the other program's "TjMax"). |
| 5. Idle, then a 1-minute all-core stress test | Processor power | Idle: a few watts to a few tens. Under load: close to the other program's "package power", and not above the boost limit for long. No reading in the first second is fine. |
| 6. Tuning → Processor, "The processor's own power limits" | Sustained power (PL1), boost power (PL2), time window, locked | The values the BIOS shows for the long and short power limits. A limit the BIOS shows as off has ", switched off" after its number. |
| 7. During the stress test | What is holding the processor back | Nothing, or "power limit" when the power sits at a limit, or heat when the temperature sits at the limit. Never a reason while idle and cool. |
| 8. Same tab | The "Requested voltage" column | Between about 0.6 and 1.5 V, moving with load, close to the other program's "VID". It is the requested voltage, not a measured one. |
| 9. Stress test with "Stop by itself at" a little above the idle temperature | The test | Ends as "Stopped for safety" within a few seconds of reaching it. |
| 10. Close Cinder, wait 20 seconds | Windows' Services list, "Cinder hardware sensors" | Stopped. Open Cinder: readings are back within a few seconds. |

### Case B: AMD desktop

| Step | Look at | Correct result |
|---|---|---|
| 1. The card | | "Running", and "Processor: AMD temperature (SMN) and energy registers." |
| 2. Idle, then load | Processor temperature | Close to the other program's "CPU (Tctl/Tdie)". On a Ryzen 1600X, 1700X, 1800X, 2700X or an older Threadripper: the lower of the two (Tdie). |
| 3. Create a test report and open `hardware-status.json` in it | `ccd_temp_c` | The app shows only the hottest die (Overview, "CPU hottest die"); the file has them all. As many values as the processor has core complex dies (one on most desktop models up to 8 cores, two on 12 and 16 cores), each around the processor temperature, and the hottest equal to what Overview shows. |
| 4. Load | Processor power | Close to the other program's "CPU package power". |
| 5. Tuning → Processor | Temperature limit | Shown as an assumption, not as the processor's own. |
| 6. Same tab | Core voltage, power limits, limit reasons | Not shown, with a sentence that says this processor doesn't give them. Never a zero. |
| 7. Steps 9 and 10 of case A | | The same. |

Please name the exact processor: the die temperatures sit at different places for each generation.

### Case C: a motherboard with a listed chip (one run per chip family)

Nuvoton: NCT6791D, NCT6792D, NCT6793D, NCT6795D, NCT6796D, NCT6797D, NCT6798D, NCT6799D. ITE: IT8620E, IT8628E,
IT8686E, IT8688E, IT8689E. This is the part marked experimental.

| Step | Look at | Correct result |
|---|---|---|
| 1. In the firmware's hardware monitor page, before starting Windows | Each fan's speed, each board temperature | Photograph it. |
| 2. Close the board maker's fan program and any other fan-control program | | |
| 3. Switch on "Motherboard sensors" under Settings → Experimental Features, say yes to Windows | The card | "Motherboard:" followed by the chip's name, for example "Nuvoton NCT6798D". |
| 4. Sensors page, "Motherboard (chip)" | Fans | One row for each fan that is plugged in and turning, at about the speed the firmware showed (fans vary by a few percent). No rows for empty headers. No row that jumps to impossible speeds. |
| 5. Same | Temperatures | Nuvoton: SYSTIN, CPUTIN, AUXTIN0 to AUXTIN3, each either a believable temperature or absent. ITE: "Temperature 1" to "Temperature 6". CPUTIN can be wrong on some boards; say what it shows. |
| 5a. Same, "Voltages · measured" | Voltages | +3.3V and standby (Nuvoton; on most ITE chips standby only) within a few percent of 3.3 V, the clock battery about 3 V. On a board in Cinder's list +12V and +5V too, close to the firmware's page. On any other board "Voltage N", which may be a fraction of the supply. Please send the firmware's voltages with the report. |
| 6. Overview and Performance | Case fans | The same speeds as on Sensors. |
| 7. Leave it for 10 minutes, with some load in between | Fans, by ear and on screen | The fans behave as they always do. This switch sets no fan speed. |
| 8. Close Cinder, wait 20 seconds, restart the PC into the firmware | The hardware monitor page | As in step 1. Fan settings unchanged. |
| 9. If the PC also runs Linux | `sensors` | The same fans and temperatures as Cinder showed on Windows. |

If the card names a chip Cinder doesn't know, or says anything else, the sentence and the test report are the
result. If a fan ever behaves oddly: switch the option off, restart, and report it.

### Case C2: case fan control (Nuvoton only)

Only after case C went well, and only on a case fan, never a pump or the processor's cooler. The steps are in
[TESTING.md](../../TESTING.md) under "Case fans (Windows)". Please send a test report made while a fan is under
Cinder's control: `hardware-status.json` and the service's log in it say which registers took.

### Case D: laptop

| Step | Look at | Correct result |
|---|---|---|
| 1. Case A or B, steps 1 to 8 | Processor readings | The same. On a laptop the limits shown can differ from the ones in force; note what another program shows. |
| 2. Optional: switch the motherboard option on | The card | Usually "Motherboard: No sensor chip found." or "A chip Cinder doesn't know (id …)." Fans, keyboard and battery behave as before. |
| 3. On battery, idle, Cinder open for 15 minutes, once with the service running and once after **Remove** | Battery drain | Report both. The service reads every core every second. |
| 4. Close the lid, open it again | Readings | Back within a few seconds. No absurd power figure after waking. |

### Case E: virtual machine

| Step | Look at | Correct result |
|---|---|---|
| 1. Install PawnIO and set the service up in the VM | The card, every page | Cinder keeps working. A reading that can't be read is absent with a sentence; the card may say that the processor's registers "give no temperature and no power on this processor". Never 0 °C, 0 W or an invented figure. |
| 2. Create a test report | | Say which virtual machine software it was. |

### Case F: PawnIO missing or old

| Step | Look at | Correct result |
|---|---|---|
| 1. A PC without PawnIO | The card; Overview, Sensors, Tuning → Processor, Stress test | "PawnIO isn't installed" and the **Get PawnIO…** button. The pages say that the reading needs PawnIO and Cinder's service. Everything else works as in the last version. |
| 2. Install a PawnIO older than 2.2.0 | The card | "PawnIO … is too old". |
| 3. With the service set up and running, uninstall PawnIO (close Cinder first), open Cinder | The card | "PawnIO isn't installed". No crash, no stuck page. |

### Case G: Memory Integrity on

Only on a PC where it is on already, or where you choose to switch it **on**. Never switch it off for this.

| Step | Look at | Correct result |
|---|---|---|
| 1. Install PawnIO | Its installer | Whether it installs, and whether Windows shows a message about the driver. |
| 2. Set up Cinder's service | The card | Either "Running" with readings, or "Running, with a problem" with a sentence. Both are results. Which one is not known yet. |

### Case H: another monitoring program at the same time

| Step | Look at | Correct result |
|---|---|---|
| 1. Run Cinder and another monitoring program together for 10 minutes | Processor temperature (AMD), fans and board temperatures | Cinder may show no reading for a second now and then. It must never show a wrong figure: a temperature that jumps, a fan at an impossible speed. Name the other program and its version. |

Do not do this with a program that controls fans.

### Case I: sleep and wake

| Step | Look at | Correct result |
|---|---|---|
| 1. With Cinder open, let the PC sleep for a minute and wake it | Processor readings | Back within a few seconds. |
| 2. Performance, processor power | The graph across the sleep | A gap. No spike. |
| 3. With the motherboard option on | Fans and board temperatures | Back within a few seconds; on a Nuvoton chip after half a minute at the latest (the service looks for the chip again up to three times, ten seconds apart). Until then each fan shows no reading, not an old value and not 0. If they stay away, that is a fault: please report it with the test report, and say whether closing Cinder for a quarter of a minute and opening it again brought them back. |

### Case J: update, change and removal

| Step | Look at | Correct result |
|---|---|---|
| 1. Click **Set up…** and say no at Windows' prompt | The message | "Windows didn't get permission, so the hardware service isn't set up." Nothing in `C:\Program Files\Cinder`. |
| 2. Set up, then install a newer Cinder | The card | "Set up by another version of Cinder". Readings continue. **Update…** and yes: "Running". |
| 3. Click **Update…** and say no | The message | "Windows didn't get permission, so the hardware service stays as it was." Readings continue. |
| 4. Change the motherboard switch and say no | The message; the switch | The same message. The switch shows what the service still does. |
| 5. Under an account that is not an administrator's | Prompts; readings | Windows asks for an administrator's password. After set-up the readings work for that account without any prompt. |
| 6. **Remove**, yes | Program Files; Windows' Services list | `C:\Program Files\Cinder\Hardware` is gone, "Cinder hardware sensors" is gone, PawnIO is still installed. |

### Case K: uninstalling Cinder

| Step | Look at | Correct result |
|---|---|---|
| 1. With the service set up, uninstall Cinder from Windows' Settings; say yes to the prompt | Program Files; Services list; installed apps | The service and its folder are gone. PawnIO is still installed. |
| 2. The same, saying no to the prompt | | Cinder is gone, the service is still there. The three commands in `install.md` remove it. |
| 3. A portable copy: **Remove** in Settings, then delete the folder | | Nothing of Cinder's left in Program Files or the Services list. |

### What to send back

For each case:

- the test report (the zip from **Create test report**). It holds the service's status file and log.
- the notes from "Before each case",
- for each reading you compared: what Cinder showed, what the firmware or the other program showed, and when,
- photos or screenshots of the firmware's page and of Cinder's Sensors page,
- anything that looked wrong, in your own words, even if you are not sure.

## Results

What was actually run, on 28 December 2026. The automated tests ran on the commit `d18c452` of the work branch, and GitHub's build on `29bd8ee`, which differs
from it in one line of one test. The
run of the service in a virtual machine was made on `4b46930`, one commit earlier; the changes between the two are
the wording of a few sentences, one line the service writes to its log, and a label on the Processor tab. Only the
last part, "One real PC", is a run on real Windows hardware.

### Automated tests

| Where | What | Result |
|---|---|---|
| Linux build machine | `cargo test`, debug | 810 passed, 0 failed, 33 ignored; helper program: 64 passed, 0 failed |
| Linux build machine | `cargo test --release --locked` (what CI runs) | The same counts |
| Linux build machine | `cargo clippy`, Linux and Windows targets | Both finish; no warning in `src/hw`, and none added elsewhere (18 and 16 older ones remain in files this work did not write) |
| Linux build machine | Windows release build (`x86_64-pc-windows-gnu`) with the three PawnIO modules built in | Builds |
| Windows 11 virtual machine | The Windows build of the unit tests | 725 passed, 0 failed, 16 ignored |

The tests of the readers run against made-up registers and a made-up sensor chip (section 2 says what that proves).
### GitHub's build

The workflow that releases are made from, started by hand on the branch (no tag, so no release was made).

| Job | What | Result |
|---|---|---|
| Linux (ubuntu-22.04) | Tests in release mode, build, glibc check, license notices, self-test, package | 810 passed, 0 failed; helper program: 64 passed; all steps finished |
| Windows (windows-2022, MSVC) | The step that fetches PawnIO's modules | The archive matched its SHA-256; the three modules were unpacked (AMDFamily17 10,652 bytes, IntelMSR 5,452, LpcIO 18,076) |
| Windows (windows-2022, MSVC) | Tests in release mode | 725 passed, 0 failed, 16 ignored |
| Windows (windows-2022, MSVC) | Build, the check that no Visual C++ runtime is needed, self-test, package | All finished. GitHub's machine has no PawnIO, and the self-test said so: "PawnIO isn't installed. Get it from pawnio.eu and install it, then come back here to set up Cinder's service." |

The first run of this build, on the commit before, failed one Windows test and passed the other 724: a test that
reads the service's source looked for Unix line ends, and GitHub's Windows machine checks the source out with
Windows ones. The test was at fault, not the service; it now ignores the difference. The Windows tests run in the
virtual machine had been built from a checkout with Unix line ends, which is why they did not show it.

### The service against a real PawnIO, in a virtual machine

Windows 11 Enterprise (build 26300) in a virtual machine, Secure Boot on, Memory Integrity on. The machine has no
real processor registers, no sensor chip and no fans, so **no reading was produced or checked**. What this run shows
is the driver conversation and the service's life, nothing about any value.

PawnIO 2.2.0 came from its author's release page; the installer's size (3,410,960 bytes), SHA-256 and signature
were checked before it ran. The modules archive (PawnIO.Modules 0.2.12, 83,556 bytes) matched the SHA-256 written
in `packaging/windows/pawnio-modules.ps1`.

| Step | What happened |
|---|---|
| Install PawnIO with Secure Boot and Memory Integrity on | Installed; Windows loaded the driver. Its version in the registry reads "2.2.0.0". |
| Set-up (the elevated step, run from an administrator's session) | Finished. The service is registered to start on request, as SYSTEM, with its path in quotes and the one fixed argument, the rules from `SERVICE_SDDL`, and one privilege kept. Normal users can read its folder and not write it. |
| Set-up again over an existing service | Finished; the service was stopped, replaced and started. |
| The service's first start | Opened PawnIO, read its version (2.2.0), loaded PawnIO's Intel module, wrote the status file each second. |
| No Cinder window open | The service stopped itself 15 s after starting. |
| Cinder opened as a normal user (not elevated) | The app started the service without a prompt; it stayed up while the window was open. |
| A processor whose registers give nothing (the virtual machine's) | The card says "Processor: Intel thermal and energy registers, which give no temperature and no power on this processor." The self-test lists each missing reading with its reason. |
| Motherboard chip switched on (set-up again, elevated) | PawnIO's port module loaded; "Motherboard: No sensor chip found." (there is none). |
| "Set up…" clicked in the window, No at Windows' prompt | The prompt showed "cinder.exe", publisher unknown. After No: "Windows didn't get permission, so the hardware service isn't set up."; nothing was installed. |
| PawnIO uninstalled while the service was set up | The service ran and reported "PawnIO isn't installed, or Windows hasn't loaded it."; the card said "PawnIO isn't installed" with "Get PawnIO…" and "Remove". |
| PawnIO installed again while Cinder was open | The service found it within its 10 s retry and the card went back to "Running". |
| Trying to disable PawnIO while the service had it open | Windows refused. PawnIO can't be updated or removed until Cinder is closed (the card says so). |
| Removal (elevated) while Cinder was open | The service and its folder were gone; the card went back to "Not set up". |
| GitHub's installer, set-up, then Cinder's uninstaller (GitHub's build of `aacea2a`, from an administrator's session) | The uninstaller removed the service and its folder with the app; PawnIO stayed. The uninstaller's own permission prompt, which a normal session gets, was not seen. |

A first run of an earlier commit on the same machine found three defects, which were fixed before the run above: a
processor that gives nothing got no explanation, one of the chip's notes was not a sentence, and nothing told the
user that PawnIO can't be removed while the service runs.

### One real PC: an Intel laptop

An MSI Raider GE67HX laptop: Intel Core i7-12800HX (8 performance and 8 efficiency cores, 24 threads), Intel
graphics only, Windows 11 Home (build 26300), Secure Boot on, Memory Integrity off, on mains power. GitHub's
Windows build of `29bd8ee` (the portable zip), run from a folder of its own next to an installed Cinder Beta 0.20.0.
It is one PC: it says nothing about other Intel models, about AMD, or about any sensor chip.

| Step | What happened |
|---|---|
| Self-test without PawnIO | Passed; the readings were listed as missing with "Needs PawnIO…", and "PawnIO isn't installed." |
| PawnIO 2.2.0 installed (same installer, checksum and signature checked on the laptop) | Installed; Windows loaded the driver. |
| Set-up, from an administrator's session | Finished; the service started, opened PawnIO 2.2.0 and wrote readings from its first second. |
| Package power | 23 to 25 W idle, 28 to 34 W under a light load, back to 23 W after. Next to each sample, Windows' own energy meter for the package (the `Energy Meter(RAPL_Package0_PKG)` counter) read within 1.5 W of it in all 17 samples (within 1 W in 16; the two are not read at the same instant). |
| Package and core temperatures | Package 65 to 76 °C, cores 58 to 76 °C; they rose under load and fell after. The two threads of a performance core carry the same value, as designed. The temperature limit read 100 °C. There was nothing independent to compare the temperatures with: the laptop's ACPI thermal zone stood at 71.1 °C throughout. |
| Requested core voltages | 0.75 to 0.86 V idle, 1.25 to 1.31 V under load. Plausible; not compared with anything. |
| Power limits | PL1 200 W and PL2 200 W, both switched on, 56 s window, not locked. Not compared with anything; whether a second copy of the limits is the one in force on this laptop is not known. |
| What holds the processor back | Nothing, in every sample. A case where something does was not produced. |
| Self-test with the service running | Passed; processor temperature, hottest core and power had readings, and the service line read "Running. Processor: Intel thermal and energy registers." |
| The motherboard chip | Left switched off on purpose: a laptop has an embedded controller, not one of the chips Cinder reads. |

**Full load and sleep**, the same day. All 24 threads were loaded for 75 s by 22 busy programs of high priority.

| Step | What happened |
|---|---|
| Full load, GitHub's build of `29bd8ee` | **Two defects.** The busy programs kept the service off the processor. It wrote one more status, with a package power of 819.3 W where Windows' meter read 72 W, and after 30 s its own watchdog ended it as stuck (Windows logged "the timeout period expired"). The temperature (95 °C) and "held back by heat" in that status were right. |
| The cause | The time between two passes was counted from each pass's start, but the energy counter is read after the cores' temperatures, each of which waits for its own core. With the service starved, about 10 s of energy was divided by 1 s. The watchdog cannot tell a starved loop from a stuck one. |
| The fixes (`fe542d1`) | Power is counted between the two reads of the counter, and a read that itself took over 20 ms gives no figure. The service runs at high priority, ahead of ordinary programs. A test replays the laptop's case. |
| Full load again, a build of `fe542d1` made on the Linux build machine | The service stayed up; its status was 2 to 7 s old when looked at (1 to 2 s when idle). Package power fell from 95 to 67 W as the laptop throttled; Windows' meter read within 3.1 W of it in all 15 samples that had a figure. Two samples had no power figure (a slow read, left out as designed). Package 94 to 96 °C against a limit of 100 °C, and "held back by heat" in every sample under load, none before or after. Requested core voltages 0.93 to 1.04 V. |
| Sleep (Modern Standby, the only kind this laptop has) for about two minutes, woken by a timer | The same service process was running afterwards, with no error, no restart and a fresh status each second. The first status after waking was not seen. |

**The installer and the window**, the same day, with GitHub's build of `aacea2a` and then a build of the fix below.

| Step | What happened |
|---|---|
| GitHub's installer run over an installed Cinder Beta 0.20.0 | It closed the open window and installed; one entry in Windows' list of programs, version 0.21.0-pre.1. |
| The window, in safe mode (which this laptop was in) | The cards said "See Settings", and Settings said "Cinder doesn't start the service in safe mode". As designed. |
| "Try normal mode" | **A defect, and not a new one**: Cinder crashed at start inside Intel's Vulkan driver (igvk64.dll 30.0.101.1994, access violation), as Beta 0.20.0 had on this laptop, which is why it was in safe mode. |
| The fix | On Windows Cinder passes over Intel's Vulkan driver when it chooses what to draw with; every other choice is as before. |
| Normal mode with the fix | Started, drawing with "Intel(R) UHD Graphics (Dx12, IntegratedGpu)". The app started the service by itself, with no prompt. Overview showed the processor's temperature and power, Sensors listed them, and Tuning → Processor listed each core's temperature and requested voltage, the limit ("limit 100 °C · 41 °C to spare") and "Held back by: Nothing right now". |

Still not done on the laptop: Memory Integrity on, a load at ordinary priority that reaches full power, and
hibernation.

One thing this run showed that the design did not know: Windows itself offers the package's power on this laptop
through its energy meter counters, without any driver.

### One tester's PC: an AMD desktop (2027-01-01)

From a test report of Beta 0.21.5: Ryzen 5 5600, Gigabyte B550M AORUS PRO-P, GeForce RTX 4060, Windows 11 Home, PawnIO
2.2.0. The self-test passed and the service reported no errors.

- Processor: temperature 67 to 82 °C, its die 63 to 67 °C, power 29 to 54 W. Believable, not compared with another program.
- Motherboard (ITE IT8688E): six temperatures, nine voltages and four running fans. One temperature follows the processor's.
  Not compared with another program.
- Graphics card: NVIDIA's driver gave no power reading. Beta 0.21.7 also asks for the driver's two other power readings;
  whether this card has those isn't known yet.
- One of Windows' thermal zones gave a reason to limit for hours while the processor ran at full clock. Beta 0.21.7 goes by
  the zones' limits as well, and logs what they say.

### Pre-release 3

- **The Linux PC** (ASUS TUF GAMING Z690-PLUS WIFI D4, Nuvoton NCT6798D, kernel 7.3.9): every row of the sensor chip
  was compared with its file in `/sys`: 7 fans, 15 voltages, 12 temperatures. +5V 5.040 V, +12V 12.096 V, 3VCC 3.296 V,
  3VSB 3.360 V, VBAT 3.184 V, memory 1.344 V, SYSTIN 28 °C, CPUTIN 36.5 °C. AUXTIN4 (127) and the three PCH inputs (0)
  gave no reading. This shows that the values match Linux's, not that the supply names are right. It says nothing about
  Cinder's own reader for Windows.
- **The Intel laptop** (board MS-1545): the unit tests for this area ran there, 161 passed. Its service was
  pre-release 2's, with the motherboard switch off, so no chip was looked for or read.
- **Voltages on Windows**: simulated chips only.

### Beta 0.21.2: case fan control

Builds of the source on 2026-12-29. **No fan has been set on a real board.**

- Automatic tests: 960 for Cinder and 64 for the Linux service on Linux, 863 on Windows. The new ones run the fan code
  against a simulated chip, make every port operation of a take-over and a hand-back fail in turn, and compare which
  headers count as fan outputs with the Linux driver's own code, for all 8 Nuvoton chips.
- In the Windows 11 virtual machine, which has no sensor chip, with a made-up note of a fan under Cinder's control: set-up with
  fan control; a set-up that a held file stops leaves the old setting; the killed service was running again within 5
  seconds, kept the note, and stopped for good once no Cinder window was open; removal took the service, its folder and the note
  away and said that a fan wasn't given back; the uninstaller, started from Cinder's Settings, showed the same as a
  warning. The switch, its permission prompt and the Case fans tab were looked at on the screen.

### Not run

- Case C2, and with it every write to a fan register of a real chip.
- Anything else on real hardware: no sensor chip, no fan, no AMD processor, no other Intel model, no desktop.
- The cases of section 3 (A to K), except the parts of E, F, G and J that the table above covers.
- Before Beta 0.21.2, clicking Yes at Windows' prompt from the window: set-up and removal were run directly from an
  administrator's session, which is the same program the prompt starts.
- Updating from an older Cinder's service (both builds had the same version). Done since on the laptop, 0.21.0 to 0.21.2.
- The watchdog, the 2-minute limit, a busy shared lock, sleep and wake, another monitoring program at the same time.
- Pre-release 1's Linux changes on real hardware: the helper's fixes are unit-tested against a made-up system only, and
  the changed helper was not installed or run.
