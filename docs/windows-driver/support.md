# Windows hardware access: what is supported

For Cinder Beta 0.21.0 pre-release 1, written 2026-12-28 from the code; section 3, the sensor chip rows of section 4
and the rows it touches in section 5 brought up to Beta 0.21.0 itself on 2026-12-29. Each part names the file and the list
in it that it was taken from, so that it can be checked.

**Of the Windows readings below, only these have run on real hardware**: the processor's on one Intel laptop (Core i7-12800HX) and one AMD desktop (Ryzen 5 5600), and the ITE IT8688E chip on that desktop's board (`testing.md`, "Results").
Everything else is compiled and unit-tested against simulated hardware. "Supported" in this document means "the code is written for it and its tests are for it", and
nothing more. The only other real hardware any of Cinder's hardware code has run on is one Linux PC (Intel Core i7-12700KF,
ASUS board with a Nuvoton NCT6798D), and only for what Linux reads there.

## 1. Processors

The service tells the processor's maker, family and model with CPUID (`src/hw/cpuid.rs`) and picks a reader:
`src/hw/intel.rs` for Intel family 6, `src/hw/amd.rs` for AMD families 17h, 19h and 1Ah. Any other processor gets
no reader and one of these sentences (`Intel::new`, `Amd::new`, `src/hw/service.rs`):

- "Cinder doesn't know this Intel processor family yet (family N)."
- "Cinder doesn't know this AMD processor family yet (family NNh)."
- "Cinder reads Intel's and AMD's processors; this one is neither."

### Intel (family 6: the Core processors and the Xeon, Pentium, Celeron and Atom processors related to them)

| Reading | Which processors | Where not, and why |
|---|---|---|
| Package temperature | Those that report a package sensor (CPUID leaf 6, EAX bit 6) and give their temperature limit | Without a temperature limit (TjMax) there are no temperatures at all: Intel's registers count down from it, and Cinder assumes none. |
| Temperature of each core | Those that report core sensors (CPUID leaf 6, EAX bit 0). One reading per physical core. | Not per thread: the two threads of a core share its sensor. |
| Temperature limit | TjMax from the processor, the same one for all cores | Read on the first core only. |
| Package power | All but the six Atom models below, where the unit and energy registers answer | Atom models 0x37, 0x4A, 0x4C, 0x4D, 0x5A, 0x75 (`NO_RAPL`: Silvermont and Airmont): they count energy another way, or the references disagree on how. No figure rather than one that is off by orders of magnitude. |
| Power limits: PL1, PL2, PL1's time window, locked or not | The same processors as package power | Shown, never changed. A limit that is switched off says "switched off" after its number. PL2's own time window, PL4 and the second copy of the limits that some laptops keep are not read (`limits.md`). |
| What is holding it back: heat or a power limit | Those that report a package sensor | From the package's thermal status register. |
| What is holding it back, in more detail: heat, the voltage regulator's current, or a power limit | Models 0x4E, 0x5E, 0x8E, 0x9E, 0xA5, 0xA6, 0x7D, 0x7E, 0x8C, 0x8D, 0xA7, 0x97, 0x9A, 0xB7, 0xBA, 0xBF, 0xAA, 0xAC, 0xC5, 0xC6 (`tune::PERF_LIMIT_MODELS`: Skylake to Arrow Lake desktop and laptop parts) | A fixed list of the models Intel's manual documents the register for. A newer model, a server model or an Atom shows only the line above. |
| Voltage each core requests | The 20 models above, and 0x2A, 0x2D, 0x3A, 0x3E, 0x3C, 0x3F, 0x45, 0x46, 0x3D, 0x47, 0x4F, 0x56 (`tune::VOLTAGE_MODELS`: Sandy Bridge, Ivy Bridge, Haswell, Broadwell) | A fixed list: older processors and Atoms keep other things in those bits. It is the voltage the core asks its regulator for, not a measured one, and the app says so. Values outside 0.2 to 2 V are dropped. |

The temperature readout is 7 bits wide on the 57 models of `READOUT_7BIT`, 7 bits for the cores and 8 for the
package on models 0x8F and 0xCF (`READOUT_7BIT_CORES`), and 8 bits on every other and so on every newer model. The
table is the Linux kernel's.

Not read on Intel: power of the cores, graphics or memory alone, the whole platform's power, anything on a second
processor socket (`limits.md`), and Intel families other than 6 (the reader refuses them until someone has looked at
their registers).

### AMD (families 17h, 19h, 1Ah: Ryzen, Threadripper, EPYC, from Zen to Zen 5)

