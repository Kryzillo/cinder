//! Which motherboards and sensor chips Cinder knows, and how surely: the compatibility record. Pure data and lookup,
//! used on both systems and always in the app (never in Windows' service), so that it can grow without a new set-up.
//!
//! A sensor chip measures at its own pins. A few of its supplies are wired inside the chip and are the same on every
//! board (`rail`); everything else (+12 V, +5 V, memory…) comes through resistors the board's maker chose, and nothing
//! in the chip says which or how large. So such a reading only gets a name and a multiplier from an entry in `BOARDS`,
//! each with its source; without one it stays "Voltage N" at the pin's value, and says so. A guess would be a made-up
//! reading.
//!
//! Sources, facts only (which input, which supply, which resistors):
//! - LibreHardwareMonitor, commit d907029661701c91133ce68d8506f4613ec0352d,
//!   LibreHardwareMonitorLib/Hardware/Motherboard/SuperIOHardware.cs ("LHM" and the line); board names from
//!   Identification.cs beside it. LHM gives the pin as the converter sees it, Linux doubles some inputs first (its
//!   scale_in tables, and `internal` in it87.c): the multipliers here are what is left to do after Linux's.
//! - lm-sensors, commit cb9a02a34035bfac3029cc1f4d981d099586a2cf, configs/ ("lm-sensors" and the file).
//! - Linux, commit a79543c10b2022bbe6bc557a4c2f945f3b959e9e, drivers/hwmon/{nct6775-core,nct6683,it87,
//!   asus-ec-sensors,asus_wmi_sensors}.c and drivers/platform/x86/gigabyte-wmi.c: the chips, their labels and scaling.

/// A sensor chip (or a firmware interface that stands in for one).
#[derive(Debug, PartialEq)]
pub struct Chip {
    /// The name Linux's driver gives it, which is also what `Board::chip` means.
    pub hwmon: &'static str,
    pub name: &'static str,
    /// Linux's driver for it.
    pub driver: &'static str,
    /// Whether fan speeds, temperatures and voltages are read.
    pub reads: [bool; 3],
    /// Linux: its readings were looked at on a real board. No chip's have been on Windows.
    pub seen: bool,
    /// Linux's driver labels its inputs with what they measure on this board, not with the chip's pin names.
    named: bool,
}

const fn chip(hwmon: &'static str, name: &'static str, driver: &'static str) -> Chip {
    Chip { hwmon, name, driver, reads: [true; 3], seen: false, named: false }
}

/// The chips Cinder takes for the motherboard's. On Linux whatever the driver reports of them is read; Windows' part
/// is `superio`'s. Case fans are only ever set on the NCT67xx chips, on Linux (`tune::case_fan_hwmon`).
pub static CHIPS: &[Chip] = &[
    chip("nct5525", "Nuvoton NCT5525D", "nct6775"),
    chip("nct6106", "Nuvoton NCT6106D", "nct6775"),
    chip("nct6116", "Nuvoton NCT6116D", "nct6775"),
    chip("nct6126", "Nuvoton NCT6126D", "nct6775"),
    chip("nct6775", "Nuvoton NCT6775F", "nct6775"),
    chip("nct6776", "Nuvoton NCT6776F", "nct6775"),
    chip("nct6779", "Nuvoton NCT6779D", "nct6775"),
    chip("nct6791", "Nuvoton NCT6791D", "nct6775"),
    chip("nct6792", "Nuvoton NCT6792D", "nct6775"),
    chip("nct6793", "Nuvoton NCT6793D", "nct6775"),
    chip("nct6795", "Nuvoton NCT6795D", "nct6775"),
    chip("nct6796", "Nuvoton NCT6796D", "nct6775"),
    chip("nct6797", "Nuvoton NCT6797D", "nct6775"),
    Chip { seen: true, ..chip("nct6798", "Nuvoton NCT6798D", "nct6775") },
    chip("nct6799", "Nuvoton NCT6799D", "nct6775"),
    chip("nct6683", "Nuvoton NCT6683D", "nct6683"),
    chip("nct6686", "Nuvoton NCT6686D", "nct6683"),
    chip("nct6687", "Nuvoton NCT6687D", "nct6683"),
    chip("it8603", "ITE IT8603E", "it87"),
    chip("it8607", "ITE IT8607E", "it87"),
    chip("it8613", "ITE IT8613E", "it87"),
    chip("it8620", "ITE IT8620E", "it87"),
    chip("it8622", "ITE IT8622E", "it87"),
    chip("it8628", "ITE IT8628E", "it87"),
    chip("it8686", "ITE IT8686E", "it87"),
    // (Linux's own it87 doesn't know this one; the version kept outside Linux does)
    chip("it8688", "ITE IT8688E", "it87"),
    chip("it8689", "ITE IT8689E", "it87"),
    chip("it8712", "ITE IT8712F", "it87"),
    chip("it8716", "ITE IT8716F", "it87"),
    chip("it8718", "ITE IT8718F", "it87"),
    chip("it8720", "ITE IT8720F", "it87"),
    chip("it8721", "ITE IT8721F", "it87"),
    chip("it8728", "ITE IT8728F", "it87"),
    chip("it8732", "ITE IT8732F", "it87"),
    chip("it8771", "ITE IT8771E", "it87"),
    chip("it8772", "ITE IT8772E", "it87"),
    chip("it8781", "ITE IT8781F", "it87"),
    chip("it8782", "ITE IT8782F", "it87"),
    chip("it8783", "ITE IT8783E/F", "it87"),
    chip("it8786", "ITE IT8786E", "it87"),
    chip("it8790", "ITE IT8790E", "it87"),
    chip("it8792", "ITE IT8792E", "it87"),
    chip("it87952", "ITE IT87952E", "it87"),
    chip("it87", "ITE IT8705F", "it87"),
    Chip { named: true, ..chip("asusec", "ASUS embedded controller", "asus-ec-sensors") },
    Chip { named: true, ..chip("asus_wmi_sensors", "ASUS firmware sensors", "asus_wmi_sensors") },
    Chip { reads: [false, true, false], ..chip("gigabyte_wmi", "Gigabyte firmware sensors", "gigabyte-wmi") },
];

