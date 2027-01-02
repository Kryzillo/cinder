# Windows hardware access: known limits

For Cinder Beta 0.21.0 pre-release 1, written 2026-12-28 against the code of that day; section 3 brought up to
Beta 0.21.0 itself on 2026-12-29. Where the code changes afterwards, this list has to be checked against it again.

Three kinds of limit are collected here: what the code itself marks as a known limit (its `shortcut:` comments), what
the reference notes behind the code could not confirm or found two sources disagreeing on, and what follows from how
the parts work. Each names the file it comes from. Where each of the owner's objectives stands is in section 7. The
security concerns have their own section, and the recommended next steps are at the end.

## 1. Almost nothing has run on real Windows hardware

Every Windows hardware path is compiled and unit-tested against simulated hardware. The Intel processor readings have run on one Intel laptop (Core i7-12800HX; `testing.md`, "Results"), where
the power agreed with Windows' own meter. The AMD readings and one sensor chip (ITE IT8688E) have run on one tester's
desktop, where nobody checked the values against another program. Nothing has set a real fan. The
service, its set-up and removal, and its conversation with a real PawnIO have run in a virtual machine that has no
sensors (`testing.md`, "Results"); no reading came out of that run. The automated tests prove that the code does what the references say. They cannot prove
that the references are right for a given PC, or that a real chip behaves like the simulated one (`testing.md`).

So a wrong figure on a real PC is possible in every reading below, and reading a sensor chip on a board nobody has
tried carries a risk that can't be ruled out from here. That is why the motherboard chip is off until switched on
and marked experimental.

The parts that only exist on Windows and can't be tested anywhere else are reasoned from Microsoft's documentation
and compiled, not run: the service's watchdog, the time limit on set-up and removal, the logging of Windows' error
codes, and how Windows behaves when another program keeps one of the service's files busy. Of the changed pages only Overview and
the Settings card were looked at on a screen, in that virtual machine; the "Requested voltage" column and the fan
cards' "No fan speeds: see Settings" were not.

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
- **Under very heavy load a second can have no power figure.** When other programs keep the service off the
  processor, a read of the energy counter that took over 20 ms is left out, because it can't be placed in time, and
  the status file can be a few seconds old. Seen on a laptop with every thread loaded by high-priority programs:
  2 samples in 17 had no figure. Programs of real-time priority can still starve the service, and its watchdog
  would then end it as stuck.
- **Sleep.** The 5 s rule is there so that no power is worked out across a sleep. It relies on the service's clock
  counting the time asleep. Whether it does on Windows was not verified. If it does not, a counter that started
  over during the sleep is caught only by the 1000 W line.
- **Every core is asked every second.** The service's thread moves to each physical core in turn to read it, which
  wakes an idle core for a moment. On a laptop this may show in idle power; not measured. (The Linux service has the
  same limit: `src/helper.rs`, `shortcut:`.)
- **A register that is missing or refused is asked once.** If a read fails for that reason on the first try, the
  reading stays away until the service starts again (`intel::Asker`). Where that settles that the processor gives no
  temperature or no power at all (the register they are worked out from isn't there, as in a virtual machine), the
  Settings card and the pages say so (`Status::cpu_no_temp`, `cpu_no_power`).
- **A second in which a read didn't answer shows no reading, and no reason.** When another monitoring program holds
  a shared lock, or a read fails in a way that may not come again, the readings that pass left empty are blank for
  that second, and the Processor tab says "No reading right now" (`Status::cpu_missed`). If that goes on, it looks
  the same from second to second: nothing tells a lock that is always held from one that was held once.
- **The app can take such seconds for a change of hardware.** On AMD, and on Intel models without the voltage or
  limit registers, a pass that missed reads says less about what the processor has than a clean one. The app looks
  every 10 s, and when two looks in a row both land on such passes it finds the hardware again, and once more when
  the passes are clean again. On Windows that opens the counters and the graphics libraries again, and the drive
  rates of that one second are off (`sys::windows::Sampler::carry`, `shortcut:`). By reading the code; not run.
- **Total power and AMD's built-in graphics.** Graphics that the processor's own name mentions are taken to be part
  of the processor, so their power is not added a second time. This goes by name only, and no Windows PC with AMD
  built-in graphics has been looked at. Built-in graphics the name doesn't mention (a desktop Ryzen 7000's) are not
  recognized, and where AMD's driver reports their power the total counts it beside the processor's
  (`sampler::apu_graphics`, `shortcut:`).