| Reading | Which processors | Where not, and why |
|---|---|---|
| Processor temperature | Every model of the three families | It is the processor's reported temperature (Tctl) less the model's offset. The offsets are the kernel's (`TCTL_OFFSETS`, family 17h only, by the name the processor gives itself): Ryzen 5 1600X, Ryzen 7 1700X and 1800X: 20 °C; Ryzen 7 2700X: 10 °C; Threadripper 19xx and 29xx: 27 °C. A reading of 125 °C or more is dropped (`TOO_HOT_C`). |
| Temperature of each core complex die (CCD) | The models in the table below | Read by the service and written to its status file. The app does not list the dies one by one: it shows the hottest of them as "hottest die" (`sampler::hw_readings`), and a stress test's heat stop goes by the hotter of that and the processor temperature. A model that is not in the table has the processor temperature only. |
| Package power | Those that report energy counters (CPUID 0x80000007, EDX bit 14) | |
| Temperature limit | None is read | AMD gives none in a register. The app assumes what is typical of the kind (as on Linux) and marks it as an assumption (`sampler::hw_cpu_limit`). |
| Temperature of each core | Not supported | AMD's processors have no sensor per core. |
| Power limits, what is holding it back | Not supported | No documented register a reader could rely on. |
| Core voltage | Not supported | How a core's voltage request is encoded on AM5 is not confirmed. |

Where each model keeps its dies' temperatures (`amd::CCDS`, the kernel's table; names as the kernel's comments have
them):

| Family | Models | Kernel's name | Dies looked for |
|---|---|---|---|
| 17h | 01h | Zen | 4 |
| 17h | 08h | Zen+ | 4 |
| 17h | 11h | Zen APU | 4 |
| 17h | 18h | Zen+ APU | 4 |
| 17h | 31h | Zen2 Threadripper | 8 |
| 17h | 47h | Cyan Skillfish | 8 |
| 17h | 60h | Renoir | 8 |
| 17h | 68h | Lucienne | 8 |
| 17h | 71h | Zen2 | 8 |
| 17h | A0h to AFh | | 8 |
| 19h | 00h to 01h | Zen3 SP3/TR | 8 |
| 19h | 08h | Zen3 TR Chagall | 8 |
| 19h | 21h | Zen3 Ryzen Desktop | 8 |
| 19h | 50h to 5Fh | Green Sardine | 8 |
| 19h | 40h to 4Fh | Yellow Carp | 8 |
| 19h | 60h to 6Fh | | 8 |
| 19h | 70h to 7Fh | | 8 |
| 19h | 10h to 1Fh | | 12 |
| 19h | A0h to AFh | | 12 |
| 1Ah | 00h to 1Fh | Zen5 Turin | 16 |
| 1Ah | 40h to 4Fh | Zen5 Ryzen Desktop | 8 |

A die is shown only when its register marks the reading valid. Which dies a processor has is settled on the first
pass in which every read came back.

Not read on AMD: families before 17h, Hygon's family 18h, anything on a second socket, and more than the first
node of a Threadripper or EPYC (`limits.md`).

## 2. Every register the service may ask for

These three lists are the whole of it. Tests run a full pass of each reader and fail if it asks for anything else,
and check that every processor register on them is on PawnIO's own list of readable registers
(`a_full_pass_asks_only_for_listed_registers_and_pawnio_lets_them_all_be_read` in `intel.rs` and `amd.rs`). All are
only read.

**`intel::INTEL_MSRS`** (processor registers, Intel)

| Register | Intel's name | What Cinder takes from it |
|---|---|---|
| 0x198 | IA32_PERF_STATUS | The voltage a core requests (bits 47:32, in steps of 1/8192 V). |
| 0x19C | IA32_THERM_STATUS | A core's temperature, as degrees below the limit, with the bit that marks it valid. |
| 0x1A2 | MSR_TEMPERATURE_TARGET | The temperature limit, TjMax (bits 23:16). |
| 0x1B1 | IA32_PACKAGE_THERM_STATUS | The package's temperature the same way, and whether heat or a power limit holds the package back now. |
| 0x606 | MSR_RAPL_POWER_UNIT | What one count of power, energy and time is. |
| 0x610 | MSR_PKG_POWER_LIMIT | PL1 (bits 14:0) and whether it is on (bit 15), PL2 (bits 46:32) and whether it is on (bit 47), PL1's time window, the lock (bit 63). |
| 0x611 | MSR_PKG_ENERGY_STATUS | The package's energy counter (32 bits). Power is the difference between two reads over the time between them. |
| 0x64F | MSR_CORE_PERF_LIMIT_REASONS | What holds the cores back now: heat, the regulator's current, or a power limit (PL1 or PL2, not told apart). |

