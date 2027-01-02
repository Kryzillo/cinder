# Windows hardware access: design

For Cinder Beta 0.21.0 pre-release 1. Decided 2026-12-28 and brought in line with what was built on the same day. The
owner chose PawnIO as the kernel driver; every other choice below is the implementer's and is marked "(call)".

`audit.md` says what Cinder did before, `research.md` what the public sources say about drivers, signing and
registers. `README.md` in this folder says which document answers what.

Only the Intel processor readings have run on real Windows hardware, on one laptop. Every other Windows hardware path
is compiled and unit-tested against simulated hardware only (`testing.md`).

## What this adds

On Windows, with PawnIO installed and Cinder's hardware service set up (both optional, both asked for):

- Processor: package temperature, a temperature for each core (Intel), package power from the processor's own
  energy counter, the temperature limit (Intel), the power limits PL1 and PL2 with PL1's time window and the
  firmware's lock (Intel, shown, not changed), what is holding the processor back (Intel), and the voltage each
  core requests (Intel, labeled as requested). On AMD the service also reads each core complex die's temperature;
  the app shows the hottest of them as "hottest die" and does not list them one by one.
- Motherboard (opt-in, experimental): fan speeds, the sensor chip's board temperatures and, since Beta 0.21.0 itself, its
  voltages, on the Nuvoton and ITE chips listed in `support.md`.

Without the driver or the service Cinder runs as before, and each page says which of the two is missing instead of
leaving a reading blank.

Since Beta 0.21.2 case fans can be set on the Nuvoton chips, after a switch of its own ("Case fan control", below).
Nothing else is set on Windows through the driver: no power limit, no voltage. See "Left out, and why". Reading the sensor chip and AMD's temperature does write a few index and key bytes, and on
Nuvoton chips one bit that opens the lock on the sensor registers; `support.md` lists every one.

## Parts

```
 cinder.exe (the app, a normal user)                      no rights, no driver access
      │  reads  %ProgramFiles%\Cinder\Hardware\status.json   (every reading pass)
      │  asks Windows to start the service (signed-in users may start it and ask its state; no more)
      ▼
 Cinder hardware service  =  a copy of cinder.exe in %ProgramFiles%\Cinder\Hardware, run by Windows'
      │                      service manager as SYSTEM with `--hw-service`
      │  the only program of Cinder's that opens PawnIO; takes no input from anyone
      ▼
 PawnIO (signed kernel driver, installed by the user from pawnio.eu) with three of its official signed modules:
      IntelMSR, AMDFamily17, LpcIO
```

- **App.** Pages, charts, history, alerts. It never opens the driver. It takes the service's readings from the status
  file, and uses a document only when it has this version's layout number and is at most 3 s old
  (`src/hw/status.rs`: `LAYOUT`, `FRESH_S`). It learns what is installed from a registry value and three small
  files (the version note, the setting and the status file: `hw::setup::found`), every 2 s on a thread of its own
  (`src/app.rs`).
- **Service** (`src/hw/service.rs`). Finds the processor with CPUID, which needs no driver. Opens PawnIO and loads
  the one module that fits the processor, and LpcIO when the motherboard chip is switched on. Reads once a second
  and writes `status.json` whole: `status.tmp` first, then renamed over it. Each pass starts from an empty
  document, so nothing from the second before is written again. Every fifth pass it looks for a `cinder.exe` in a
  user's session (`window_open`, `looks`) and stops itself after 15 s without one (`stop_now`), so nothing runs as
  SYSTEM while no program of that name runs in a user's session (call). When PawnIO can't be opened it says why in
  the status file and tries again every 10 s (`try_again`). It keeps a small log beside the status file. A second
  thread, the watchdog, ends the process when the loop has stood still for two of its 10 s wake-ups in a row, or is
  still running 2 s after a stop: another program can keep one of the service's files busy, and a loop that waits
  inside such a write could not end itself (`watchdog`, `STUCK`, `STOP_MS`).
- **Driver.** PawnIO only runs modules its author signed. Cinder ships three of them unchanged (PawnIO.Modules
  release 0.2.12), built into cinder.exe at release-build time; `signing.md` says how. A build without them says
  "This build of Cinder has no PawnIO modules." (`service::NO_MODULES`) and reads nothing.
