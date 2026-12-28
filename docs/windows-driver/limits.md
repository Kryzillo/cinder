# Windows hardware access: known limits

For Cinder Beta 0.21.0 pre-release 1, written 2026-12-28 against the code of that day. Where the code changes
afterwards, this list has to be checked against it again.

Three kinds of limit are collected here: what the code itself marks as a known limit (its `shortcut:` comments), what
the reference notes behind the code could not confirm or found two sources disagreeing on, and what follows from how
the parts work. Each names the file it comes from. The security concerns have their own section, and the
recommended next steps are at the end.

## 1. Nothing has run on real Windows hardware

Every Windows hardware path, from opening PawnIO to the last register, is compiled and unit-tested against simulated
hardware. None of it has run on a PC with a real processor's registers, a real sensor chip or real fans: no such
Windows PC can be reached. The automated tests prove that the code does what the references say. They cannot prove
that the references are right for a given PC, or that a real chip behaves like the simulated one (`testing.md`).

So a wrong figure on a real PC is possible in every reading below, and reading a sensor chip on a board nobody has
tried carries a risk that can't be ruled out from here. That is why the motherboard chip is off until switched on
and marked experimental.

## 2. Processors

### Both makers

- **PCs with more than one processor socket.** Only the first processor's package readings are read. Intel: the
  package's temperature, power, power limits and temperature limit are asked on the first core only; each core's
  own temperature and voltage is read on every core of every socket (`src/hw/intel.rs`, two `shortcut:` comments).
  AMD: power is read on logical processor 0, and temperatures through the first host bridge, so a second socket's
  are missed (`src/hw/amd.rs`, two `shortcut:` comments). On Linux the energy counter is the first socket's too
  (`tune::energy_zone`, `shortcut:`).
- **Power takes two passes.** The first reading of the energy counter gives no power. A stretch under 0.2 s or over
  5 s between two reads gives none either, and so does a result of 1000 W or more (`intel::Energy::watts`, used
  for AMD as well). Power is rounded to 0.1 W.
- **Sleep.** The 5 s rule is there so that no power is worked out across a sleep. It relies on the service's clock
  counting the time asleep. Whether it does on Windows was not verified. If it does not, a counter that started
  over during the sleep is caught only by the 1000 W line.
- **Every core is asked every second.** The service's thread moves to each physical core in turn to read it, which
  wakes an idle core for a moment. On a laptop this may show in idle power; not measured. (The Linux service has the
  same limit: `src/helper.rs`, `shortcut:`.)
- **A register that is missing or refused is asked once.** If a read fails for that reason on the first try, the
  reading stays away until the service starts again (`intel::Asker`).
- **Total power and AMD's built-in graphics.** Graphics that the processor's own name mentions are taken to be part
  of the processor, so their power is not added a second time. This goes by name only, and no Windows PC with AMD
  built-in graphics has been looked at. Built-in graphics the name doesn't mention (a desktop Ryzen 7000's) are not
  recognised, and where AMD's driver reports their power the total counts it beside the processor's
  (`sampler::apu_graphics`, `shortcut:`).
- **"Hottest core"** is the hottest of the package, core and die readings, not of the cores alone, because a
  processor stress test stops on this one figure (`src/sys/linux.rs`, `shortcut:`; the Windows figure is made the
  same way in `sampler::hw_readings`).

### Intel

- **Family 6 only.** Newer families (18 and 19) get nothing until someone has looked at their registers
  (`Intel::new`).
- **No temperature limit, no temperatures.** If the processor doesn't give TjMax, no temperature is shown. Other
  tools assume 100 °C there; Cinder does not.
- **Temperatures are not range-checked.** A reading the processor marks valid is shown as it is, as the Linux
  kernel does (`intel::temp`). The readout width per model is the kernel's table; the references did not agree on
  one mask for all models, and the kernel's was followed.