**`amd::AMD_MSRS`** (processor registers, AMD)

| Register | What Cinder takes from it |
|---|---|
| 0xC0010299 | What one count of energy is. |
| 0xC001029B | The package's energy counter (32 bits). |

**`amd::AMD_SMN`** (addresses on AMD's system management network, 37 in all)

| Addresses | What Cinder takes from them |
|---|---|
| 0x59800 | The reported temperature (Tctl). |
| 0x59954 to 0x59970, every 4 (8 addresses) | The dies' temperatures on the models that keep them there. |
| 0x599F0 to 0x59A2C, every 4 (16 addresses) | The same, on family 1Ah models 00h to 1Fh. |
| 0x59B00 to 0x59B2C, every 4 (12 addresses) | The same, on the remaining models of the table above. |

Each read of a management-network address makes PawnIO's module write the address into the processor's index
register first (PCI device 0:0.0, offset 0x60). That is how this network is read, by every tool and by the kernel.

Besides these, the service asks PawnIO for its version, and CPUID for what the processor is. CPUID is an ordinary
instruction that needs no driver.

## 3. Motherboard sensor chips

Off until switched on (Settings → Experimental Features), and in beta: one chip on this list, the ITE IT8688E, has
been read by this code on a real board.

The exact list (`superio::SUPPORTED`): the chip's name, the id it answers with, and how many fan inputs are read.

| Chip | Id | Fan inputs read |
|---|---|---|
| Nuvoton NCT6791D | 0xC803 | 6 |
| Nuvoton NCT6792D | 0xC911 | 6 |
| Nuvoton NCT6793D | 0xD121 | 6 |
| Nuvoton NCT6795D | 0xD352 | 6 |
| Nuvoton NCT6796D | 0xD423 | 6 |
| Nuvoton NCT6797D | 0xD451 | 7 |
| Nuvoton NCT6798D | 0xD42B | 7 |
| Nuvoton NCT6799D | 0xD802 | 7 |
| ITE IT8620E | 0x8620 | 5 |
| ITE IT8628E | 0x8628 | 6 |
| ITE IT8686E | 0x8686 | 6 |
| ITE IT8688E | 0x8688 | 6 |
| ITE IT8689E | 0x8689 | 6 |

The id must match exactly. Any other chip is named by its id and not read ("A chip Cinder doesn't know (id
0x….)."). For four ITE ids nothing more is sent once the id is read, not even the exit, because leaving
configuration mode harms them (`LEAVE_ALONE`: 0x8790, 0x8733, 0x8695, 0x8883). The keys that ask for the id have
been sent by then.

### What is read

- **Fan speeds**, in turns per minute. Nuvoton: read directly; a value of all ones is "no reading". ITE: worked out
  from the chip's count; only inputs the chip marks as in use; a count of all ones is a fan that isn't turning
  (0 RPM); a count below 64 (more than 10,500 RPM) is taken for noise and is "no reading".
- **Board temperatures**, in whole degrees, under the chip's own input names. Nuvoton: SYSTIN, CPUTIN, AUXTIN0 to
  AUXTIN3 (`NCT_TEMP`). ITE: "Temperature 1" to "Temperature 6", of which 4 to 6 only where the chip says the pin is
  a temperature input. Only 1 to 124 °C counts as a reading: an input with nothing connected reads outside that.
  CPUTIN is a sensor of the board near the processor's socket. It is shown under that name, as the board's, and
  never as the processor's temperature.
- **Voltages** (since Beta 0.21.0 itself), in volts at the chip's pin, one byte an input. A byte of 0 (an input that isn't
  in use) and one of all ones are no reading. What the chip halves inside itself is doubled again; a divider on the
  board is undone in the app, and only for boards in its record (`src/hw/boards.rs`).
  - Nuvoton: inputs 0 to 14, bank 4, registers 0x80 to 0x8E, 8 mV a count. Doubled: inputs 2, 3, 7 and 8, and on the
    NCT6798D and NCT6799D also 9, 10 and 11. Input 8, the clock battery, only when the chip says it measures it (bank 0,
    register 0x5D, bit 0).
  - ITE: registers 0x20 to 0x28, 12 mV a count, and only the inputs that register 0x50 says are switched on; the clock
    battery (0x28) is always inside the chip. Input 9 (0x2F) on the IT8689E only. Inputs 10 to 12 are the pins of
    temperatures 4 to 6, where register 0x77 sets them to a voltage. Doubled: 8 and 9, and 7 except on the IT8688E. If
    register 0x50 is 0, no voltage is read: Cinder doesn't switch measuring on. The IT8689E's extra low bits are not
    read, because that needs a write.