- **How the service talks to it** (`src/hw/pawnio.rs`). Directly: it opens the driver's device
  (`\\?\GLOBALROOT\Device\PawnIO`) and sends its three control codes (load a module, run one of the module's
  functions, ask the version), the way LibreHardwareMonitor does. PawnIO's helper DLL is not used, so nothing is
  loaded from PawnIO's folder into a SYSTEM process (call). One handle per module. PawnIO older than 2.2.0
  (`setup::MIN_DRIVER`) is refused with a sentence asking the user to update it. Of each module only these functions
  are called: `ioctl_read_msr`, `ioctl_read_smn`, `ioctl_select_slot`, `ioctl_find_bars`, `ioctl_pio_inb`,
  `ioctl_pio_outb`. The modules' register-writing function appears nowhere in Cinder; a test keeps it out.

All decoding lives in `src/hw/{intel,amd,superio}.rs` over three small traits (`src/hw/bus.rs`: read a register of
one processor, read an AMD management-network address, read or write one byte port). The service implements the
traits over PawnIO; the tests implement them over made-up hardware. The Intel limit-reason and voltage decoding is
the code the Linux helper already uses (`tune::msr_plan_for`, `tune::read_regs_with`), not a second copy.

## Security model

The kernel surface is PawnIO's, not Cinder's. What Cinder controls is who can reach it through Cinder.