/// By the name Linux's driver gives the chip, or the one Windows' service gives it.
pub fn chip_of(name: &str) -> Option<&'static Chip> {
    CHIPS.iter().find(|c| c.hwmon == name || c.name == name)
}

/// How surely an entry's names and multipliers are this board's. Nothing here was checked against a meter: an entry
/// that was gets a value of its own once there is one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sure {
    /// A public list has this very board.
    Listed,
    /// A public list has another board of the same maker, chipset family and sensor chip.
    Sibling,
}

/// Boards that share one wiring.
#[derive(Debug, PartialEq)]
pub struct Board {
    /// How the maker's name starts in the firmware's table.
    pub maker: &'static str,
    pub models: &'static [&'static str],
    pub chip: &'static str,
    pub sure: Sure,
    /// The program whose list it is, then the place in it.
    pub source: &'static str,
    /// Input number as Linux counts it, supply, and what Linux's value is multiplied by.
    pub volts: &'static [(u8, &'static str, f32)],
    /// The chip's name for an input, and what it measures.
    pub temps: &'static [(&'static str, &'static str)],
}

const VCORE: &str = "Processor core (Vcore)";
const DRAM: &str = "Memory (DRAM)";
const SOC: &str = "Processor SoC";
const SA: &str = "System agent (VCCSA)";
const AUX: &str = "Processor input auxiliary";
const VRM: &str = "Voltage regulator (VRM)";
const MOS: &str = "Voltage regulator (VRM MOS)";
const SLOT: &str = "PCIe x16 slot";
const BOARD_CPU: &str = "Processor, as the board reads it";

