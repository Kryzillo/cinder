# Windows hardware access: design

For Cinder Beta 0.21.0 pre-release 1. Decided 2026-12-28. The owner chose PawnIO as the kernel driver; every other
choice below is the implementer's and is marked "(call)".

`audit.md` says what Cinder does today, `research.md` what the public sources say about drivers, signing and
registers.

## What this adds

On Windows, with PawnIO installed and Cinder's hardware service set up (both optional, both asked for):

- Processor: package temperature, a temperature for each core (Intel) or core complex die (AMD), package power from
  the processor's own energy counter, the temperature limit (Intel), the configured power limits PL1/PL2 and their
  time window (Intel, shown, not changed), what is holding the processor back (Intel), and the voltage each core
  requests (Intel, labelled as requested).
- Motherboard (opt-in, experimental): fan speeds and the sensor chip's board temperatures, on the Nuvoton and ITE
  chips listed in `support.md`.

Without the driver or the service Cinder runs exactly as before, and each page says which of the two is missing
instead of leaving a reading blank.

Nothing is written to hardware on Windows in this pre-release: no fan control, no power limits, no voltage. See
"Left out, and why".

## Parts

```
 cinder.exe (the app, a normal user)                      no rights, no driver access
      │  reads  %ProgramFiles%\Cinder\Hardware\status.json   (once a second)
      │  asks Windows to start the service (allowed to signed-in users; nothing else is)
      ▼
 Cinder hardware service  =  the same cinder.exe, copied to %ProgramFiles%\Cinder\Hardware, run by Windows'
      │                      service manager as SYSTEM with `--hw-service`
      │  the only program of Cinder's that opens PawnIO; takes no input from anyone
      ▼
 PawnIO (signed kernel driver, installed by the user from pawnio.eu) with three of its official signed modules:
      IntelMSR, AMDFamily17, LpcIO
```

- **App.** Pages, charts, history, alerts. It never opens the driver. It learns what the service read from the
  status file and what state everything is in from `hw::setup::found()` (a registry value and two small files).
- **Service.** Finds the processor (CPUID, no driver needed), loads the one PawnIO module that fits it, reads once a
  second and writes `status.json` by write-then-rename. It checks every 5 s whether any Cinder window is open in a
  user's session and stops itself after 15 s without one, so nothing runs as SYSTEM while Cinder is closed (call).
- **Driver.** PawnIO only runs modules its author signed. Cinder ships three of them unmodified (PawnIO.Modules
  release 0.2.12), embedded in cinder.exe at release-build time: CI fetches the release archive and checks its size
  and SHA-256 before unpacking; the files are not kept in the repository. A build without them says so and reads
  nothing.
- **How the service talks to it.** Directly: it opens the driver's device and sends its three control codes (load a
  module, run one of the module's functions, ask the version), the way LibreHardwareMonitor does; PawnIO's helper
  DLL is not used, so nothing is loaded from PawnIO's folder into a SYSTEM process (call). One handle per module.
  PawnIO older than 2.2.0 is refused with a sentence asking the user to update it. Of each module only the reading
  functions are ever called; the modules' write functions (`ioctl_write_msr`) appear nowhere in Cinder.

All decoding lives in `src/hw/{intel,amd,superio}.rs` over three small traits (`src/hw/bus.rs`: read a register of
one processor, read an AMD management-network address, read or write one byte port). The service implements the
traits over PawnIO; the tests implement them over made-up hardware. The Intel limit-reason and voltage decoding is
the code the Linux helper already uses (`tune.rs`), not a second copy.

## Security model

The kernel surface is PawnIO's, not Cinder's. What Cinder controls is who can reach it through Cinder.