1. **No input channel**, with one exception: with case fan control on, the service reads the tune file of the account
   that turned it on (rule 9). Otherwise it reads no file, pipe, socket or argument that a normal user can write. Windows
   passes it one fixed argument; start arguments from anyone else are ignored. Its behavior is fixed by its own
   program and by `config.json` in its folder, written by the elevated setup and read once as the service starts
   (read the board's chip or not, and the tune file's path; anything unreadable counts as "not"). What a normal user's
   program can still do to it, none of which gains rights: start it and ask whether it runs; read its files; keep
   it running (any program called `cinder.exe` in a user's session counts as a Cinder window); make it miss
   readings by holding the locks or the status file it shares; and hold up **Update…** and **Remove** by keeping
   its files open. It can't hold the service itself up for good by keeping one of those files busy: the watchdog
   ends a loop that stands still. `limits.md` has the list in full.
2. **Admin-only files.** Program, config, version note, status file and log sit in `%ProgramFiles%\Cinder\Hardware`,
   which only administrators and SYSTEM can write (the rule NVIDIA tuning's task follows). Everyone can read there.
   The status file is not put in `%ProgramData%`, where a user could create the folder first and redirect a SYSTEM
   write. The Program Files path is asked of Windows, not read from an environment variable
   (`nvtask::program_files`).
3. **Fixed operations.** The service asks the modules for a fixed list of registers (`support.md`:
   `INTEL_MSRS`, `AMD_MSRS`, `AMD_SMN`) and never for a register, address or port that came from outside its own
   code. Tests hold a full pass to those lists. The board reader only writes key, index, device-select and bank
   bytes, and never a chip's limit or alarm registers. A fan's mode and speed registers are written in one place
   (`superio::Chip::set_reg`), only with case fan control on. Before any chip is identified, the keys
   of both chip families, the id's two register numbers and the exits go to ports 0x2E and 0x2F: that is how a chip
   is identified. Everything after that, the device select and the monitoring ports, is written only for a chip
   whose id is on the list. Three reads are not pure reads, and all three are what monitoring tools do: an AMD
   management-network read sets the processor's index register first; PawnIO's module walks the chip's logical
   devices to learn which ports it may hand out; and on Nuvoton chips one configuration bit that locks the
   monitoring ports is cleared if the firmware left it set.
4. **Coarse output.** Power is published as an average over the time between two passes, normally one second and
   never less than 0.2 s, rounded to 0.1 W (`intel::Energy::watts`). The raw counter is never published.
5. **Service rights** (`src/hw/setup.rs`). Started on request, as SYSTEM, in a process of its own, with a quoted
   program path. A signed-in user may start it and ask whether it runs; only administrators and SYSTEM may stop,
   change or delete it (`SERVICE_SDDL`). Of SYSTEM's privileges it keeps one, the one for passing through folders
   (`SERVICE_PRIVILEGES`).
6. **Never silent.** Cinder does not bundle PawnIO. Its setup program has a box for it, ticked at first, that names it; left ticked, it
   downloads PawnIO's installer from its author's releases, and the elevated step (`src/extras.rs`) runs it only if its
   SHA-256 is the one noted there, from a folder only administrators can write in. A silent run, such as an update from
   inside Cinder, never does this. Setting the service up, updating it and removing it are buttons that bring up Windows' permission prompt; saying no leaves everything as it was. The
   modes behind them (`--hw-setup`, `--hw-setup board`, `--hw-remove`, `--hw-service`) are taken only when they are
   the whole command line. An elevated set-up or removal ends itself after 2 minutes, so that a file another
   program keeps busy can't leave a process with administrator rights waiting for ever.
7. **Windows' protections stay on.** Nothing here needs test signing, Secure Boot off or Memory Integrity off, and
   Cinder changes none of them. If PawnIO does not load on a PC with those on, Cinder says so and reads nothing.
8. **Shared buses.** The AMD management network and the sensor chip's ports are shared with other monitoring
   programs, so the service holds the named locks those programs use (`pawnio::PCI`, `pawnio::ISA`) around each
   batch. It waits at most 10 ms for a lock and skips that reading for the second otherwise.

9. **What a tune file can do.** With case fan control on, any program running as the account that turned it on can
   change that tune file, and so the fans. All it can say is a rule per header; every speed is held to 20 to 100%
   (`fans::MIN_PCT`), and 90 °C means 100% whatever the file says. The path is written by the elevated set-up, has to
   be a local `tune.json` (`service::fans_path`), and the service never writes to it.

What this does not give is in `limits.md`, "Outstanding security concerns".

## Reading rules

- A failed read is "no reading", never 0.
- A reading that can't be right is dropped where there is a line to draw: an AMD temperature of 125 °C or more
  (`amd::TOO_HOT_C`), a board temperature outside 1 to 124 °C, a board voltage whose byte is 0 or all ones, a requested
  voltage outside 0.2 to 2 V, a power of 1000 W or more. An Intel temperature has no such line: the processor marks
  each reading valid or not, and only a valid one is shown (the Linux kernel does the same).
- Without the processor's own temperature limit (TjMax) an Intel processor gets no temperatures. None is assumed.
- Energy counters are 32 bits: differences wrap. A stretch longer than 5 s (sleep) or shorter than 0.2 s gives no
  power for that pass.
- A per-core register is read with the thread tied to that core, one logical processor per physical core.
- A register that isn't there, or that the driver refuses, is asked once and not again. A busy bus ends the pass;
  the next one asks again.
- A pass that didn't get an answer to everything says so (`Status::cpu_missed`), and what it left empty is "no
  reading right now", not "this processor has none". What is settled is said as that: a processor whose registers
  give no temperature or no power at all (`cpu_no_temp`, `cpu_no_power`).
- A power limit that is configured and switched off says so (`pl1_on`, `pl2_on`).
- A board pass that was skipped, or that the chip didn't answer, gives each fan input "no reading", not an empty
  list (`Chip::no_reading`). On ITE chips other than the IT8688E a value is dropped when the register number it
  was asked under no longer reads back.
- A voltage from a processor's request field is labeled "requested". AMD's is not shown: its encoding on AM5 is
  not confirmed.
- A board temperature is shown under the chip's own input name and never stands in for the processor's. Where something
  says what the input measures, that stands before the chip's name for it.
- The service publishes board voltages as the chip's pin has them, by input number (`Status::board_volts`; the layout
  number is unchanged, so an older service's file is still read). What the board does to them is undone in the app,
  from `src/hw/boards.rs`, so that the record of boards can grow without a new set-up. An input without an entry
  there has no supply's name.
- A fan input with no signal reads 0, which the chip cannot tell from an empty header; it gets a row once it has
  been seen turning, as on Linux. A fan read that failed is "no reading", not 0.

## Availability

`sampler::Info` has a table from reading (`sampler::Reading`) to the reason it is missing (`health::Gap`: not
available on this PC, needs more rights, could not be read). Both systems fill it. Pages ask the table instead of
testing which system they were built for, so "needs the hardware service" on Windows and "this processor's sensor
driver doesn't give one" on Linux come from the same place.

## Case fan control

`src/hw/fans.rs` decides, once a second; `superio::Chip::{take, set, give_back}` do it; the service keeps the note.

- **Noted first.** Each header's mode and speed as the firmware had them are saved under
  `HKLM\SOFTWARE\CinderHardware` before the first write. Whatever ends the service, its next start gives the fans back
  from the note, before it touches any file.
- **Then on hold.** After such an end nothing is set until the tune file changes or is applied again, so that a tune
  that froze the PC isn't put back by itself.
- **Taken only from the firmware.** A header is taken only from one of the chip's automatic modes, with its fan turning
  and the processor's temperature known. A header at a fixed speed is left alone: it can't be told from one another
  program runs.
- **Given back** when the rule goes, the fan stands still for 10 s, the header can't be read for 10 s, something else
  changes it three times, the PC goes to sleep, or the service stops. The mode is written first and the old speed only once it
  took. If it doesn't take, the fan goes to full speed and is tried again every 10 s.
- **Restarts.** With case fan control on, Windows starts a failed service again after 1 s, 10 s, then 60 s.

## Lifecycle

| Step | How |
|---|---|
| Install the driver | The user, from pawnio.eu (the **Get PawnIO…** button opens the page), or the box in Cinder's setup program, which also sets up the service. |
| Set up the service | Settings → Hardware sensors → **Set up…**: one permission prompt; writes the setting, copies cinder.exe, registers and starts the service. |
| Detect versions | PawnIO's from its uninstall registry key; the service's from `version.txt`; the status file carries a layout number. The service also asks the driver its version when it opens it. |
| Start | The app asks Windows to start the service when it opens and after a set-up (no prompt), and at no other time. Not in safe mode. |
| Stop | The service stops itself 15 s after the last Cinder window closes; Windows stops it at shutdown; its watchdog ends it when its loop stands still. |
| Update | After a Cinder update the versions differ: the card offers **Update…** (one prompt). Until then the old service keeps reading if its layout number matches. |
| Motherboard chip, case fans | Two switches under Settings → Experimental Features, off at first. Once the service is set up the switch shows the service's own setting (`config.json`, the same for every account), and changing one sets the service up again (one prompt). |
| Remove | **Remove** on the card (one prompt), and the uninstaller asks the same. Removing PawnIO is the user's, from Windows' list of apps. |
| Failure | Any failure to read is a sentence in the status file's `errors`, shown on the card and in test reports; the app keeps working without those readings. A set-up or a start that fails goes into a log with the call and Windows' error code. |

`install.md` has the same for users, with every sentence the app shows.

## Left out, and why

- **Fan control on ITE chips, and fans that go on while Cinder is closed.** Left out of Beta 0.21.2. The first design
  left all fan control out until a chip had been run on a real board; the owner asked for it on 2026-12-29, so it is
  in, in beta and off by default.
- **Power limits (PL1/PL2) on Windows.** Needs a request channel into the service and a tested processor. The
  limits are shown.
- **AMD PBO limits and Curve Optimizer.** The commands are undocumented and their numbers differ between Ryzen
  generations; a wrong number runs a different command.
- **Voltage offsets, turbo ratios.** Undocumented or locked on current processors.
- **An in-house driver.** `signing.md` says what it would have needed.

## Where the code departs from the first design

The first version of this document was written before the code. These are the differences; the text above already
follows the code.

- "A reading outside what the part can physically show is dropped" does not hold for Intel temperatures. They go by
  the processor's valid mark alone.
- Power was to be "an average over one second". The code accepts any stretch from 0.2 s to 5 s between two reads.
  Passes are a second apart by the clock, so a shorter stretch only follows a pass that ran late.
- The status file and the log can be read by every user of the PC, not only by the one running Cinder
  (`limits.md`).
- A chip whose first search fails is not looked for again until the service starts again. A Nuvoton chip that was
  found and stops answering is looked for again, at most every 10 s and three times in a row; an ITE chip is not
  (`limits.md`).
- AMD's die temperatures were to be shown like Intel's core temperatures. The service reads and publishes them
  (`Status::ccd_temp_c`), but the app only shows the hottest of them (`sampler::hw_readings`).
- "Nothing runs as SYSTEM while Cinder is closed" holds only as far as the service can tell: it goes by a program's
  name, and any signed-in user can start it (`limits.md`, "Outstanding security concerns").
- The first design had no watchdog and no time limit on set-up and removal. Both were added when a review found
  that a program keeping one of the service's files busy could hold them up without end.