- **One temperature limit for all cores**, read on the first core. A processor that gave its two kinds of core
  different limits would show the first one's for all (`intel.rs`, `shortcut:`).
- **Power limits that are switched off still show.** The bits that say whether PL1 and PL2 are switched on are not
  published, so a limit that is configured but off looks like one in force (`intel::limits`, `shortcut:`). PL2's
  time window, PL4 and the memory-mapped copy of the limits that some laptops use are not read, so the limit in
  force on such a laptop can differ from the one shown.
- **Fixed model lists** for the detailed limit reasons and for the requested voltage (`tune::PERF_LIMIT_MODELS`,
  `tune::VOLTAGE_MODELS`, both `shortcut:`). A model that is not on them shows less; `support.md` has the lists.
- **The voltage is a request, in an encoding the references could not confirm from a primary source.** It is the
  field every monitoring tool reads (1/8192 V per step). It is labelled "requested", and values outside 0.2 to 2 V
  are dropped. It is not what a voltmeter would show.
- **The bit layout of the limit-reasons register** (0x64F) was not confirmed from a primary source for every model
  on the list.
- **Six Atom models get no power and no power limits** (`intel::NO_RAPL`): the references disagree on their units.
- **Limit reasons are a look once a second** at what holds the processor back at that moment. A short burst between
  two looks is missed, and there is no count of how long (Linux has the kernel's counters for that).

### AMD

- **Families 17h, 19h and 1Ah only**; Hygon's processors and AMD's older ones get nothing (`Amd::new`).
- **Models that are not in the die table show one temperature** (`amd::CCDS`). Where the kernel and
  LibreHardwareMonitor disagree, the kernel was followed: family 19h models 40h to 4Fh read their dies where the
  kernel looks; family 1Ah models 20h to 2Fh get no die temperatures (LibreHardwareMonitor reads 16 there); and a
  model number is only matched together with its family.
- **One node only.** PawnIO's module reads through the first host bridge. A Threadripper or EPYC with more shows
  the first node's temperatures (`amd.rs`, `shortcut:`). That the first host bridge is node 0 on such systems was
  not confirmed.
- **No temperature limit from the processor.** The app assumes what is typical of the kind and marks it as an
  assumption.
- **Die temperatures are not listed.** The service reads each core complex die's temperature and writes it to its
  status file, but the app only takes the hottest of them into its "hottest" figure (`sampler::hw_readings`). On
  Linux the Sensors page lists them, because it lists everything the kernel's driver gives.
- **125 °C or more is dropped.** The management network is read through a pair of registers shared with other
  programs; one that doesn't take the shared lock can leave a wrong number behind. The line is
  LibreHardwareMonitor's (`amd::TOO_HOT_C`). A temperature below 0 °C is shown as 0, as the kernel does.
- **A missing register.** Which error PawnIO gives for a register the processor doesn't have was not confirmed; the
  two it may be are both taken to mean "not there" (`src/hw/pawnio.rs`).
- **No core voltage, no power limits, no limit reasons** (`support.md`).

## 3. Motherboard sensor chip

- **Experimental and off by default.** No chip on the list has been read by this code on a real board.
- **Thirteen chips, by exact id** (`superio::SUPPORTED`). Ids the references disagree about (0xD806, 0xD42A, 0xC913)
  are treated as unknown chips and not read. Where the references disagree on the number of fan inputs (NCT6796D,
  IT8620E) the smaller number is read. The IT8688E is not known to the mainline Linux kernel; it is on the list from
  the other two references (an out-of-tree Linux driver and LibreHardwareMonitor).
- **The first chip only**, at ports 0x2E and 0x2F. Boards with a second chip at 0x4E show the first.
- **A chip that gives an address the released PawnIO module can't hand out is not read.** The module in release
  0.2.12 accepts an address whose low three bits are 0 or 5. One NCT6799D board is known to report another value
  (0x207). The module's newer source handles it, but that is not in a release, and Cinder ships the release
  unchanged. Cinder says "…: it gives an address Cinder can't use (0x….)" (`superio::base`).
- **The chip is looked for once in each run of the service.** If the search fails, even for a passing reason, the
  board stays without readings until the service starts again, which is the next time Cinder is opened after it was
  closed for 15 s (`service::Hw::pass`).
- **After sleep, a Nuvoton chip may stop answering.** The firmware of some boards closes the lock on the chip's
  monitoring ports again when the PC wakes. The passes then come back empty, and as the code stands the service
  does not open the lock again: board readings stay away until the service starts again (`superio.rs`, `shortcut:`;
  `service::Hw::pass` never runs `detect` a second time).
- **The lock bit.** Cinder clears one bit on Nuvoton chips (register 0x28, bit 4) when the firmware set it, as the
  Linux driver and LibreHardwareMonitor do. No source describes side effects of clearing it. It is not set again
  when the service stops. What the chip answers while the bit is set was not confirmed either; Cinder tells by the
  chip no longer answering as itself.
- **PawnIO's module changes the chip's device-select register** while it looks the chip's addresses up, and nothing
  puts back what it held before. Other tools that use this module do the same.
- **The firmware uses the same ports.** The lock that monitoring programs share keeps them out of each other's way.
  The board's own firmware and the board maker's fan software don't take it. Cinder selects the Nuvoton bank again
  before every read and checks the chip's identity on every pass, which narrows the window for a wrong figure and
  does not close it. Don't run the board maker's fan software alongside.
- **ASUS boards that Linux reads through the firmware.** For several hundred ASUS boards the Linux kernel asks the
  board's firmware for the chip's registers instead of using the ports, so as not to collide with the firmware's own
  use of them. Cinder has no such path on Windows: it uses the ports on every board.
- **AUXTIN4 and AUXTIN5** of the NCT6798D and NCT6799D are left out (`superio.rs`, `shortcut:`).
- **CPUTIN is not the processor's temperature.** It is an input of the chip. The kernel's notes call its value
  unusable on various ASUS boards. It is shown under its own name, as the board's.
- **An empty fan header reads 0**, like a fan that stands still; the chip can't tell them apart. A fan gets its row
  once it has been seen turning. That unwired inputs read 0 on every listed chip was not confirmed.
- **ITE.** Which values mean "no sensor" on a temperature input is a rule of thumb (only 1 to 125 °C counts). A fan
  above 10,500 RPM is taken for noise. The two halves of a fan's count are read one after the other, not as one
  step, and whether the chip holds them still meanwhile was not confirmed. Inputs are called "Temperature 1" to
  "Temperature 6" because which board sensor is on which input differs per board.
- **Nuvoton.** The references end configuration mode in two ways; Cinder uses the one LibreHardwareMonitor uses.
- **No voltages, no fan control, no alarms** (`support.md`).

## 4. Particular PCs and situations

- **Laptops.** Most have no chip from the list: their fans hang on an embedded controller, which is not read.
  Expect "no sensor chip found" or "a chip Cinder doesn't know". Switching the motherboard chip on still sends the
  two keys to ports 0x2E and 0x2F to ask; what else may sit at those ports on a given laptop is not known. The
  processor readings do not depend on any of this.
- **Virtual machines.** A virtual machine has no real processor registers, sensor chip or fans. What PawnIO's
  reads return there depends on the virtual machine's maker. Not run.
- **Windows with its hypervisor on** (Memory Integrity, Hyper-V, WSL 2). Windows then runs above a hypervisor that
  may refuse or change some register reads. Microsoft names none, and no official statement says whether PawnIO
  loads with Memory Integrity on; there are only users' reports (`research.md`). Cinder needs none of these
  switched off and never suggests it. If PawnIO doesn't load or a read is refused, the app says so and shows no
  reading.
- **PCs where PawnIO does not load.** The Settings card says "Running, but it can't read" with the service's
  sentence, for example "PawnIO isn't installed, or Windows hasn't loaded it." Everything else in Cinder works as
  before.
- **Other monitoring tools at the same time.** Tools that take the shared locks (`Global\Access_PCI`,
  `Global\Access_ISABUS.HTP.Method`) and Cinder take turns: Cinder waits at most 10 ms and otherwise leaves out
  AMD's temperatures or the board's readings for that second. Tools that don't take them can make either side read
  wrong for a moment. Processor registers need no lock.
- **Sleep and wake.** No power for the first pass after waking; the Nuvoton lock as above. Other effects of sleep
  have not been looked at on a real PC.
- **More than 64 logical processors.** The service ties its thread to a processor across processor groups
  (`pawnio::Msrs`). Not run on such a PC.
- **Several people signed in.** There is one service for the whole PC. It runs while anyone's Cinder is open, and
  everyone can read its status file.
- **Safe mode.** Cinder in safe mode doesn't start the service, so the readings are off until it runs normally
  again.
- **After a Cinder update** the service is the old version's until **Update…** is clicked. It keeps reading if it
  writes the same layout of status file, and reads nothing for the new version otherwise (`setup::State::Outdated`).
- **Updating or removing PawnIO while Cinder is open.** PawnIO's own installer fails or puts the change off while a
  program holds the driver open, by its author's account. Close Cinder and wait a quarter of a minute first
  (`install.md`).
- **A portable copy of Cinder** has no uninstaller. The service has to be removed in Settings before the folder is
  deleted, or it stays on the PC.
- **A build without the modules** (built from source without running `packaging/windows/pawnio-modules.ps1`) has a
  service that says "This build of Cinder has no PawnIO modules." and reads nothing.
- **32-bit and ARM Windows** are not supported by Cinder at all.

## 5. Linux, changed in this version

- The service's status file is now readable only by the account the service works for. That account owns the copy
  and could make it writable for itself; what it wrote there would be replaced a second later
  (`src/helper.rs`, `shortcut:`).
- Custom case fans go to full speed when a temperature they went by can no longer be read. A part that never gave a
  temperature since the service started is not missed, so a fixed fan speed on such a PC runs unwatched as it
  always has (`src/helper.rs`, `shortcut:`).
- The other Linux limits above: first socket only, every core asked every second, "hottest core".

## 6. Left out on purpose

Fan control on Windows, setting power limits on Windows, AMD's PBO and Curve Optimizer, voltage offsets and turbo
ratios, and a driver of Cinder's own. `design.md` ("Left out, and why") gives the reasons. Of the owner's
objectives this leaves "supported CPU tuning on Windows" where it was: boost and maximum clock through the power
plan, nothing through the driver.

## Outstanding security concerns

1. **PawnIO is someone else's kernel code, and it can do more than Cinder asks of it.** Installing PawnIO puts a
   kernel driver on the PC that any administrator, and any program running as administrator or SYSTEM, can use
   directly, with Cinder or without. The three modules Cinder ships also have functions that write: processor
   registers on a fixed list (among them voltage offsets and power limits on Intel, performance states on AMD) and
   bytes to the sensor chip's ports. Cinder never calls them, and a test keeps the register-writing function's name
   out of Cinder's source, but they are there for anyone with administrator rights. The official driver only runs
   modules its author signed. PawnIO 2.2.0 can be opened to non-administrators by an edit of the registry; its
   author advises against it, and Cinder never does it.
2. **cinder.exe is not code-signed.** Windows' permission prompt shows an unknown publisher, so the prompt cannot
   tell Cinder from a changed copy. The service's program is a copy of the cinder.exe that asked for the set-up,
   and an installed Cinder lives in the user's own folder, which every program of that user can write. A program
   that changed that file before **Set up…** or **Update…** was approved would be copied to Program Files and run
   as SYSTEM. Windows' prompt is the only thing in the way. Signing the releases would let the prompt name the
   publisher; it would not close this by itself.
3. **A SYSTEM service exists while Cinder is open.** It is more code running with full rights. It takes no input
   from users and listens to nothing, and it keeps one of SYSTEM's privileges. A mistake in it is still a mistake
   made as SYSTEM.
4. **Anyone signed in can keep the service running.** A signed-in user may start it, and it stays up while any
   program called `cinder.exe` runs in a user's session; it goes by the file's name (`service::window_open`). A user
   can't make it do anything but read and write its status file. But "nothing runs as SYSTEM while Cinder is
   closed" holds only while nobody arranges otherwise.
5. **The energy reading is a known side channel.** How much power the processor draws from moment to moment gives
   away something about what it computes (CVE-2020-8694, CVE-2020-8695, CVE-2024-23984; Linux lets only root read
   the counter). Cinder never publishes the counter. It publishes watts averaged over the time between two passes,
   normally one second and never under 0.2 s, rounded to 0.1 W. That is coarse, not nothing.
6. **The status file and the log can be read by every user of the PC**, and by every program that can read Program
   Files, not only by the person running Cinder. They hold the processor's temperatures, power, requested voltages
   and limits, the fan speeds, the chip's name, PawnIO's and Cinder's versions and the service's error sentences. On
   Linux the matching file was made private in this version for this reason; on Windows it was not.
7. **The modules come from the internet at build time.** The release build downloads PawnIO.Modules 0.2.12 and
   builds three files of it into cinder.exe after checking the archive's size and SHA-256 against values written in
   the repository. That pins the archive that was looked at. The signed files in it were not compared with the
   source they are said to be built from. PawnIO checks each module's signature when it is loaded, so a changed
   module would not run.
8. **An old service stays until it is updated or removed.** After a Cinder update the previous version's service
   keeps running until **Update…** is clicked. If the uninstaller's permission prompt is refused, or a portable
   copy is deleted without removing the service first, the service stays installed and any signed-in user can
   still start it.
9. **The shared locks are open to every program.** That is how the convention between monitoring tools works. A
   program that holds one stops AMD's temperature or the board's readings in Cinder; it gains nothing else.
10. **Writes to a board nobody has tried.** With the motherboard chip switched on, the service writes the keys to
    ports 0x2E and 0x2F on every PC, also where no listed chip is, and on Nuvoton chips clears one bit. Both follow
    the Linux driver and LibreHardwareMonitor, and neither has run on a real board from this code.
11. **None of this has been tried on a real Windows PC**, the permission prompts, the service's rights and the
    uninstaller's removal included. Their rules are checked by tests of the text and the order of the calls.

Windows' own protections are untouched: nothing here needs Secure Boot, Memory Integrity or driver signature
enforcement switched off, and Cinder changes none of them (`signing.md`).

## Recommended next steps

1. **Run it on real hardware.** `testing.md` has the plan: an Intel desktop, an AMD desktop, a board from each chip
   family, a laptop. Until then every Windows reading keeps its "not run on real hardware".
2. **Close the gaps found while writing this.** Find the board's chip again after sleep or a failed search; say
   when a power limit is switched off; restrict or thin out the status file; decide whether the service should
   check more than a program's name before it stays up.
3. **Sign the Windows downloads** (`RELEASE_PLAN.md`, "Signing"), so that the permission prompt names a publisher.
4. **Check the unconfirmed points on hardware**: the voltage encoding against a board's own reading, the limit
   reasons under a real power limit, die temperatures on each AMD generation, unwired fan inputs, the Nuvoton lock
   after sleep, PawnIO with Memory Integrity on.
5. **Then widen what is read**: a second socket, a second chip at 0x4E, the address the released module refuses
   (once PawnIO.Modules releases its fix), AUXTIN4 and AUXTIN5, AMD core voltage once its encoding is confirmed.
6. **Only after a chip has been read on real boards: fan control for it**, with a safe fallback when the service
   stops. Setting power limits needs a request channel into the service first, and that channel is new attack
   surface to design with care.