// A reading whose line in the source carries a doubt ("this is wrong", "probably not updating properly", "total guess")
// has no name here.
pub static BOARDS: &[Board] = &[
    // The PC Cinder is developed on. No list has it; TUF B760M-PLUS WIFI D4 (LHM 9316) and four ROG boards for the
    // same processors (LHM 9531 to 9694) share these. Its raw 1.008, 1.008 and 1.344 V come out as 5.04, 12.10 and
    // 1.34 V, which fits and proves nothing. Vcore's divider differs among them, so it isn't named here.
    Board { maker: "ASUS", models: &["TUF GAMING Z690-PLUS WIFI D4"], chip: "nct6798", sure: Sure::Sibling, source: "LibreHardwareMonitor 9316 (TUF GAMING B760M-PLUS WIFI D4)", volts: &[(1, "+5V", 5.0), (4, "+12V", 12.0), (10, DRAM, 1.0)], temps: &[] },
    Board { maker: "ASUS", models: &["TUF GAMING B760M-PLUS WIFI D4"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9316", volts: &[(0, VCORE, 1.0 + 15.0 / 136.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (10, DRAM, 1.0)], temps: &[] },
    Board { maker: "ASUS", models: &["ROG MAXIMUS Z690 FORMULA", "ROG MAXIMUS Z690 HERO", "ROG MAXIMUS Z690 EXTREME GLACIAL", "ROG MAXIMUS Z790 DARK HERO", "ProArt B760-CREATOR D4"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9531, 9574, 9619, 9694, 10405", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (12, "Chipset (PCH)", 1.0)], temps: &[] },
    Board { maker: "ASUS", models: &["ROG STRIX B760-I GAMING WIFI"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9736", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (10, "Memory controller", 1.0)], temps: &[("AUXTIN0", VRM)] },
    // (the two lists disagree on where this board's +5 V is, so it is left out)
    Board { maker: "ASUS", models: &["TUF GAMING X570-PLUS (WI-FI)"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9236; lm-sensors Asus/TUF-GAMING-X570-PLUS.conf", volts: &[(0, VCORE, 1.0), (4, "+12V", 12.0)], temps: &[] },
    Board { maker: "ASUS", models: &["ROG STRIX B550-F GAMING (WI-FI)"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9972", volts: &[(0, VCORE, 2.0), (1, "+5V", 5.0), (4, "+12V", 12.0)], temps: &[] },
    // (their +5 V and +12 V are doubted there)
    Board { maker: "ASUS", models: &["ROG STRIX B550-I GAMING", "ROG STRIX X570-I GAMING"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 9799, 9920", volts: &[(0, VCORE, 2.0)], temps: &[] },
    Board { maker: "ASUS", models: &["PRIME Z370-A", "Z170-A", "ROG MAXIMUS X APEX", "ROG MAXIMUS X HERO (WI-FI AC)"], chip: "nct6793", sure: Sure::Listed, source: "lm-sensors Asus/PRIME-Z370-A.conf; LibreHardwareMonitor 9131, 9167, 9497", volts: &[(0, VCORE, 2.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (6, "Processor graphics", 2.0), (10, DRAM, 2.0), (11, SA, 1.0), (12, "Chipset (PCH)", 1.0), (14, "Processor I/O (VCCIO)", 1.0)], temps: &[] },
    Board { maker: "ASUS", models: &["PRIME B650-PLUS"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 10039", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (10, "Processor memory interface (VDDIO)", 1.0)], temps: &[] },
    // (Vcore is marked wrong there for the ProArt and the three STRIX X670E boards)
    Board { maker: "ASUS", models: &["ProArt X670E-CREATOR WIFI"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 10171", volts: &[(1, "+5V", 5.0), (4, "+12V", 12.0)], temps: &[] },
    Board { maker: "ASUS", models: &["TUF GAMING A620M-PLUS"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 9998", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.02), (4, "+12V", 11.98)], temps: &[] },
    Board { maker: "ASUS", models: &["ROG STRIX X670E-E GAMING WIFI"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 10107", volts: &[(1, "+5V", 5.0), (4, "+12V", 12.0)], temps: &[("CPUTIN", VRM)] },
    Board { maker: "ASUS", models: &["ROG STRIX X670E-A GAMING WIFI", "ROG STRIX X670E-F GAMING WIFI"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 10107", volts: &[(1, "+5V", 5.0), (4, "+12V", 12.0)], temps: &[] },
    Board { maker: "ASUS", models: &["ROG CROSSHAIR X670E HERO", "ROG CROSSHAIR X670E GENE"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 10071", volts: &[(0, VCORE, 1.0 + 15.0 / 136.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (6, SOC, 1.0 + 9.0 / 82.0), (13, "Processor memory interface (VDDIO)", 1.0 + 9.0 / 82.0)], temps: &[] },
    Board { maker: "ASRock", models: &["Z690 Extreme", "Z690 Extreme WiFi 6E"], chip: "nct6798", sure: Sure::Listed, source: "LibreHardwareMonitor 8622; lm-sensors ASRock/Z690_Extreme.conf", volts: &[(0, VCORE, 1.0), (1, "+5V", 3.0), (4, "+12V", 12.0), (5, AUX, 2.0), (6, DRAM, 1.0), (11, "Chipset (0.82 V)", 1.0), (12, "Chipset (1.05 V)", 1.0), (13, SA, 2.0)], temps: &[] },
    // Linux and lm-sensors take this board's chip, an NCT6796D-E, for an NCT6798D
    Board { maker: "ASRock", models: &["B550 Steel Legend"], chip: "nct6798", sure: Sure::Listed, source: "lm-sensors ASRock/B550-Steel-Legend.conf", volts: &[(1, "+5V", 3.0), (4, "+12V", 6.6), (5, SOC, 1.0), (6, DRAM, 1.0), (14, "Processor (1.8 V)", 2.0)], temps: &[] },
    Board { maker: "ASRock", models: &["B650M-C", "X870E Taichi"], chip: "nct6799", sure: Sure::Listed, source: "LibreHardwareMonitor 8872, 8930", volts: &[(0, VCORE, 1.0), (1, "+12V", 6.6), (4, "+5V", 3.0), (10, SOC, 1.0)], temps: &[] },
    Board { maker: "Micro-Star", models: &["B450-A PRO (MS-7B86)"], chip: "nct6797", sure: Sure::Listed, source: "LibreHardwareMonitor 10674", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (12, SOC, 1.0), (13, DRAM, 2.0)], temps: &[("AUXTIN0", MOS), ("AUXTIN2", "Chipset (PCH)")] },
    Board { maker: "Micro-Star", models: &["B360M PRO-VDH (MS-7B24)"], chip: "nct6797", sure: Sure::Listed, source: "LibreHardwareMonitor 10646", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (10, SA, 1.0), (13, DRAM, 2.0)], temps: &[] },
    Board { maker: "Micro-Star", models: &["MPG Z390 GAMING EDGE AC (MS-7B17)"], chip: "nct6797", sure: Sure::Listed, source: "LibreHardwareMonitor 10835", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0)], temps: &[("CPUTIN", MOS), ("AUXTIN0", "M.2 slot"), ("AUXTIN1", "PCIe slot"), ("AUXTIN2", "Processor socket")] },
    Board { maker: "Micro-Star", models: &["Z270 PC MATE (MS-7A72)"], chip: "nct6795", sure: Sure::Listed, source: "LibreHardwareMonitor 10710", volts: &[(0, VCORE, 1.0), (1, "+5V", 5.0), (4, "+12V", 12.0), (10, SA, 1.0), (12, "Chipset (PCH)", 1.0), (13, DRAM, 2.0)], temps: &[] },
    Board { maker: "Gigabyte", models: &["Z690 AORUS ELITE", "Z690 AORUS ELITE AX", "Z690 GAMING X", "Z790 AORUS ELITE", "Z790 AORUS ELITE AX", "B760 GAMING X", "B760 GAMING X AX", "B760M AORUS ELITE", "B760M AORUS ELITE AX", "B760M DS3H"], chip: "it8689", sure: Sure::Listed, source: "LibreHardwareMonitor 4302, 4493", volts: &[(0, VCORE, 1.0), (1, "+3.3V", 1.649), (2, "+12V", 6.0), (3, "+5V", 2.5), (5, AUX, 1.0)], temps: GIGABYTE_INTEL },
    Board { maker: "Gigabyte", models: &["Z690 AORUS ELITE AX DDR4", "Z690 GAMING X DDR4 V2", "Z790 AORUS ELITE AX DDR4", "B660 GAMING X DDR4", "B760 GAMING X AX DDR4", "B760M DS3H DDR4", "B760M DS3H AX DDR4"], chip: "it8689", sure: Sure::Listed, source: "LibreHardwareMonitor 4137, 4385", volts: &[(0, VCORE, 1.0), (1, "+3.3V", 1.649), (2, "+12V", 6.0), (3, "+5V", 2.5), (5, AUX, 1.0), (6, DRAM, 1.0)], temps: GIGABYTE_INTEL },
    Board { maker: "Gigabyte", models: &["B650 EAGLE AX", "B650 AORUS ELITE", "B650 AORUS ELITE AX", "B650 GAMING X AX"], chip: "it8689", sure: Sure::Listed, source: "LibreHardwareMonitor 2012", volts: &[(0, VCORE, 1.0), (1, "+3.3V", 1.649), (2, "+12V", 6.0), (3, "+5V", 2.5), (4, SOC, 1.0), (6, "Memory supply (5 V)", 2.5)], temps: &[("Temperature 1", "System"), ("Temperature 2", "Chipset (PCH)"), ("Temperature 3", BOARD_CPU), ("Temperature 4", SLOT), ("Temperature 5", MOS), ("Temperature 6", "SoC regulator (VSoC MOS)")] },
    Board { maker: "Gigabyte", models: &["X570 AORUS MASTER", "X570 AORUS ULTRA", "X570 AORUS PRO", "X570 GAMING X", "B550 AORUS MASTER", "B550 AORUS PRO", "B550 AORUS PRO AC", "B550 AORUS PRO AX", "B550 AORUS ELITE", "B550 AORUS ELITE AX", "B550 GAMING X"], chip: "it8688", sure: Sure::Listed, source: "LibreHardwareMonitor 2161, 2191, 2220, 2536, 2569", volts: &[(0, VCORE, 1.0), (1, "+3.3V", 1.649), (2, "+12V", 6.0), (3, "+5V", 2.5), (4, SOC, 1.0), (5, "Processor VDDP", 1.0), (6, DRAM, 1.0), (7, "+3.3V standby", 2.0)], temps: &[("Temperature 1", "System"), ("Temperature 3", BOARD_CPU), ("Temperature 4", SLOT), ("Temperature 5", MOS), ("Temperature 6", "Chipset (PCH)")] },
    // (lm-sensors calls its +3.3 V divider for this board a total guess)
    Board { maker: "Gigabyte", models: &["B550 VISION D"], chip: "it8688", sure: Sure::Listed, source: "LibreHardwareMonitor 2536; lm-sensors Gigabyte/GA-B550-VISION-D.conf", volts: &[(0, VCORE, 1.0), (2, "+12V", 6.0), (3, "+5V", 2.5), (4, SOC, 1.0), (5, "Processor VDDP", 1.0), (6, DRAM, 1.0), (7, "+3.3V standby", 2.0)], temps: &[("Temperature 1", "System"), ("Temperature 3", BOARD_CPU), ("Temperature 4", SLOT), ("Temperature 5", MOS), ("Temperature 6", "Chipset (PCH)")] },
];

const GIGABYTE_INTEL: &[(&str, &str)] = &[("Temperature 1", "System"), ("Temperature 2", "Chipset (PCH)"), ("Temperature 3", BOARD_CPU), ("Temperature 4", SLOT), ("Temperature 5", MOS), ("Temperature 6", "System 2")];

/// The entry for a board by the firmware's names for it: the model in full, whatever the case. Gigabyte ends some
/// models in "-CF" on some revisions.
pub fn find(maker: &str, model: &str) -> Option<&'static Board> {
    let model = model.trim();
    let model = model.strip_suffix("-CF").unwrap_or(model);
    BOARDS.iter().find(|b| maker.trim().get(..b.maker.len()).is_some_and(|m| m.eq_ignore_ascii_case(b.maker)) && b.models.iter().any(|m| m.eq_ignore_ascii_case(model)))
}

/// The inputs a chip feeds inside itself, or that its maker names for one use: the same on every board. (Not Nuvoton's
/// input 9, "VTT": the lists have the chipset's, the memory's and a 1.8 V supply on it.)
fn rail(hwmon: &str, input: u8) -> Option<&'static str> {
    // (the older NCT67xx count their inputs another way)
    let nuvoton = hwmon == "nct6779" || hwmon.starts_with("nct679");
    let ite = matches!(hwmon, "it8620" | "it8628" | "it8686" | "it8689");
    Some(match input {
        0 if nuvoton => "Processor core pin · CPUVC",
        2 if nuvoton => "+3.3V analog · AVSB",
        3 if nuvoton => "+3.3V · 3VCC",
        7 if nuvoton || ite => "+3.3V standby · 3VSB",
        8 if nuvoton || ite || hwmon == "it8688" => "Clock battery · VBAT",
        9 if hwmon == "it8689" => "+3.3V analog · AVCC3",
        _ => return None,
    })
}

/// What a driver's own label for an input means; None for one that only names a pin ("AUXTIN1", "VIN4", "Diode 0").
fn meaning(label: &str) -> Option<&'static str> {
    Some(match label {
        "SYSTIN" => "System",
        "CPUTIN" => "CPU socket",
        "PCH_CHIP_TEMP" | "PCH CHIP" => "Chipset",
        "PCH_CPU_TEMP" | "PCH CPU" => "Processor, through the chipset",
        "PCH_CHIP_CPU_MAX_TEMP" | "PCH CHIP CPU MAX" => "Hotter of processor and chipset",
        "PECI Agent 0" | "PECI 0.0" => "Processor, through PECI",
        "TSI0_TEMP" | "AMD TSI Addr 98h" => "Processor, through TSI",
        "VCC" => "+3.3V",
        "3VSB" | "VSB" => "+3.3V standby",
        "5VSB" => "+5V standby",
        "AVSB" | "AVCC" => "+3.3V analog",
        "VTT" => "Processor termination",
        "Vbat" | "VBAT" => "Clock battery",
        _ => return None,
    })
}

/// How a row of the motherboard's chip is shown. Its `Sensor::label` stays as it always was: saved overlay lines on
/// Windows find their sensor by it.
#[derive(Clone, Debug, PartialEq)]
pub struct Tag {
    pub name: String,
    /// Something says what the input measures. The rest may not be connected to anything.
    pub known: bool,
    /// What the value read is multiplied by.
    pub scale: f32,
    /// A fan input: its key in `Settings::fan_names`.
    pub fan: Option<String>,
    /// For hovering over it.
    pub note: String,
}

const PIN: &str = "Measured at the chip's pin. Cinder doesn't know which supply this board connects here.";
const CORE_PIN: &str = "Measured at the chip's pin for the processor's core voltage. Some boards lower it on the way there, so the real voltage can be higher.";
const INSIDE: &str = "Measured by the sensor chip.";
const LOOSE: &str = "The chip reports this input, but nothing says what it measures on this board. It may not be connected to anything, and then the number means nothing.";
const SOCKET: &str = "The board's own input for the processor socket. Some boards leave it unconnected. It is never the processor's own temperature.";

/// The motherboard's sensor chips found in this PC, and the entry for the board.
#[derive(Clone, Debug, Default)]
pub struct Found {
    pub chips: Vec<&'static Chip>,
    pub board: Option<&'static Board>,
    /// Inputs 9 to 11 of an NCT6798D or NCT6799D may come at half their value: Linux before 6.5 didn't double them,
    /// and whether a distribution's older kernel has the correction (13558a2e6341) can't be told from its version.
    halved: bool,
}

impl Found {
    /// `kernel`: Linux's version; empty on Windows, where Cinder does the scaling itself.
    pub fn new<'a>(maker: &str, model: &str, hwmons: impl IntoIterator<Item = &'a str>, kernel: &str) -> Found {
        let mut chips: Vec<&'static Chip> = Vec::new();
        for c in hwmons.into_iter().filter_map(chip_of) {
            if !chips.contains(&c) {
                chips.push(c);
            }
        }
        let mut version = kernel.split(|c: char| !c.is_ascii_digit()).map(|n| n.parse::<u32>().unwrap_or(0));
        let version = (version.next().unwrap_or(0), version.next().unwrap_or(0));
        let board = find(maker, model).filter(|b| chips.iter().any(|c| c.hwmon == b.chip));
        Found { chips, board, halved: !kernel.is_empty() && version < (6, 5) }
    }

    /// The tag of input `n` of `chip`: `kind` is Linux's word ("temp", "in", "fan"…), `label` the driver's label or on
    /// Windows the service's name for it, `fans` whether this is the chip `Info::fan_headers` are of.
    pub fn tag(&self, chip: &Chip, kind: &str, n: u8, label: Option<&str>, fans: bool) -> Tag {
        let label = label.map(str::trim).filter(|l| !l.is_empty());
        let tag = |name: String, known: bool, note: &str| Tag { name, known, scale: 1.0, fan: None, note: note.into() };
        let named = |label: &str| if chip.named || label.starts_with('+') { Some(label.to_string()) } else { meaning(label).map(|m| format!("{m} · {label}")) };
        let board = self.board.filter(|b| b.chip == chip.hwmon);
        match kind {
            "fan" => Tag { fan: Some(if fans { n.to_string() } else { format!("{}/{n}", chip.hwmon) }), ..tag(label.map_or_else(|| format!("Fan {n}"), Into::into), true, "") },
            "temp" => {
                let raw = label.map_or_else(|| format!("Temperature {n}"), Into::into);
                if let Some((b, t)) = board.and_then(|b| Some((b, b.temps.iter().find(|t| t.0 == raw)?))) {
                    return tag(format!("{} · {raw}", t.1), true, &format!("What this input measures is {}.", b.told()));
                }
                match named(&raw) {
                    Some(name) => tag(name, true, if raw == "CPUTIN" { SOCKET } else { "" }),
                    None => tag(raw, false, LOOSE),
                }
            }
            "in" => {
                // a driver that labels an input has also scaled it
                if let Some(name) = label.and_then(named) {
                    return tag(name, true, INSIDE);
                }
                let sure = !(self.halved && matches!(chip.hwmon, "nct6798" | "nct6799") && (9..=11).contains(&n));
                if let Some((b, &(_, name, scale))) = board.filter(|_| sure).and_then(|b| Some((b, b.volts.iter().find(|v| v.0 == n)?))) {
                    return Tag { scale, ..tag(name.into(), true, &format!("Measured by the sensor chip. Which supply it is, and the board's divider, are {}.", b.told())) };
                }
                match rail(chip.hwmon, n).filter(|_| sure) {
                    Some(name) => tag(name.into(), true, if n == 0 { CORE_PIN } else { INSIDE }),
                    None => tag(label.map_or_else(|| format!("Voltage {n}"), |l| format!("Voltage {n} · {l}")), false, PIN),
                }
            }
            _ => tag(label.map_or_else(|| format!("{} {n}", if kind == "curr" { "Current" } else { "Input" }), Into::into), chip.named, ""),
        }
    }

    /// The tag of one of Windows' rows, which only have the service's label and a unit.
    #[cfg(any(windows, test))]
    pub fn row(&self, label: &str, unit: &str) -> Option<Tag> {
        let n = label.rsplit(' ').next().and_then(|n| n.parse().ok()).unwrap_or(0);
        Some(match unit {
            "RPM" => self.tag(self.chips.first()?, "fan", n, None, true),
            "V" => self.tag(self.chips.first()?, "in", n, None, true),
            _ => self.tag(self.chips.first()?, "temp", n, Some(label), true),
        })
    }

    /// The System page's lines on where the board's readings come from and how surely.
    pub fn lines(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for c in &self.chips {
            out.push(("Sensor chip", if cfg!(windows) { c.name.into() } else { format!("{} ({} driver)", c.name, c.driver) }));
            out.push(("Cinder reads its", ["fans", "temperatures", "voltages"].into_iter().zip(c.reads).filter(|w| w.1).map(|w| w.0).collect::<Vec<_>>().join(", ")));
            out.push(("Tested with", if c.seen && !cfg!(windows) { "A real board with this chip" } else { "Simulated readings only" }.into()));
        }
        if !self.chips.is_empty() {
            out.push(("Sensor names", match self.board.map(|b| b.sure) {
                None => "The chip's own: board not in Cinder's list",
                Some(Sure::Listed) => "From a public list, not checked",
                Some(Sure::Sibling) => "From a similar board's entry, not checked",
            }.into()));
        }
        out
    }
}

impl Board {
    /// Where the entry comes from and how sure it is, to follow "are".
    fn told(&self) -> String {
        let program = self.source.split(' ').next().unwrap_or_default();
        match self.sure {
            Sure::Listed => format!("from a public list ({program}), not checked against a meter"),
            Sure::Sibling => format!("from a public list's entry for a similar board ({program}), not checked against a meter"),
        }
    }
}

/// What a motherboard chip's raw reading is worth: a temperature input with nothing connected reads zero, below zero
/// (-55, -128) or near the top (125, 127), and a voltage input that isn't in use reads zero. Those are no readings.
pub fn reading(unit: &str, value: f32) -> f32 {
    let real = match unit {
        "°C" => value > 0.0 && value < 125.0,
        "V" => value > 0.0,
        _ => true,
    };
    if real { value } else { f32::NAN }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(model: &str, hwmon: &str, kernel: &str) -> Found {
        Found::new("ASUSTeK COMPUTER INC.", model, [hwmon], kernel)
    }

    #[test]
    fn the_record_holds_together() {
        use std::collections::HashSet;
        let mut seen = HashSet::new();
        assert!(CHIPS.iter().all(|c| seen.insert(c.hwmon)), "a chip twice");
        let mut seen = HashSet::new();
        for b in BOARDS {
            for m in b.models {
                assert!(seen.insert((b.maker, m.to_lowercase())), "{m} twice");
                assert!(std::ptr::eq(find(b.maker, m).unwrap(), b), "{m} isn't found by its own name");
            }
            assert!(chip_of(b.chip).is_some(), "{}: {} isn't a chip Cinder knows", b.models[0], b.chip);
            let mut inputs = HashSet::new();
            for &(n, name, scale) in b.volts {
                assert!(inputs.insert(n) && n < 15 && !name.is_empty() && (1.0..=12.0).contains(&scale), "{}: input {n}", b.models[0]);
                // the chip's own supplies are never renamed (the IT8688E's standby isn't one: Linux doesn't know that chip)
                assert!(n == 0 || rail(b.chip, n).is_none(), "{}: input {n} is the chip's own", b.models[0]);
            }
            let mut temps = HashSet::new();
            assert!(b.temps.iter().all(|t| temps.insert(t.0)), "{}", b.models[0]);
            assert!(["LibreHardwareMonitor ", "lm-sensors "].iter().any(|p| b.source.starts_with(p)), "{}: no source", b.models[0]);
        }
        // every chip Windows' service reads is in it, under the name the service gives
        assert!(crate::hw::superio::SUPPORTED.iter().all(|c| chip_of(c.0).is_some_and(|known| known.reads == [true; 3])));
    }

    #[test]
    fn a_board_is_only_found_by_its_whole_name_and_with_its_chip() {
        assert!(find("Gigabyte Technology Co., Ltd.", "B550 VISION D-CF").is_some() && find("GIGABYTE", "b550 vision d").is_some());
        assert!(find("Micro-Star International Co., Ltd.", "B450-A PRO (MS-7B86)").is_some());
        for (maker, model) in [("ASUSTeK COMPUTER INC.", "TUF GAMING Z690-PLUS WIFI"), ("ASRock", "TUF GAMING Z690-PLUS WIFI D4"), ("", ""), ("AS", "Z170-A"), ("Ä", "Z170-A"), ("ASUSTeK COMPUTER INC.", "Default string")] {
            assert!(find(maker, model).is_none(), "{maker} {model}");
        }
        assert!(found("TUF GAMING Z690-PLUS WIFI D4", "nct6799", "").board.is_none(), "another chip than the entry's");
        assert!(found("TUF GAMING Z690-PLUS WIFI D4", "coretemp", "").chips.is_empty());
    }

    #[test]
    fn a_listed_supply_is_multiplied_and_an_unlisted_one_stays_at_its_pin() {
        let f = found("TUF GAMING Z690-PLUS WIFI D4", "nct6798", "7.3.9-valve1");
        let volt = |f: &Found, n: u8| f.tag(f.chips[0], "in", n, None, true);
        let twelve = volt(&f, 4);
        assert_eq!((twelve.name.as_str(), twelve.known, twelve.scale), ("+12V", true, 12.0));
        assert!(twelve.note.contains("a similar board (LibreHardwareMonitor), not checked against a meter"), "{}", twelve.note);
        assert_eq!((volt(&f, 0).name.as_str(), volt(&f, 0).note.as_str(), volt(&f, 7).name.as_str()), ("Processor core pin · CPUVC", CORE_PIN, "+3.3V standby · 3VSB"));
        assert_eq!((volt(&f, 5).name.as_str(), volt(&f, 5).known, volt(&f, 5).scale, volt(&f, 5).note.as_str()), ("Voltage 5", false, 1.0, PIN));
        assert_eq!(f.lines().last().unwrap().1, "From a similar board's entry, not checked");
        // a board nobody listed: no +12V anywhere
        let other = found("Example board", "nct6798", "7.3.9");
        assert_eq!((volt(&other, 4).name.as_str(), volt(&other, 4).scale), ("Voltage 4", 1.0));
        assert!((0..18).all(|n| volt(&other, n).scale == 1.0 && !volt(&other, n).name.contains("+12V")));
        assert_eq!((volt(&other, 9).name.as_str(), volt(&other, 9).known, volt(&other, 9).note.as_str()), ("Voltage 9", false, PIN), "boards wire different supplies to it");
        assert_eq!(other.lines().last().unwrap().1, "The chip's own: board not in Cinder's list");
    }

    #[test]
    fn a_supply_its_own_source_doubts_is_not_named() {
        for (maker, model, doubted, sound) in [
            ("ASUS", "ROG STRIX B550-I GAMING", &[1, 4][..], 0), ("ASUS", "ROG STRIX X570-I GAMING", &[1, 4], 0), ("ASUS", "ProArt X670E-CREATOR WIFI", &[0], 4),
            ("ASUS", "ROG STRIX X670E-A GAMING WIFI", &[0], 4), ("ASUS", "ROG STRIX X670E-E GAMING WIFI", &[0], 4), ("ASUS", "ROG STRIX X670E-F GAMING WIFI", &[0], 4), ("Gigabyte", "B550 VISION D", &[1], 2),
        ] {
            let f = Found::new(maker, model, [find(maker, model).unwrap().chip], "");
            let volt = |n: u8| f.tag(f.chips[0], "in", n, None, true);
            for &n in doubted {
                assert_eq!((volt(n).name, volt(n).scale), (if n == 0 { "Processor core pin · CPUVC".into() } else { format!("Voltage {n}") }, 1.0), "{model}");
            }
            assert!(volt(sound).known && volt(sound).scale > 1.0, "{model} keeps the rest");
        }
    }

    #[test]
    fn older_kernels_leave_the_inputs_they_may_have_halved_without_a_name() {
        for (kernel, named) in [("5.15.0-91-generic", false), ("6.4.8", false), ("6.5.0", true), ("6.12.1", true), ("7.0", true), ("", true), ("junk", false)] {
            let f = found("TUF GAMING Z690-PLUS WIFI D4", "nct6798", kernel);
            assert_eq!(f.tag(f.chips[0], "in", 10, None, true).known, named, "{kernel}");
            assert!(f.tag(f.chips[0], "in", 4, None, true).known, "the others were never affected");
        }
    }

    #[test]
    fn inputs_named_after_a_pin_are_not_called_anything_else() {
        let f = found("Example board", "nct6798", "");
        let temp = |l: &str| f.tag(f.chips[0], "temp", 1, Some(l), true);
        assert_eq!((temp("SYSTIN").name.as_str(), temp("PCH_CHIP_TEMP").name.as_str(), temp("CPUTIN").note.as_str()), ("System · SYSTIN", "Chipset · PCH_CHIP_TEMP", SOCKET));
        for pin in ["AUXTIN0", "AUXTIN4", "SMBUSMASTER 0", "Virtual_TEMP", "Agent0 Dimm0 ", "BYTE_TEMP", "PECI Agent 1", "PECI Agent 0 Calibration", "Thermistor 3", "Diode 0 (curr)", "hostile\nlabel"] {
            let t = temp(pin);
            assert!(!t.known && t.name == pin.trim() && t.note == LOOSE, "{t:?}");
        }
        // an ITE chip has numbers only: named where the board is listed, else unidentified
        let ite = Found::new("Gigabyte Technology Co., Ltd.", "B650 GAMING X AX", ["it8689"], "");
        let mos = ite.tag(ite.chips[0], "temp", 5, None, true);
        assert_eq!((mos.name.as_str(), mos.known), ("Voltage regulator (VRM MOS) · Temperature 5", true));
        assert!(!f.tag(chip_of("it8689").unwrap(), "temp", 5, None, true).known);
        // the driver's own label beats the list: it has scaled the value already
        let standby = ite.tag(chip_of("it8688").unwrap(), "in", 7, Some("3VSB"), true);
        assert_eq!((standby.name.as_str(), standby.scale), ("+3.3V standby · 3VSB", 1.0));
        // Windows' rows have a label and a unit only
        let row = |label: &str, unit: &str| ite.row(label, unit).unwrap();
        assert_eq!((row("Temperature 5", "°C"), row("Voltage 2", "V").scale, row("Fan 3", "RPM").fan), (mos, 6.0, Some("3".into())));
        assert!(Found::default().row("Fan 1", "RPM").is_none());
        // a supply the driver itself names is taken at its word
        assert_eq!(f.tag(chip_of("nct6687").unwrap(), "in", 0, Some("+12V"), true).name, "+12V");
        // a chip whose driver knows the board
        let ec = chip_of("asusec").unwrap();
        assert_eq!((f.tag(ec, "temp", 5, Some("VRM"), false).name.as_str(), f.tag(ec, "in", 0, Some("CPU Core"), false).known), ("VRM", true));
        assert_eq!(f.tag(ec, "fan", 1, Some("CPU_Opt"), false), Tag { name: "CPU_Opt".into(), known: true, scale: 1.0, fan: Some("asusec/1".into()), note: String::new() });
        assert_eq!(f.tag(f.chips[0], "fan", 2, None, true).fan.as_deref(), Some("2"));
    }

    #[test]
    fn values_an_unconnected_input_gives_are_no_readings() {
        for dead in [0.0, -1.0, -55.0, -128.0, 125.0, 127.0, 127.5, 255.0, f32::NAN, f32::INFINITY] {
            assert!(reading("°C", dead).is_nan(), "{dead}");
        }
        assert_eq!((reading("°C", 0.5), reading("°C", 124.0), reading("V", 0.008), reading("RPM", 0.0)), (0.5, 124.0, 0.008, 0.0));
        assert!(reading("V", 0.0).is_nan());
    }

    /// The compatibility record as a table, for docs/windows-driver/support.md.
    #[test]
    #[ignore = "prints the record"]
    fn print_the_record() {
        println!("| Chip | Linux driver | Linux | Windows |\n|---|---|---|---|");
        for c in CHIPS {
            println!("| {} | {} | {} | {} |", c.name, c.driver, if c.seen { "read on a real board" } else { "simulated readings only" }, if crate::hw::superio::SUPPORTED.iter().any(|w| w.0 == c.name) { "simulated chip only" } else { "not supported" });
        }
        println!("\n| Boards | Chip | Named voltages | Named temperatures | How sure | Source |\n|---|---|---|---|---|---|");
        for b in BOARDS {
            let volts: Vec<String> = b.volts.iter().map(|v| format!("in{} ×{} {}", v.0, (v.2 * 1000.0).round() / 1000.0, v.1)).collect();
            let temps: Vec<String> = b.temps.iter().map(|t| format!("{} = {}", t.0, t.1)).collect();
            println!("| {} {} | {} | {} | {} | {} | {} |", b.maker, b.models.join(", "), b.chip, volts.join("; "), temps.join("; "), if b.sure == Sure::Listed { "listed, not checked" } else { "a similar board is listed, not checked" }, b.source);
        }
    }
}