- **"Hottest core"** is the hottest of the cores' own readings. On AMD, which has a sensor for each core complex
  die instead, it is the hottest die's and is labeled "hottest die". A PC that has only the whole processor's
  temperature has no such figure: the row is empty, where earlier versions showed a copy of the processor's. A
  processor stress test stops on the hotter of this figure and the whole processor's reading
  (`Sample::cpu_hottest`), which is the value it stopped on before. On Windows the label goes by the processor's
  name containing "AMD". A saved game session doesn't say which processor it ran on, so its line reads "Processor's
  hottest core or die, peak" on every PC.

### Intel

- **Family 6 only.** Newer families (18 and 19) get nothing until someone has looked at their registers
  (`Intel::new`).
- **No temperature limit, no temperatures.** If the processor doesn't give TjMax, or gives one outside 50 to 130 °C
  (a range chosen wide on purpose; it comes from no reference), no temperature is shown, and the app says the
  processor gives none. Other tools assume 100 °C there; Cinder does not.
- **Temperatures are not range-checked.** A reading the processor marks valid is shown as it is, as the Linux
  kernel does (`intel::temp`): the limit less whatever the readout holds, which is up to 255. Nothing after the
  reader filters it either. The readout width per model is the kernel's table; the references did not agree on one
  mask for all models, and the kernel's was followed.
- **One temperature limit for all cores**, read on the first core. A processor that gave its two kinds of core
  different limits would show the first one's for all (`intel.rs`, `shortcut:`).
- **Core sensors without a package sensor** (processors before Sandy Bridge). The cores' temperatures are shown and
  the whole processor's stays blank, with no reason given on Windows: the reader only says "no temperature" when
  there is none at all.
- **Not every limit is read.** PL1, PL2, PL1's time window, the lock, and whether each of the two is switched on
  come from one register (0x610). PL2's time window, PL4 and the memory-mapped copy of the limits that some laptops
  use are not read, so the limit in force on such a laptop can differ from the one shown.
- **Fixed model lists** for the detailed limit reasons and for the requested voltage (`tune::PERF_LIMIT_MODELS`,
  `tune::VOLTAGE_MODELS`, both `shortcut:`). A model that is not on them shows less; `support.md` has the lists.
- **The voltage is a request, in an encoding the references could not confirm from a primary source.** It is the
  field every monitoring tool reads (1/8192 V per step). It is labeled "Requested voltage", and values outside 0.2
  to 2 V are dropped. It is not what a voltmeter would show.
- **Two more decodings rest on Intel's manual as remembered, not on the reference notes**: the bit layout of the
  limit-reasons register (0x64F), and which bits of the package's thermal status (0x1B1) count as "held back by
  heat" besides the first (bits 2 and 4). The registers and bits of everything else the Intel reader uses were
  derived a second time from the notes and match.
- **Power is refused on six Atom models by name** (`intel::NO_RAPL`: the references disagree on their units), and
  trusted on every other family-6 model, also on models no reference lists. A model that counted energy another way,
  as those Atoms do, would show a power that is off by orders of magnitude; only a result of 1000 W or more is
  caught. The reference notes recommend the opposite shape, a list of models known to be right.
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
  status file, but the app only shows the hottest of them, as "hottest die" (`sampler::hw_readings`). On Linux the
  Sensors page lists them, because it lists everything the kernel's driver gives.
- **125 °C or more is dropped.** The management network is read through a pair of registers shared with other
  programs; one that doesn't take the shared lock can leave a wrong number behind. The line is
  LibreHardwareMonitor's (`amd::TOO_HOT_C`). A temperature below 0 °C is shown as 0, as the kernel does.