- **Checked reads on ITE chips.** After each value the register number is read back, and the value is dropped
  ("no reading") if it is no longer the one that was asked for. Not on the IT8688E, whose values go unchecked
  (`limits.md`).
- **A second without an answer.** When another program holds the ports' lock, or the chip doesn't answer as itself,
  each fan input has no reading for that second and the temperatures and voltages are left out. Nothing from the second
  before is shown in their place.

### What is not read or done

- **Voltages the chip doesn't measure**: an input that is switched off stays off.
- **Fan control on ITE chips.** Nothing is set on them. On Nuvoton chips see "Setting case fans" below.
- **A second chip.** Only the chip at the first configuration address (ports 0x2E and 0x2F) is looked for. The
  second address (0x4E and 0x4F) is never touched, so a board's second chip is not seen.
- **Fans on an embedded controller.** Laptops, and some desktop boards, run their fans from another chip. Those are
  not read.
- **AUXTIN4 and AUXTIN5** of the NCT6798D and NCT6799D: left out because the two references disagree on what those
  registers hold.
- **Alarms and limits** in the chip: neither read nor written. On ITE chips the registers whose reading clears the
  alarms are never read.
- **Switching the chip's monitoring on.** If the firmware switched it off, Cinder says so
  ("…: its monitoring is switched off by the firmware.") and leaves it off.

### Everything the reader writes

Reading such a chip can't be done without writing: a register's number has to be written to one port before its
value can be read from the next. This is the complete list (`src/hw/superio.rs`; the test
`each_supported_chip_is_found_named_and_read_with_allowed_writes_only` holds every write of every chip to it).

To the configuration ports 0x2E and 0x2F, while finding the chip (when the service starts, and again while a
Nuvoton chip that was found gives no fan readings: at most every 10 s, and at most three times in a row):