1. **No input channel.** The service reads no file, pipe, socket or argument that a normal user can write. Its
   behaviour is fixed by its own program and by `config.json` in its administrators-only folder, written once by the
   elevated setup (one boolean: read the board's chip or not). An unprivileged process can do exactly two things to
   it: ask Windows to start it, and read its status file.
2. **Admin-only files.** Program, config, version note and status file sit in `%ProgramFiles%\Cinder\Hardware`,
   which only administrators and SYSTEM can write (the same rule the NVIDIA task follows). The status file is not
   put in `%ProgramData%`, where a user could create the folder first and redirect a SYSTEM write.
3. **Fixed operations.** The service asks the modules for a fixed list of registers (in `support.md`) and never for
   a register, address or port that came from outside its own code. The board reader only writes index, bank and
   configuration-key bytes to ports of a chip it has identified by exact ID; it never writes a chip's fan, mode,
   limit or alarm registers. Three reads are not pure reads, and all three are what every monitoring tool does:
   an AMD management-network read sets the processor's index register first; PawnIO's module walks the chip's
   logical devices to learn which ports it may hand out; and on Nuvoton chips one configuration bit that locks the
   monitoring ports is cleared if the firmware left it set (both reference implementations do; without it the
   chip does not answer).
4. **Coarse output.** Power is published as an average over one second, which is the rate Intel's guidance treats
   as safe to hand to unprivileged readers of the energy counter. The raw counter is never published.
5. **Service rights.** Demand-start; a signed-in user may start it and ask its state, only administrators may stop,
   change or delete it. The binary path is quoted. Its privileges are cut down to what it uses.
6. **Never silent.** Cinder does not download, bundle or install PawnIO. Setting the service up, updating it and
   removing it are buttons that bring up Windows' permission prompt; saying no leaves everything as it was.
7. **Windows' protections stay on.** Nothing here needs test signing, Secure Boot off or Memory Integrity off. If
   PawnIO does not load on a PC with those on, Cinder says so and reads nothing.

What this does not give (see `limits.md`): any administrator can still use PawnIO's modules directly, and some of
them allow writes Cinder never makes. cinder.exe itself is not code-signed, so the permission prompt shows an
unknown publisher.

## Reading rules

- A failed read is "no reading", never 0. A reading outside what the part can physically show is dropped.
- Energy counters are 32 bits: deltas wrap, and a pass longer than 5 s (sleep) gives no power for that pass.
- A per-core register is read with the thread pinned to that core, one logical processor per physical core.
- The AMD management network and the sensor chip's ports are shared with other tools, so the service holds the
  named locks those tools use (`Global\Access_PCI`, `Global\Access_ISABUS.HTP.Method`) for each batch, waits at
  most 10 ms for them and skips the pass otherwise.
- A voltage from a processor's request field is labelled "requested". AMD's is not shown: its encoding on AM5 is
  not confirmed.
- A board temperature is shown under the chip's own input name and never stands in for the processor's.
- A fan input with no signal reads 0, which the chip cannot tell from an empty header; it gets a row once it has
  been seen turning, as on Linux. A fan read that failed is "no reading", not 0.

## Availability

`sampler::Info` gains a table from reading to the reason it is missing (`health::Gap`: not available on this PC,
needs more rights, could not be read). Both systems fill it where they already know (`Sampler::new`). Pages ask the
table instead of testing which system they were built for, so "needs the hardware service" on Windows and "this
processor's sensor driver doesn't give one" on Linux come from the same place.

## Lifecycle

| Step | How |
|---|---|
| Install the driver | The user, from pawnio.eu (a button opens the page). |
| Set up the service | Settings → Hardware sensors → Set up…: one permission prompt; copies cinder.exe, registers and starts the service. |
| Detect versions | PawnIO's from its uninstall registry key; the service's from `version.txt`; the status file carries a layout number. |
| Start | The app asks Windows to start the service when it opens (no prompt). |
| Stop | The service stops itself 15 s after the last Cinder window closes; Windows stops it at shutdown. |
| Update | After a Cinder update the versions differ: the card offers "Update…" (one prompt). Until then the old service keeps reading if its layout number matches. |
| Remove | Settings → Remove (one prompt), and the uninstaller asks the same. Removing PawnIO is the user's, from Windows' apps list. |
| Failure | Any failure is a sentence in the status file's `errors`, shown on the card and in test reports; the app keeps working without readings. |

## Left out, and why

- **Fan control on Windows.** No Windows PC with a known sensor chip can be tested from here, and a fan left at a
  manual duty by a crashed service stays there. Read-only first; control only on chips that have been run.
- **Power limits (PL1/PL2) on Windows.** Needs a request channel into the service and a tested processor. The
  limits are shown.
- **AMD PBO limits and Curve Optimizer.** The commands are undocumented and their numbers differ between Ryzen
  generations; a wrong number runs a different command.
- **Voltage offsets, turbo ratios.** Undocumented or locked on current processors.
- **An in-house driver.** Needs an EV certificate, a Microsoft hardware account and, from 2027–2028, lab
  certification (`research.md`).