- **A temperature register that keeps answering nothing has no reason shown.** Only a management network that
  isn't there at all is settled as "no temperature". A register that answers 0 or all ones every second stays "no
  reading", second after second, without a sentence: no rule for it was found in the references, and none was
  invented.
- **A missing register.** Which answer PawnIO gives for a register the processor doesn't have was not confirmed;
  the three it may be are all taken to mean "not there" (`pawnio::fail`). One of them is what the module answers
  when the PC's first host bridge isn't AMD's, as in a virtual machine.
- **No core voltage, no power limits, no limit reasons** (`support.md`).

## 3. Motherboard sensor chip

- **Experimental and off by default.** One chip on the list, the ITE IT8688E, has been read by this code on a real board.
- **Case fan control has never moved a real fan.** The registers are the Linux driver's, and which headers a board has
  is worked out as that driver does; both were checked against its source and a simulated chip only.
- **A crash can leave a fan at its last speed** until the service runs again. Windows restarts it after 1, 10 and then 60 seconds;
  if it can't, the fan stays so until Cinder is opened or the PC restarts.
- **The hold after a crash ends when the tune file changes**, which switching NVIDIA tuning on or off also does. The
  fans then follow the saved settings again without a click on Apply.
- **A fixed speed set in the BIOS right after a crash** can be taken for Cinder's own, and the fan put back to automatic
  control when Cinder next opens. Restarting the PC once more brings the BIOS setting back.
- **Thirteen chips, by exact id** (`superio::SUPPORTED`). Ids the references disagree about (0xD806, 0xD42A, 0xC913)
  are treated as unknown chips and not read. Where the references disagree on the number of fan inputs (NCT6796D,
  IT8620E) the smaller number is read. The IT8688E is not known to the mainline Linux kernel; it is on the list from
  the other two references (an out-of-tree Linux driver and LibreHardwareMonitor).
- **The first chip only**, at ports 0x2E and 0x2F. Boards with a second chip at 0x4E show the first.
- **A chip that gives an address the released PawnIO module can't hand out is not read.** The module in release
  0.2.12 accepts an address whose low three bits are 0 or 5. One NCT6799D board is known to report another value
  (0x207). The module's newer source handles it, but that is not in a release, and Cinder ships the release
  unchanged. Cinder says "…: it gives an address Cinder can't use (0x….)." (`superio::base`).
- **A failed first search is not repeated.** If the search for the chip fails when the service starts, even for a
  passing reason, the board stays without readings until the service starts again, which is the next time Cinder is
  opened after it was closed for 15 s (`service::Hw::pass`).
- **A Nuvoton chip that stops answering is looked for again, a few times.** When a chip that was found gives no fan
  readings (as when a board's firmware closes the lock on a Nuvoton chip's monitoring ports on waking), the service
  searches for it again: at most once every 10 s, and at most three times in a row without readings coming back.
  Each search sends the keys and the exits to ports 0x2E and 0x2F again, clears the lock bit where it is set, and
  has PawnIO's module walk the chip's devices again. After three such searches the chip is left alone until it
  reads by itself or the service starts again (`superio::read_or_find`). Until it answers, each fan shows no
  reading. This was tested against the simulated chip only; whether real firmware closes the lock on waking, and
  whether this opens it again, is not known.
- **An ITE chip that stops answering is never looked for again.** It has no such lock, and nothing a search does
  would change why it stopped. Its fans show no reading until the service starts again.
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
- **ITE: each value is checked, except on the IT8688E.** After reading a value Cinder reads the register number
  back and drops the value if something else changed it in between, as LibreHardwareMonitor does. On a board whose
  chip doesn't give the register number back, this shows no board readings at all; that is the safer failure, and
  nothing tells the user why. LibreHardwareMonitor switches the check off for the IT8688E and neither reference has
  another check that only reads, so that chip's values go unchecked (`superio.rs`, `shortcut:`).
- **ITE: one thing the Linux driver does is neither done nor looked at.** The driver switches the chip's SMBus
  access off around each read on some chips (register 0xF3); Cinder doesn't read that register, and relies on the
  check above.