1. **Register numbers** of the registers that are read: 0x20 and 0x21 (the id), 0x07, 0x30 (monitoring switched on
   or not), 0x60 and 0x61 (the monitoring ports' address), and on Nuvoton 0x28 and the pin registers 0x1B, 0x1C, 0x1D, 0x2A,
   0x2D, 0x2F, 0xE0, 0xE6, 0xEB and 0xED.
2. **The keys** that open configuration mode: `0x87 0x87` for Nuvoton, then `0x87 0x01 0x55 0x55` for ITE. The id is
   asked for once before any key: a chip the firmware left open gets no key and no exit.
3. **The exits** that close it again: `0xAA` for Nuvoton; the value 2 in register 2 for ITE. Sent after each key,
   whatever happened in between, except for the four ITE chips that must be left alone.
4. **Device select** (register 0x07): the chip's monitoring device, 0x0B on Nuvoton, 0x04 on ITE. Before that,
   PawnIO's own module writes every value from 0 to 254 into this register, twice, to learn which ports the chip
   has (its function `ioctl_find_bars`). On Nuvoton chips 0x12 is written after that, to read which pins are fan outputs. The
   register is not put back to what it held before.
5. **The one lock bit** (Nuvoton only): if bit 4 of register 0x28 is set, the id is checked once more and the
   register is written back with that one bit cleared. The firmware of many boards sets it to lock the monitoring
   ports; the Linux driver and LibreHardwareMonitor clear it the same way. It is not set again when the service
   stops.

To the chip's monitoring ports (its address + 5 and + 6), every second:

6. **Register numbers** of the registers that are read (to address + 5). Voltages added more of these in Beta 0.21.0 itself,
   and no other kind of write, port or bank.
7. **The bank** (Nuvoton only): register 0x4E is written before every register read, with 0x80, 0 or 4, and set
   back to 0 after each pass. ITE chips are never written a bank; Cinder checks that the bank is 0 before and after
   and drops the pass if not.

Only with **case fan control** on, and only on Nuvoton chips, for a header the board has wired as a fan output:

8. **The header's bank** (1, 2, 3, 8, 9, 10 or 11 for headers 1 to 7), in register 0x4E.
9. **Its mode** (register 0x02 of that bank): bits 4 to 6 cleared to run it at a set speed, the byte the firmware had
   there to give it back.
10. **Its speed** (register 0x09 of that bank): 51 to 255 (20 to 100%) while Cinder runs it, the firmware's own byte once
    it is given back, and 255 when the chip doesn't take its old mode.

Nothing else is written. Never: a limit or alarm register, or a fan register of an ITE chip or without case fan control; ports 0x4E and 0x4F; the monitoring ports of
a chip whose id is not on the list. To such a chip only the keys, the id's two register numbers and the exit are
sent, at ports 0x2E and 0x2F.

The address the chip gives is checked before it is used (`superio::base`): two reads must agree, it must be between
0x100 and 0xFFF and a multiple of 8 (a Nuvoton chip may give it plus 5). On every pass the chip must still answer
as itself (Nuvoton: its maker's id 0x5CA3; ITE: its own marks), or the pass gives no reading.

## 4. Compatibility matrix

What each cell means:

- **run on real hardware**: read on the one Linux PC named at the top, in earlier versions of Cinder
  (`SUPPORT_MATRIX.md`, "Tested on real hardware"). Whether this version's build ran there is in `testing.md`,
  "Results". The Intel laptop's readings on Windows are there too.
- **unit-tested against simulated hardware, not run on real hardware**: the code is written and its automated tests
  feed it made-up registers, a simulated chip or made-up system files. This says nothing about a real PC.
- **not supported**: Cinder has no code for it.

On Linux Cinder reads through the kernel's own drivers, so its Linux tests cover the kernel's files in general, not
a processor model or chip.

| Hardware | Linux readings | Windows readings |
|---|---|---|
| Intel Core i7-12700KF (Alder Lake, model 0x97), the test PC's | Temperatures, power: run on real hardware in earlier versions; no run of this version's changed code there is recorded here (`testing.md`, "Results"). Requested voltage and limit reasons: unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Other Intel Core, Skylake to Arrow Lake (`PERF_LIMIT_MODELS`) | unit-tested against simulated hardware, not run on real hardware | A Core i7-12800HX laptop: run on real hardware (`testing.md`, "Results"). All others: unit-tested against simulated hardware, not run on real hardware |
| Intel Core, Sandy Bridge to Broadwell (`VOLTAGE_MODELS`) | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware (no detailed limit reasons) |
| Other Intel family 6: newer models, Xeon and others not on the two lists | unit-tested against simulated hardware, not run on real hardware (no voltage, no detailed limit reasons) | unit-tested against simulated hardware, not run on real hardware (no voltage, no detailed limit reasons) |
| Intel Atom models 0x37, 0x4A, 0x4C, 0x4D, 0x5A, 0x75 | unit-tested against simulated hardware, not run on real hardware | Temperatures: unit-tested against simulated hardware, not run on real hardware. Power and power limits: not supported |
| Intel families other than 6 | unit-tested against simulated hardware, not run on real hardware (whatever the kernel's drivers give) | not supported |
| AMD 17h, 19h, 1Ah, models in the die table | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| AMD 17h, 19h, 1Ah, other models | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware (processor temperature and power only) |
| AMD before family 17h, Hygon | unit-tested against simulated hardware, not run on real hardware (whatever the kernel's drivers give) | not supported |
| Nuvoton NCT6798D, the test PC's | Fan speeds, temperatures and voltages: run on real hardware, Beta 0.21.0 itself included (`testing.md`, "Results") | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6791D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6792D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6793D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6795D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6796D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6797D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| Nuvoton NCT6799D | unit-tested against simulated hardware, not run on real hardware | unit-tested against simulated hardware, not run on real hardware |
| ITE IT8620E | Fan speeds, temperatures and voltages, where the kernel has a driver for the chip: unit-tested against simulated hardware, not run on real hardware. Fan control: not supported | unit-tested against simulated hardware, not run on real hardware |
| ITE IT8628E | as IT8620E | unit-tested against simulated hardware, not run on real hardware |
| ITE IT8686E | as IT8620E | unit-tested against simulated hardware, not run on real hardware |
| ITE IT8688E | as IT8620E | read on one real board (Gigabyte B550M AORUS PRO-P); the values were not checked against another program |
| ITE IT8689E | as IT8620E | unit-tested against simulated hardware, not run on real hardware |
| Any other sensor chip | Sensors rows where the kernel has a driver for it; fans on Overview too for the chips in SUPPORT_MATRIX.md's table: unit-tested against simulated hardware, not run on real hardware | not supported |

On Linux Cinder knows more chips than these. The whole record, with each chip's driver and the boards whose voltages
have names, is in [SUPPORT_MATRIX.md](../../SUPPORT_MATRIX.md), "Beta 0.21.0's new parts". Fans can only
be set on the chips the kernel's `nct6775` driver shows under a name that starts with `nct67`.

## 5. Windows and Linux after this work

`audit.md`, section 1, has the same table for Beta 0.20.0, before this work. Rows that say "as before" were not part
of it. "Service" on Windows is Cinder's hardware service with PawnIO; on Linux it is Cinder's background service.

| Feature | Linux now | Windows now | What still differs, and why |
|---|---|---|---|
| CPU utilization | as before | as before | Nothing that matters. |
| GPU monitoring | as before | as before | As before. |
| CPU temperatures | The kernel's sensor drivers: package, Intel per core, AMD per die. "Hottest core" is the hottest core's (AMD: the hottest die's) own reading; the stress test's heat stop goes by the hotter of it and the package reading. | The service: package, Intel per core. AMD's dies are read and the hottest of them is shown as "hottest die"; they have no rows of their own. The temperature alert is offered. | Windows needs PawnIO and the service, Linux needs nothing. Windows knows the AMD families and models in section 1 only; Linux knows what its kernel knows. Not run on real Windows hardware. |
| CPU power | The kernel's energy counter, usually through the service. The energy zone is now picked by name. No power is worked out across a sleep. | The service, from the processor's energy counter. Total power is processor plus graphics card. | Both need their service on most PCs. Windows: none on six Atom models. Linux: the `zenpower` fallback has no Windows twin. |
| CPU voltage | Intel only, through the service. | Intel only, through the service, by the same code and the same model lists. | AMD on neither. It is the requested voltage on both, and labeled so. |
| Per-core clocks | as before | The average is now the mean of the cores' own clocks, as on Linux. | Windows still works a core's clock out from a performance percentage; never run on a real processor. |
| Thermal throttling history | as before | With the service on Intel: the processor's own reasons. A firmware thermal zone is kept apart from them and named as the zone's. | Linux has Intel's counters of how long; Windows sees only what holds the processor back at the moment it looks, once a second. AMD desktop processors on neither. |
| Power/current limit detection | Intel, through the service. | Intel, through the service, by the same code. | AMD on neither: no documented register. |
| Motherboard temperatures and voltages | Sensors rows for every chip the kernel has a driver for, with names from the same record as on Windows. | Sensors rows under "Motherboard (chip)", for the 13 chips of section 3, when switched on. | Windows: opt-in, experimental, 13 chips, the first chip only, none run on a real board. |
| Case fan monitoring | One chip's fans on Overview, a second one's on Sensors; all can be renamed. | The chip's fan inputs, for the 13 chips of section 3, when switched on. | Windows: none of it run on a real board. |
| Fan control | Case fans through the service. Now also: a header whose speed can't be set goes back to the motherboard, and a temperature that goes missing puts custom fans at full speed. | Graphics card fans, and since Beta 0.21.2 case fans on the 8 Nuvoton chips (beta, off by default). | Windows: never run on a real board; only while Cinder is open; only NVIDIA cards' temperatures; no speed below 20%; no ITE chips. |
| CPU tuning | as before | as before | As before. |
| CPU power limits | Intel PL1/PL2 can be set. A PL2 below PL1 is now refused by the service too. | Intel PL1, PL2, whether each is switched on, PL1's time window and the firmware's lock are shown, read by the service. Not changed. | Setting them on Windows: left out. It needs a way to send requests into the service and a tested processor. |
| GPU tuning | as before | as before | As before. |
| Hardware health | as before | as before | As before. |
| Storage monitoring | as before | as before | As before. |
| Drive benchmarking | as before | as before | As before. |
| Game detection | as before | as before | As before. |
| Per-game performance history | as before | Sessions take the processor's temperature and power from the same readings as the pages, so they have them once the service reads. Held-back time is called the processor's own when its reasons were read. | Linux: no frame rates. |
| Stress testing | as before | A processor test can stop for heat once the processor's temperature is read. | Windows: the single-core test is still not tied to one core. Linux: nothing keeps the PC awake. |
| VRR diagnostics | as before | as before | As before. |
| Update | as before | as before | Neither system's update replaces the privileged copy. On Windows the Settings card then offers **Update…** for the hardware service, with a permission prompt. |
| Game overlay | as before | The processor's temperature and power lines are offered, and are left out while there is no reading. | Windows: still not over exclusive fullscreen. |