- **ITE: the start bit is read and never written.** The Linux driver sets bit 0 of register 0 when it starts and
  again after sleep; Cinder shows board readings only while that bit is set. What the bit means is taken from the
  name of the driver's function alone, and whether every board's firmware sets it, also after sleep, is not known.
  On a board that leaves it clear, Cinder shows no board readings where other tools show some. The card names the
  chip and gives no reason; the service's log has a line with what the chip's three identity registers read.
- **ITE, other.** Which values mean "no sensor" on a temperature input is a rule of thumb (only 1 to 124 °C
  counts). A fan above 10,500 RPM is taken for noise. The two halves of a fan's count are read one after the other,
  not as one step, and whether the chip holds them still meanwhile was not confirmed. Inputs are called
  "Temperature 1" to "Temperature 6" because which board sensor is on which input differs per board.
- **Nuvoton.** The references end configuration mode in two ways; Cinder uses the one LibreHardwareMonitor uses.
- **Voltages: the chip's pin, not the supply.** The chip measures what reaches its pins. Which supply that is, and
  which divider the board has before it, no chip tells. Cinder takes both from public lists for the boards in its
  record (`src/hw/boards.rs`), matched by the board's full name; no entry was checked against a meter, and the test
  PC's own is a similar board's. On every other board such an input is "Voltage N", at the pin's value.
- **A voltage an input can't measure is no reading.** A byte of all ones is taken for "not there", so a supply above
  what the input can measure shows nothing instead of a figure that is too low.
- **ITE: voltages only where the firmware switched measuring on.** Linux switches it on itself; Cinder doesn't write.
  The IT8686E's input 9 is left out, because a configuration register would have to be read to tell what it is.
- **An overlay line keeps the multiplier it was added with.** After a correction of the record it has to be added again.
- **An older service gives no voltages.** One set up by pre-release 1 or 2 goes on working, and the Sensors page says
  to update it.
- **No fan control, no alarms** (`support.md`).

## 4. Particular PCs and situations

- **Laptops.** Most have no chip from the list: their fans hang on an embedded controller, which is not read.
  Expect "No sensor chip found." or "A chip Cinder doesn't know (id …)." Switching the motherboard chip on still sends the
  two keys to ports 0x2E and 0x2F to ask; what else may sit at those ports on a given laptop is not known. The
  processor readings do not depend on any of this.
- **Virtual machines.** A virtual machine has no real processor registers, sensor chip or fans. What PawnIO's
  reads return there depends on the virtual machine's maker. Where the registers aren't there, the card says that
  the processor gives no temperature and no power. It does not say "virtual machine". What was run in one, if
  anything, is in `testing.md`, "Results".
- **Windows with its hypervisor on** (Memory Integrity, Hyper-V, WSL 2). Windows then runs above a hypervisor that
  may refuse or change some register reads. Microsoft names none, and no official statement says whether PawnIO
  loads with Memory Integrity on. PawnIO 2.2.0 loaded with Memory Integrity and Secure Boot on in the one virtual machine it was tried in (`testing.md`, "Results"); that is one Windows build, and says nothing of register reads on a real PC. Cinder needs none of these
  switched off and never suggests it. If PawnIO doesn't load or a read is refused, the app says so and shows no
  reading.
- **PCs where PawnIO does not load.** The Settings card says "Running, with a problem" with the service's
  sentence, for example "PawnIO isn't installed, or Windows hasn't loaded it." Everything else in Cinder works as
  before. Where PawnIO's installer has written a version Cinder can't read as a number,
  the card says that version "is too old".
- **Other monitoring tools at the same time.** Tools that take the shared locks (`Global\Access_PCI`,
  `Global\Access_ISABUS.HTP.Method`) and Cinder take turns: Cinder waits at most 10 ms and otherwise leaves out
  AMD's temperatures or the board's readings for that second. Tools that don't take them can make either side read
  wrong for a moment. Processor registers need no lock.
- **Sleep and wake.** No power for the first pass after waking; a Nuvoton chip is looked for again as above. Other
  effects of sleep have not been looked at on a real PC.
- **More than 64 logical processors.** The service ties its thread to a processor across processor groups
  (`pawnio::Msrs`), and counts the processors in the order the app lists them. Checked by reading; not run on such
  a PC.
- **Several people signed in.** There is one service for the whole PC. It runs while anyone's Cinder is open, and
  everyone can read its status file. The motherboard switch is the service's, not each account's: once the service
  is set up, every account's card shows what the service does, and changing it on one account changes it for all.
- **A copy of Cinder that isn't called `cinder.exe`.** The service takes a program of that name in a user's session
  for an open Cinder window (`service::window_open`). A portable copy under another name is never seen: the service
  stops 15 to 20 s after every start, and the card's advice to remove it and set it up again does not help. Give
  the file its name back.
- **A service that stops while Cinder is open stays stopped.** Cinder asks Windows to start the service when Cinder
  opens and after a set-up, and at no other time. If an administrator stops it, it breaks off, or its watchdog ends
  it, the readings stay away and the card says "Set up, not running" until Cinder is closed and opened again.
- **A service that can't register with Windows ends at once.** If Windows refuses the service's control handler,
  the service's process ends without a line in its own log; only Windows' System log says that it failed to
  start. No way to make that happen was found.
- **Set-up and removal give up after 2 minutes.** If another program keeps one of the service's files in Program
  Files busy, the elevated set-up or removal ends itself and Cinder says so ("… didn't finish in 2 minutes and was
  stopped. … Try again."). The service may then be half set up, or deleted with its folder still there. Trying
  again finishes it.
- **A first set-up that stops at its last step.** If the version note can't be written after the service is
  registered, the service is registered but the card says "Not set up" and has no **Remove** button. **Set up…**
  again goes over it, and uninstalling Cinder removes it. (A service Windows refuses the rules for is deleted again
  at once when it was only just made.)
- **A set-up that fails may still have changed the motherboard setting.** The setting is written before the
  program is copied, and nothing writes the old one back. The service follows it from its next start, and the
  switch shows it. A no at Windows' prompt changes nothing.
- **Windows' error code can be lost.** A failed start goes into Cinder's log with the call and Windows' error, and
  a failed set-up into the service's log. A first set-up that fails before the service's folder exists has no log
  to write to: only the message's code is left.
- **Safe mode.** Cinder in safe mode doesn't start the service, so the readings are off until it runs normally
  again.
- **After a Cinder update** the service is the old version's until **Update…** is clicked. It keeps reading if it
  writes the same layout of status file, and reads nothing for the new version otherwise (`setup::State::Outdated`).
- **Updating or removing PawnIO while Cinder is open.** PawnIO's own installer fails or puts the change off while a
  program holds the driver open, by its author's account. Close Cinder and wait a quarter of a minute first
  (`install.md`); the Settings card says so too.
- **A portable copy of Cinder** has no uninstaller. The service has to be removed in Settings before the folder is
  deleted, or it stays on the PC.
- **Uninstalling Cinder removes the service for every Windows account**, also for an account whose own Cinder is
  still installed and uses it.
- **A build without the modules** (built from source without running `packaging/windows/pawnio-modules.ps1`) has a
  service that says "This build of Cinder has no PawnIO modules." and reads nothing.
- **What it costs while nothing is set up.** Counted by reading the code, not measured. Without PawnIO or the
  service, each reading pass is one file that isn't found, and every 10 s one registry value and three small files
  are looked for. A thread of the app does that same look every 2 s for as long as Cinder runs, whatever page is
  open and also while the window is hidden. With the service, at one reading a second, its status file is read and
  taken apart about 1.6 times a second in all.
- **One figure changed for every Windows user, with the driver or without.** The average processor clock is now
  the mean of the cores' own clocks, as on Linux, where it was the product of two of Windows' averages (`audit.md`
  has the reason). Every other page is as in Beta 0.20.0 without the service.
- **32-bit and ARM Windows** are not supported by Cinder at all.

## 5. Linux, changed in this version

By reading the code; no fan or limit was written on a real PC for this version.

- The service's status file is now readable only by the account the service works for. That account owns the copy
  and could make it writable for itself; what it wrote there would be replaced a second later
  (`src/helper.rs`, `shortcut:`). Another account on the same PC that runs Cinder no longer gets the service's
  power, voltages and limit reasons, and the overlay's power lines read nothing for it.
- Custom case fans go to full speed when a temperature they went by can no longer be read: every fan with a custom
  setting, fixed speeds and curves that follow the other part included. When the temperature is back they come
  down 3% a second. A graphics card whose temperature stays unreadable (its driver's library gone stale after a
  driver update, for one) keeps them at full speed, with the message, for as long as that lasts.
- A part that never gave a temperature since the service started is not missed, so a fixed fan speed on such a PC
  runs unwatched as it always has (`src/helper.rs`, `shortcut:`).
- A fan header whose speed can't be set is taken over and handed back to the motherboard once a second for as long
  as the write keeps failing. Earlier versions left it under Cinder's control at its last speed.
- The background service changed, so Cinder asks for **Set up…** once more after the update. Checked by reading:
  the service's fingerprint covers the files that changed.
- On a PC with only a whole-processor temperature, Overview's "CPU hottest core" row and the sessions' hottest-core
  figure are now empty (section 2).
- The other Linux limits above: first socket only, every core asked every second.

## 6. Left out on purpose

Fan control on Windows, setting power limits on Windows, AMD's PBO and Curve Optimizer, voltage offsets and turbo
ratios, and a driver of Cinder's own. `design.md` ("Left out, and why") gives the reasons.

## 7. Where the owner's ten objectives stand

None is fully met: on Windows only the Intel processor's registers have been read on a real PC, and on one.

| # | Objective | Where it stands |
|---|---|---|
| 1 | A secure, optional kernel driver | Partly. PawnIO is signed, optional and installed by the user, or by Cinder's setup program unless the user unticks it. Cinder's service takes no input, keeps its files where only administrators can write, and limits who may do what to it. Unit-tested; the open concerns are below. |
| 2 | CPU temperature on Windows | Partly. Written for Intel family 6 and AMD families 17h, 19h and 1Ah; run on one Intel laptop and one Ryzen 5 5600, the rest on simulated hardware only. |
| 3 | CPU power | Partly, on the same footing. From the processor's energy counter only; nothing is worked out from usage or clock. |
| 4 | CPU voltage and clocks where reliable | Partly. Intel's requested voltage, labeled "Requested voltage". AMD's is not shown, on purpose. |
| 5 | Motherboard and case fan RPM | Partly. Thirteen chips, opt-in, experimental, never run on a board. A read that fails is "no reading", never 0. |
| 6 | Supported CPU tuning on Windows | Not met through the driver, by design: boost and maximum clock through the power plan as before, the power limits shown and not set. The app and the documents say so. |
| 7 | Better AMD and Intel compatibility | Partly. Families Cinder doesn't know get a sentence; nothing is called supported that was not at least written and unit-tested. |
| 8 | Windows/Linux feature parity | Partly. Parity in reading temperature, power, limit reasons, requested voltage and fan speeds; case fan control in beta, on Nuvoton chips and while Cinder is open; no power limits or AMD extras on Windows (`support.md`, section 5). |
| 9 | Standardized hardware data | Mostly. One table of readings and of why one is missing, filled on both systems, and shared decoding. The holes are the readings that stay blank without a reason (sections 2 and 3). |
| 10 | Install, update, stop, uninstall safely | Partly. Set up, Update and Remove are buttons with one permission prompt each, and the service stops itself. The update has since run on one laptop, the installer's and the uninstaller's part in a virtual machine. |

## Outstanding security concerns

1. **PawnIO is someone else's kernel code, and it can do more than Cinder asks of it.** Installing PawnIO puts a
   kernel driver on the PC that any administrator, and any program running as administrator or SYSTEM, can use
   directly, with Cinder or without. The three modules Cinder ships also have functions that write: processor
   registers on a fixed list (among them voltage offsets and power limits on Intel, performance states on AMD) and
   bytes to the sensor chip's ports. Cinder never calls the register-writing function, and a test keeps its name
   out of Cinder's source. It does call the port-writing function, only for the bytes listed in `support.md`,
   because the chip cannot be read without them. The port module also lets two fixed ports through on every PC
   (0x25C and 0x25D, an ASUS controller's), which Cinder never touches. All of these are there for anyone with
   administrator rights. The official driver only runs modules its author signed. PawnIO 2.2.0 can be opened to
   non-administrators by an edit of the registry; its author advises against it, and Cinder never does it.
2. **cinder.exe is not code-signed, and it sits where the user's programs can write.** What Windows' permission
   prompt raises to administrator, and what then becomes the SYSTEM service, is whatever file is at the running
   app's path. An installed Cinder lives in the user's own folder and a portable copy wherever it was unpacked, so
   any program running as that user can replace `cinder.exe` before **Set up…**, **Update…**, **Remove** or the
   uninstaller is used. The prompt shows "cinder.exe" from an unknown publisher either way. After a yes, the
   replacement runs as administrator, and is copied to Program Files and registered as a SYSTEM service that any
   signed-in user can start. On a PC where a standard user asks an administrator to type a password, the
   administrator is approving a file the standard user controls. NVIDIA tuning's set-up has worked this way since
   before this version. Signing the releases would let the prompt name the publisher; it would not close this
   without also installing Cinder where only administrators can write.
3. **A SYSTEM service exists while Cinder is open, and it runs at high priority.** It is more code running with full rights, and it goes ahead of ordinary programs (a pass is a few milliseconds a second; without that, heavy load starved it on a real laptop). It takes no input
   from users and listens to nothing, and it keeps one of SYSTEM's privileges. A mistake in it is still a mistake
   made as SYSTEM.
4. **A normal user's program can do these things to the service. None of them gains rights.**
   - Start it, and ask whether it runs.
   - Keep it running: it stays up while any program called `cinder.exe` runs in a user's session, and goes by the
     file's name alone (`service::window_open`). "Nothing runs as SYSTEM while Cinder is closed" holds only while
     nobody arranges otherwise.
   - Start it again as often as it stops, which is about every 20 s without such a program. With the motherboard
     switch on, each start searches for the chip again: the keys to ports 0x2E and 0x2F and the module's walk
     through the chip's devices. That is what a normal start does, at a rate a user chooses.
   - Read its status file and log (concern 6).
   - Take readings away by holding one of the shared locks: `Global\Access_PCI` costs AMD's temperatures,
     `Global\Access_ISABUS.HTP.Method` the board's readings. The service waits 10 ms at most and never hangs on a
     lock.
   - Take more away by making a lock unusable before the service opens it: something else created under the lock's
     name, or a lock that shuts SYSTEM out. For `Global\Access_PCI` that costs every AMD reading, power included,
     because the service then doesn't open the processor at all; the card says "Running, with a problem".
   - Stop the status file from being replaced by keeping it open, so that every account's Cinder shows the service
     as not running (by reasoning; not run).
   - Make the service stand still by keeping its log or status file busy in the way Windows allows a reader to. The
     watchdog then ends the service within about half a minute (`service::watchdog`), and it stays stopped until
     Cinder is opened again. Three of the service's log lines are written while it holds the lock for the sensor
     chip's ports, so for that half minute other monitoring programs can go without the board's readings too.
   - Hold up **Update…** and **Remove** by keeping the service's copy of `cinder.exe` open. They give up after 2
     minutes.
   It cannot make the service read or write anything else, and cannot put a reading of its own into the status
   file.
5. **The energy reading is a known side channel.** How much power the processor draws from moment to moment gives
   away something about what it computes (CVE-2020-8694, CVE-2020-8695, CVE-2024-23984; Linux lets only root read
   the counter). Cinder never publishes the counter. It publishes watts averaged over the time between two passes,
   normally one second and never under 0.2 s, rounded to 0.1 W. That is coarse, not nothing.
6. **The status file and the log can be read by every user of the PC**, and by every program that can read Program
   Files (by Windows' usual rules for that folder, sandboxed apps from the Store included), not only by the person
   running Cinder. They hold the processor's temperatures, power, requested voltages and limits, the fan speeds,
   the chip's name, PawnIO's and Cinder's versions and the service's error sentences. On Linux the matching file
   was made private in this version for this reason; on Windows it was not. A rule on the service's folder that
   lets only signed-in users read it would match the rule on who may start the service.
7. **The modules come from the internet at build time.** The release build downloads PawnIO.Modules 0.2.12 and
   builds three files of it into cinder.exe after checking the archive's size and SHA-256 against values written in
   the repository. That pins the archive that was looked at. The signed files in it were not compared with the
   source they are said to be built from. PawnIO checks each module's signature when it is loaded, so a changed
   module would not run.
8. **An old service stays until it is updated or removed.** After a Cinder update the previous version's service
   keeps running until **Update…** is clicked. If the uninstaller's permission prompt is refused, or a portable
   copy is deleted without removing the service first, the service stays installed with no app left to remove it,
   and any signed-in user can still start it (`install.md` has the commands that remove it by hand).
9. **The shared locks are open to every program, and the service makes them that way** (`pawnio::LOCK_SDDL`). That
   is how the convention between monitoring tools works: a lock made with SYSTEM's usual rights would shut the
   other tools out. Whether a user could redirect the name the service creates its lock under, so that a lock open
   to everyone is made somewhere of the user's choosing, was not looked into; no use for that was found beyond
   taking up a name.
10. **Writes to a board nobody has tried.** With the motherboard chip switched on, the service writes the keys to
    ports 0x2E and 0x2F on every PC, also where no listed chip is, and on Nuvoton chips clears one bit. It does so
    when it starts, and up to three times in a row whenever a Nuvoton chip that was found stops answering. All of it
    follows the Linux driver and LibreHardwareMonitor, and none of it has run on a real board from this code.
11. **NVIDIA tuning's set-up and removal can still be held up without limit** by a busy file, in the way the
    hardware service's no longer can. That is older than this version and was not changed.
12. **Little of this has been tried on a real Windows PC**: one laptop, with the set-up run from an administrator's
    session. The permission prompt from the window, the 2-minute limit and the uninstaller's removal were not tried
    there. Their rules are checked by tests of the text and the order of the calls.

Windows' own protections are untouched: nothing here needs Secure Boot, Memory Integrity or driver signature
enforcement switched off, and Cinder changes none of them (`signing.md`).

## Recommended next steps

1. **Run it on real hardware.** `testing.md` has the plan: an Intel desktop, an AMD desktop, a board from each chip
   family, a laptop. One Intel laptop is done; until the others are, their Windows readings keep their
   "not run on real hardware".
2. **Close the gaps found while writing this.** Find the board's chip again after a failed first search; give a
   reason where a reading stays blank (an AMD temperature register that answers nothing, an Intel processor without
   a package sensor, an ITE chip that fails its check); ask Windows to start the
   service again when it stops under an open Cinder; restrict or thin out the status file; decide whether the
   service should check more than a program's name before it stays up.
3. **Sign the Windows downloads** (`RELEASE_PLAN.md`, "Signing"), so that the permission prompt names a publisher,
   and consider installing where only administrators can write.
4. **Check the unconfirmed points on hardware**: the voltage encoding against a board's own reading, the limit
   reasons under a real power limit, die temperatures on each AMD generation, unwired fan inputs, the Nuvoton lock
   after sleep, an ITE chip's start bit, an IT8688E's register-number port, register reads with Memory Integrity on.
5. **Then widen what is read**: a second socket, a second chip at 0x4E, the address the released module refuses
   (once PawnIO.Modules releases its fix), AUXTIN4 and AUXTIN5, AMD core voltage once its encoding is confirmed,
   the laptops' second copy of the power limits.
6. **Only after a chip has been read on real boards: fan control for it**, with a safe fallback when the service
   stops. Setting power limits needs a request channel into the service first, and that channel is new attack
   surface to design with care.
