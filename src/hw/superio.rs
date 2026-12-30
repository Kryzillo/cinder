//! The motherboard's sensor chip (Nuvoton NCT679x, ITE IT86xx) over byte ports: fan speeds, board temperatures and
//! voltages, and on the Nuvoton chips the speed of the fans, which only `super::fans` sets (see `Chip::take`).
//!
//! None of this ran on a real board before it shipped, so it keeps to what the Linux drivers and
//! LibreHardwareMonitor both do, and does less than either: one chip, at the 0x2E/0x2F configuration ports only
//! (a second chip sits at 0x4E/0x4F on some boards, and probing that one can hang the PC: those two ports are never
//! touched), known by its exact id, with its monitoring already switched on by the firmware. It writes the
//! configuration keys, register numbers, the device-select register, the Nuvoton bank register and one bit (see
//! `monitor`). Of a fan header it writes the mode and the speed (`FanReg`), and only while the user has switched case
//! fan control on; never the firmware's own curve, nor a register that starts monitoring or holds a limit or an alarm.

use super::bus::{Fail, Ports, Res};
use super::status::Status;

/// The chips that are read: name, the id in configuration registers 0x20/0x21, and the number of fan inputs.
/// One id each: the one both the Linux driver and LibreHardwareMonitor give that chip. Linux takes any Nuvoton id
/// with the same upper 13 bits, but LibreHardwareMonitor reads some of those as other chips with other rules
/// (0xD806, 0xD42A, 0xC913), so every other id is a chip Cinder doesn't know. Where the two count a chip's fan
/// inputs differently (NCT6796D, IT8620E) this is the smaller count.
pub const SUPPORTED: &[(&str, u16, usize)] = &[
    ("Nuvoton NCT6791D", 0xC803, 6),
    ("Nuvoton NCT6792D", 0xC911, 6),
    ("Nuvoton NCT6793D", 0xD121, 6),
    ("Nuvoton NCT6795D", 0xD352, 6),
    ("Nuvoton NCT6796D", 0xD423, 6),
    ("Nuvoton NCT6797D", 0xD451, 7),
    ("Nuvoton NCT6798D", 0xD42B, 7),
    ("Nuvoton NCT6799D", 0xD802, 7),
    ("ITE IT8620E", 0x8620, 5),
    ("ITE IT8628E", 0x8628, 6),
    ("ITE IT8686E", 0x8686, 6),
    ("ITE IT8688E", 0x8688, 6),
    ("ITE IT8689E", 0x8689, 6),
];

/// ITE chips the firmware leaves in configuration mode for good, where entering or leaving it is what takes the PC
/// down (IT8790E, IT8792E/IT8795E, IT87952E, and the IT8883 bridge). Once one of them answers, nothing more is sent.
const LEAVE_ALONE: [u16; 4] = [0x8790, 0x8733, 0x8695, 0x8883];

/// The configuration ports: a register's number goes to the first, its value is at the second.
const INDEX: u16 = 0x2E;
const DATA: u16 = 0x2F;

/// Nuvoton: where each fan input's speed is, in bank 4, high byte first. The seventh is not where the pattern says.
const NCT_FAN: [u8; 7] = [0xC0, 0xC2, 0xC4, 0xC6, 0xC8, 0xCA, 0xCE];
/// Nuvoton: the inputs with a register of their own, from 0x90 of bank 4 on, under the chip's names for them.
// shortcut: AUXTIN4 (0x496) and AUXTIN5 (0x4A2) of the NCT6798D/NCT6799D are left out because the two references
// disagree on what those registers hold; add them once someone has seen them on a board.
const NCT_TEMP: [&str; 6] = ["SYSTIN", "CPUTIN", "AUXTIN0", "AUXTIN1", "AUXTIN2", "AUXTIN3"];
/// ITE: each fan input's count (low byte, high byte) and the register and bit that say the input is in use.
const ITE_FAN: [(u8, u8, u8, u8); 6] = [(0x0D, 0x18, 0x13, 4), (0x0E, 0x19, 0x13, 5), (0x0F, 0x1A, 0x13, 6), (0x80, 0x81, 0x0C, 4), (0x82, 0x83, 0x0C, 5), (0x4C, 0x4D, 0x0C, 2)];

/// Nuvoton: the bank each fan header's registers are in (NCT6775_REG_FAN_MODE and NCT6775_REG_PWM in Linux's nct6775).
const NCT_HEADER: [u8; 7] = [0x1, 0x2, 0x3, 0x8, 0x9, 0xA, 0xB];

/// The two registers of a header that are written, by their numbers in its bank.
#[derive(Clone, Copy)]
enum FanReg {
    /// Bits 4 to 6: who runs the fan (see `automatic`). Bits 0 to 3 are a tolerance of the firmware's and stay.
    Mode = 0x02,
    /// 0 to 255. While the firmware runs the fan it is where its curve starts from, so it goes back with the mode.
    Duty = 0x09,
}

/// A mode in which the chip itself runs the fan as the firmware set it up: Thermal Cruise, Speed Cruise, Smart Fan IV.
pub fn automatic(mode: u8) -> bool {
    matches!(mode >> 4 & 7, 1 | 2 | 4)
}

/// A mode in which the fan keeps the speed that was written last.
pub fn manual(mode: u8) -> bool {
    mode >> 4 & 7 == 0
}

/// How far a speed may read from what was written and still be it: some of these chips drop the lowest bits.
const NEAR: u8 = 3;

/// Where `Chip::give_back` left a header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GaveBack {
    /// The firmware runs it.
    Firmware,
    /// The chip didn't take its old mode, so it runs at full speed.
    FullSpeed,
    /// The chip didn't answer, or took neither.
    Unknown,
}

/// The configuration registers that say which pins are fan outputs.
#[derive(Clone, Copy, Default)]
struct Pins {
    r1b: u8,
    r1c: u8,
    r1d: u8,
    r2a: u8,
    r2d: u8,
    r2f: u8,
    e0: u8,
    e6: u8,
    eb: u8,
    ed: u8,
}

/// The headers this board has wired as fan outputs, bit n-1 for header n: the pwm pins of Linux's
/// nct6775_check_fan_inputs, chip by chip. A pin that is something else must not be written as a fan.
fn pwm_pins(name: &str, r: &Pins) -> u8 {
    let bit = |v: u8, n: u8| v >> n & 1 != 0;
    let shared = bit(r.eb, 4) && !bit(r.r2a, 0);
    let e0 = bit(r.e0, 4) && !bit(r.r1b, 0);
    let (three, four, mut five) = (!bit(r.r1c, 0), !bit(r.r1c, 1), !bit(r.r1c, 2));
    let free = r.r1d & 0x0C == 0;
    let (six, seven) = match name {
        "Nuvoton NCT6791D" => (bit(r.r2d, 0), false),
        "Nuvoton NCT6792D" => (!bit(r.r2f, 3) && bit(r.r2d, 0), false),
        "Nuvoton NCT6793D" => {
            five |= bit(r.r2d, 7) || shared;
            ((!bit(r.r2f, 3) && bit(r.r2d, 0)) || bit(r.eb, 2), false)
        }
        "Nuvoton NCT6795D" => {
            five |= bit(r.r2d, 7) || shared;
            ((bit(r.r2a, 3) && bit(r.ed, 2)) || bit(r.eb, 2), false)
        }
        "Nuvoton NCT6796D" => {
            five |= bit(r.r2d, 7) || shared || e0;
            ((bit(r.r2a, 3) && bit(r.ed, 2)) || bit(r.eb, 2), free)
        }
        "Nuvoton NCT6797D" => {
            five |= shared || (!bit(r.r2f, 4) && bit(r.r2d, 7));
            (bit(r.eb, 2) || bit(r.ed, 2), bit(r.r1d, 4))
        }
        "Nuvoton NCT6798D" => (e0 || (!bit(r.ed, 2) && bit(r.r2a, 3)) || shared, free || bit(r.r2d, 7) || bit(r.eb, 2)),
        "Nuvoton NCT6799D" => {
            let six = e0 || (!bit(r.r2f, 7) && !bit(r.ed, 2) && bit(r.r2a, 3)) || shared || bit(r.e6, 3);
            (six, (!bit(r.r2f, 0) && free) || bit(r.eb, 2) || bit(r.r2d, 7))
        }
        _ => return 0,
    };
    // headers 1 and 2 have pins of their own on all of them
    [true, true, three, four, five, six, seven].iter().enumerate().fold(0, |all, (n, on)| all | u8::from(*on) << n)
}

/// Nuvoton: voltage inputs 0 to 14 are bytes from 0x80 of bank 4 on, in steps of 8 mV, and the chip halves some of
/// its own supplies before measuring them (Linux's scale_in tables): which inputs, one bit each. The NCT6798D and
/// NCT6799D halve three more.
const NCT_HALVED: u16 = 1 << 2 | 1 << 3 | 1 << 7 | 1 << 8;
const NCT_HALVED_98: u16 = NCT_HALVED | 1 << 9 | 1 << 10 | 1 << 11;

/// What one pass read: `Status::fans`, `Status::board_temps` and `Status::board_volts`.
type Readings = (Vec<Option<f32>>, Vec<(String, f32)>, Vec<(u8, f32)>);

/// A sensor chip found at the 0x2E/0x2F configuration ports.
#[derive(Debug)]
pub struct Chip {
    name: &'static str,
    ite: bool,
    fans: usize,
    /// Its monitoring ports: a register's number goes to base + 5, its value is at base + 6.
    base: u16,
    /// ITE: every value read is checked against the register-number port (see `reg`).
    echo: bool,
    /// Nuvoton: the headers wired as fan outputs, bit n-1 for header n. 0 when that couldn't be read.
    pwm: u8,
    /// Searches in a row for this chip that brought no readings back (see `read_or_find`).
    sought: u8,
}

/// What finding the chip needs from the driver beyond byte ports: PawnIO only lets a client use the chip's own
/// ports after its module has looked the chip's addresses up, which it does while the chip is in configuration mode.
pub trait Unlock: Ports {
    /// Called once, with the chip in configuration mode, before the first read of its monitoring ports.
    fn allow_chip_ports(&mut self) -> Res<()>;
}

/// Looks for a chip Cinder knows. `Err` carries the sentence for `Status::board_note` (none found, one Cinder
/// doesn't know with its id, one whose monitoring is switched off).
pub fn detect(ports: &mut impl Unlock) -> Result<Chip, String> {
    // Ask before knocking, as the Linux driver does: a chip the firmware left in configuration mode answers without
    // a key, and the ones in `LEAVE_ALONE` are all left that way. Such a chip gets no key and no exit: it stays as
    // it was found.
    let id = cfg_word(ports, 0x20).map_err(unread)?;
    if answers(id) {
        return found(ports, id);
    }
    // Then each family's key (Nuvoton's first, the order LibreHardwareMonitor uses on every board), and after a key
    // its exit whatever happened in between: Nuvoton's is 0xAA to the first port, ITE's is 2 in register 2.
    for ite in [false, true] {
        let key: &[u8] = if ite { &[0x87, 0x01, 0x55, 0x55] } else { &[0x87, 0x87] };
        let id = key.iter().try_for_each(|&b| ports.outb(INDEX, b)).and_then(|()| cfg_word(ports, 0x20));
        let got = match id {
            // The one case with no exit: for these chips leaving configuration mode is the harm.
            Ok(id) if LEAVE_ALONE.contains(&id) => return found(ports, id),
            Ok(id) if answers(id) => Some(found(ports, id)),
            Ok(_) => None,
            Err(f) => Some(Err(unread(f))),
        };
        let _ = if ite { cfg_set(ports, 0x02, 0x02) } else { ports.outb(INDEX, 0xAA) };
        if let Some(got) = got {
            return got;
        }
    }
    Err("No sensor chip found.".into())
}

/// The service's pass: reads `chip`, and when a Nuvoton chip doesn't answer as itself and `find` allows, looks for it
/// again and reads the one found. After sleep the firmware can close a Nuvoton chip's lock again, and only `detect`
/// opens it (see `Chip::read`); the Linux driver opens it again at every wake-up too. `find` is the caller's brake:
/// a search writes both configuration keys and has the driver walk every device of the chip, so it isn't made every
/// second, and after three in a row that brought no readings back no more are made until the chip reads by itself:
/// whatever keeps it quiet then isn't the lock. An ITE chip is never searched for again: it has no such lock, and
/// nothing a search does changes why one stopped answering. Some when a search was made: Ok when the readings are
/// back, else what it said. `keep`: a fan of this chip runs at a speed Cinder set, so it is searched for as often as
/// `find` allows, for good: nothing else opens the lock that keeps the fan from going back to the firmware. So is one
/// whose wiring couldn't be read when it was found: no fan of it can be given back without that.
pub fn read_or_find(chip: &mut Chip, ports: &mut impl Unlock, find: bool, keep: bool, out: &mut Status) -> Option<Result<(), String>> {
    chip.read(ports, out);
    if !out.fans.is_empty() {
        chip.sought = 0;
    }
    let blind = keep && chip.pwm == 0;
    if (!out.fans.is_empty() && !blind) || !find || chip.ite || (chip.sought >= 3 && !keep) {
        return None;
    }
    chip.sought = chip.sought.saturating_add(1);
    Some(detect(ports).and_then(|found| {
        found.read(ports, out);
        if out.fans.is_empty() {
            return Err("It was found again and still gives no readings.".into());
        }
        // the same chip's wiring doesn't change: what was read of it before still holds
        let pwm = if found.name == chip.name && found.pwm == 0 { chip.pwm } else { found.pwm };
        *chip = Chip { pwm, ..found };
        Ok(())
    }))
}

/// A configuration register. Outside configuration mode the chip doesn't answer and the read is all ones.
fn cfg(ports: &mut impl Ports, reg: u8) -> Res<u8> {
    ports.outb(INDEX, reg)?;
    ports.inb(DATA)
}

/// Two configuration registers as one number, the first one the high byte.
fn cfg_word(ports: &mut impl Ports, reg: u8) -> Res<u16> {
    Ok(u16::from(cfg(ports, reg)?) << 8 | u16::from(cfg(ports, reg + 1)?))
}

/// Writes a configuration register. The value is only sent once the register's number went through: sent after a
/// failed one, it would land in whatever register was selected before.
fn cfg_set(ports: &mut impl Ports, reg: u8, value: u8) -> Res<()> {
    ports.outb(INDEX, reg)?;
    ports.outb(DATA, value)
}

/// Whether an id came from a chip: ports nobody answers at read as all ones, or as zero.
fn answers(id: u16) -> bool {
    !matches!(id >> 8, 0x00 | 0xFF)
}

fn unread(f: Fail) -> String {
    format!("The sensor chip's ports couldn't be read ({f:?}).")
}

/// A chip in configuration mode answered with `id`: which one it is, and where its monitoring ports are.
fn found(ports: &mut impl Unlock, id: u16) -> Result<Chip, String> {
    if LEAVE_ALONE.contains(&id) {
        return Err(format!("An ITE chip that must be left alone (id {id:#06x})."));
    }
    let Some(&(name, _, fans)) = SUPPORTED.iter().find(|c| c.1 == id) else {
        return Err(format!("A chip Cinder doesn't know (id {id:#06x})."));
    };
    let ite = id >> 8 == 0x86;
    let base = monitor(ports, id, name, ite).map_err(unread)??;
    // still in configuration mode, and not worth losing the readings for: unread, no header is set
    let pwm = if ite { 0 } else { pins(ports).map_or(0, |r| pwm_pins(name, &r)) & ((1u16 << fans) - 1) as u8 };
    // shortcut: an IT8688E's reads go unchecked (LibreHardwareMonitor switches its check off for that chip, and
    // neither reference has another that only reads); check them once someone has seen what its register-number
    // port reads back
    Ok(Chip { name, ite, fans, base, echo: ite && id != 0x8688, pwm, sought: 0 })
}

/// The address of a known chip's monitoring device, or the sentence that says why it can't be read. The chip is in
/// configuration mode. The device is never switched on from here, and one configuration bit is changed: the
/// Nuvoton chips' lock on their monitoring ports is opened when the firmware closed it, as both references do
/// (the ports answer nothing behind it on many boards).
fn monitor(ports: &mut impl Unlock, id: u16, name: &str, ite: bool) -> Res<Result<u16, String>> {
    ports.allow_chip_ports()?;
    // Select the monitoring device only now: the driver's look-up goes through every device and leaves its last.
    let device = if ite { 0x04 } else { 0x0B };
    cfg_set(ports, 0x07, device)?;
    if cfg(ports, 0x07)? != device {
        return Err(Fail::Absent);
    }
    if cfg(ports, 0x30)? & 0x01 == 0 {
        return Ok(Err(format!("{name}: its monitoring is switched off by the firmware.")));
    }
    let (first, again) = (cfg_word(ports, 0x60)?, cfg_word(ports, 0x60)?);
    let Some(base) = base(first, again, ite) else {
        return Ok(Err(format!("{name}: it gives an address Cinder can't use ({first:#06x}).")));
    };
    if !ite {
        let lock = cfg(ports, 0x28)?;
        // Checked once more that this is still the chip, right before the one write to it.
        if lock & 0x10 != 0 {
            if cfg_word(ports, 0x20)? != id {
                return Err(Fail::Absent);
            }
            cfg_set(ports, 0x28, lock & !0x10)?;
        }
    }
    Ok(Ok(base))
}

/// The registers `pwm_pins` goes by. The chip is in configuration mode with its monitoring device selected; three of
/// them are another device's. Only read.
fn pins(ports: &mut impl Ports) -> Res<Pins> {
    let [r1b, r1c, r1d, r2a, r2d, r2f, e6] = [0x1B, 0x1C, 0x1D, 0x2A, 0x2D, 0x2F, 0xE6].map(|reg| cfg(ports, reg));
    cfg_set(ports, 0x07, 0x12)?;
    if cfg(ports, 0x07)? != 0x12 {
        return Err(Fail::Absent);
    }
    let [e0, eb, ed] = [0xE0, 0xEB, 0xED].map(|reg| cfg(ports, reg));
    Ok(Pins { r1b: r1b?, r1c: r1c?, r1d: r1d?, r2a: r2a?, r2d: r2d?, r2f: r2f?, e0: e0?, e6: e6?, eb: eb?, ed: ed? })
}

/// The monitoring device's address from two reads of its register, or None for one that can't be right: the reads
/// differ, it is below 0x100 or above 0xFFF, or it isn't a multiple of 8. A Nuvoton chip may give the address of its
/// register-number port (base + 5) instead. Any other odd address is refused even though Linux would round it
/// down: LibreHardwareMonitor refuses it, and the released PawnIO module then doesn't let its ports through.
fn base(first: u16, again: u16, ite: bool) -> Option<u16> {
    let at = if !ite && first & 0x07 == 0x05 { first & 0xFFF8 } else { first };
    (first == again && at >= 0x100 && at & 0xF007 == 0).then_some(at)
}

/// ITE: RPM from a fan input's 16-bit count. All ones is a fan that gives no pulses (0 RPM). Zero is no reading,
/// and so is a count below 64 (more than 10 500 RPM), which LibreHardwareMonitor takes for noise.
fn ite_rpm(count: u16) -> Option<f32> {
    match count {
        0xFFFF => Some(0.0),
        0..=0x3F => None,
        _ => Some(1_350_000.0 / (f32::from(count) * 2.0)),
    }
}

/// A temperature register: whole degrees, signed. An input with nothing connected reads zero, below zero or near
/// the top, so only 1 to 124 °C is a reading.
fn celsius(byte: u8) -> Option<f32> {
    let c = byte as i8;
    (1..125).contains(&c).then_some(f32::from(c))
}

/// A voltage register: `step` mV for each count, doubled where the chip halves the supply. Zero is an input that isn't in use,
/// all ones is what ports nobody answers at give or a supply above what the input can measure: no reading either way.
fn volts(byte: u8, step: f32, halved: bool) -> Option<f32> {
    (!matches!(byte, 0 | 0xFF)).then(|| f32::from(byte) * step * if halved { 2.0 } else { 1.0 } / 1000.0)
}

impl Chip {
    /// "Nuvoton NCT6798D".
    pub fn name(&self) -> String {
        self.name.to_string()
    }

    /// For the service's log, when a chip that was just found gives no readings: an ITE chip's three registers the
    /// pass decides by (its maker's id, its start and identity bits, its bank), since nothing else says which of
    /// them was wrong and no board has been seen yet. They are read as the pass reads them; nothing is written.
    pub fn quiet(&self, ports: &mut impl Ports) -> String {
        if !self.ite {
            return format!("{} was found and gives no readings", self.name);
        }
        let [id, start, bank] = [0x58, 0x00, 0x06].map(|reg| self.reg(ports, reg).map_or("unread".to_string(), |v| format!("{v:#04x}")));
        format!("{} was found and gives no readings (registers 0x58, 0x00, 0x06 read {id}, {start}, {bank})", self.name)
    }

    /// One pass: fills `out.fans`, `out.board_temps` and `out.board_volts`. All are left empty when the chip doesn't answer as
    /// itself, so that nothing from an earlier pass stands in for this one.
    ///
    /// The caller can count on it: a pass that was read has one entry in `fans` for each of the chip's inputs, so
    /// an empty `fans` always means the chip did not answer as itself this time. On a Nuvoton chip that is what the
    /// lock on its monitoring ports looks like when the firmware closes it again after sleep, and only `detect`
    /// opens it (it takes configuration mode, which a pass never enters): `read_or_find` runs `detect` again then,
    /// for a Nuvoton chip and a few times at most.
    pub fn read(&self, ports: &mut impl Ports, out: &mut Status) {
        out.fans.clear();
        out.board_temps.clear();
        out.board_volts.clear();
        let got = if self.ite { self.ite(ports) } else { self.nuvoton(ports) };
        if let Some(got) = got {
            (out.fans, out.board_temps, out.board_volts) = got;
        }
    }

    /// A second without a pass (another program held the ports' lock) or without an answer: the chip is still
    /// there, so each of its fan inputs has no reading. An empty list would say the PC has no fan inputs.
    pub fn no_reading(&self, out: &mut Status) {
        out.fans = vec![None; self.fans];
        out.board_temps.clear();
        out.board_volts.clear();
    }

    /// A monitoring register of the bank that is selected. On an ITE chip (`echo`) the register-number port is read
    /// back after the value and has to still hold `reg`, as LibreHardwareMonitor checks it: the firmware, or a
    /// program that ignores the shared lock, may have put its own number there in between, and the value is then
    /// another register's, which can pass for a fan speed or a temperature. Such a read is no reading.
    fn reg(&self, ports: &mut impl Ports, reg: u8) -> Res<u8> {
        ports.outb(self.base + 5, reg)?;
        let value = ports.inb(self.base + 6)?;
        if self.echo && ports.inb(self.base + 5)? != reg {
            return Err(Fail::Busy);
        }
        Ok(value)
    }

    /// Nuvoton: selects a bank of monitoring registers (register 0x4E). As in `cfg_set`, no value without its number.
    fn bank(&self, ports: &mut impl Ports, bank: u8) -> Res<()> {
        ports.outb(self.base + 5, 0x4E)?;
        ports.outb(self.base + 6, bank)
    }

    /// Nuvoton: a register of a bank, with the bank selected again right before it as LibreHardwareMonitor does on
    /// every access. The firmware of many boards uses these ports and this bank register too, and a byte read
    /// after it moved the bank is a believable wrong number.
    fn banked(&self, ports: &mut impl Ports, bank: u8, reg: u8) -> Res<u8> {
        self.bank(ports, bank)?;
        self.reg(ports, reg)
    }

    /// Nuvoton: the maker's id, 0x5CA3, is in register 0x4F: its high byte with bit 7 of the bank register set, its low
    /// byte without. Anything else there is not this chip, or its ports are locked (see `read`).
    fn is_itself(&self, ports: &mut impl Ports) -> Res<bool> {
        let high = self.banked(ports, 0x80, 0x4F)?;
        Ok((high, self.banked(ports, 0x00, 0x4F)?) == (0x5C, 0xA3))
    }

    /// The headers whose fan can be set, counted from 1. None on ITE's chips: there the manual speed overwrites where
    /// the firmware's curve starts, and on some boards the chip takes it while the fan doesn't follow, which nothing
    /// that can be read back shows.
    pub fn pwm(&self) -> Vec<u8> {
        (1..=7).filter(|n| self.pwm >> (n - 1) & 1 != 0).collect()
    }

    /// Runs `f` on header `n`'s bank, once the chip has answered as itself. Bank 0 goes back whatever happened.
    fn header<P: Ports, T>(&self, ports: &mut P, n: u8, f: impl FnOnce(&mut P, u8) -> Res<T>) -> Res<T> {
        if !self.pwm().contains(&n) {
            return Err(Fail::Denied);
        }
        let got = match self.is_itself(ports) {
            Ok(true) => f(ports, NCT_HEADER[n as usize - 1]),
            Ok(false) => Err(Fail::Absent),
            Err(e) => Err(e),
        };
        let _ = self.bank(ports, 0);
        got
    }

    /// A header's mode and speed, read twice: two answers that differ are no answer.
    fn regs(&self, ports: &mut impl Ports, bank: u8) -> Res<(u8, u8)> {
        let mut once = || Ok((self.banked(ports, bank, FanReg::Mode as u8)?, self.banked(ports, bank, FanReg::Duty as u8)?));
        let (a, b): ((u8, u8), (u8, u8)) = (once()?, once()?);
        // (while the firmware runs headers 6 and 7 the second one moves by itself)
        if a.0 == b.0 && (automatic(a.0) || a.1 == b.1) { Ok(b) } else { Err(Fail::Busy) }
    }

    /// The one place that writes a fan register. The bank, the number and the value go one after the other, and
    /// nothing goes after one that failed.
    fn set_reg(&self, ports: &mut impl Ports, bank: u8, reg: FanReg, value: u8) -> Res<()> {
        self.bank(ports, bank)?;
        ports.outb(self.base + 5, reg as u8)?;
        ports.outb(self.base + 6, value)
    }

    /// Whether the header is under manual control at `duty`, as far as the chip says.
    fn runs_at(&self, ports: &mut impl Ports, bank: u8, duty: u8) -> Res<()> {
        let (mode, now) = self.regs(ports, bank)?;
        if manual(mode) && now.abs_diff(duty) <= NEAR { Ok(()) } else { Err(Fail::Busy) }
    }

    /// Header `n`'s mode and speed registers.
    pub fn fan_regs(&self, ports: &mut impl Ports, n: u8) -> Res<(u8, u8)> {
        self.header(ports, n, |p, bank| self.regs(p, bank))
    }

    /// Takes header `n` from the firmware, which had it in mode `was` (checked once more), and runs it at `duty`. The
    /// speed goes in before the mode, as when Linux's driver switches a fan's control off, and again after it, in case
    /// the chip doesn't take one while the firmware runs the fan. On an error the caller gives the header back.
    pub fn take(&self, ports: &mut impl Ports, n: u8, was: u8, duty: u8) -> Res<()> {
        self.header(ports, n, |p, bank| {
            if self.regs(p, bank)?.0 != was {
                return Err(Fail::Busy);
            }
            self.set_reg(p, bank, FanReg::Duty, duty)?;
            self.set_reg(p, bank, FanReg::Mode, was & 0x0F)?;
            self.set_reg(p, bank, FanReg::Duty, duty)?;
            self.runs_at(p, bank, duty)
        })
    }

    /// Another speed for a header Cinder runs.
    pub fn set(&self, ports: &mut impl Ports, n: u8, duty: u8) -> Res<()> {
        self.header(ports, n, |p, bank| {
            self.set_reg(p, bank, FanReg::Duty, duty)?;
            self.runs_at(p, bank, duty)
        })
    }

    /// Gives header `n` back to the firmware as it was before Cinder took it (`was`: mode and speed). One the firmware
    /// already runs again keeps its mode. The old speed goes in only once the mode took: before that it would be the
    /// fan's speed, with nobody watching. When the mode doesn't take, the fan goes to full speed.
    pub fn give_back(&self, ports: &mut impl Ports, n: u8, was: (u8, u8)) -> GaveBack {
        let done = self.header(ports, n, |p, bank| {
            let now = self.regs(p, bank)?;
            if !manual(now.0) {
                // (a take-over that failed half way: the speed went in and the mode didn't)
                if now.0 == was.0 && now.1 != was.1 {
                    let _ = self.set_reg(p, bank, FanReg::Duty, was.1);
                }
                return Ok(GaveBack::Firmware);
            }
            for _ in 0..2 {
                self.set_reg(p, bank, FanReg::Mode, was.0)?;
                if self.regs(p, bank).is_ok_and(|now| automatic(now.0)) {
                    let _ = self.set_reg(p, bank, FanReg::Duty, was.1);
                    return Ok(GaveBack::Firmware);
                }
            }
            self.set_reg(p, bank, FanReg::Duty, 0xFF)?;
            let (mode, duty) = self.regs(p, bank)?;
            Ok(if automatic(mode) { GaveBack::Firmware } else if duty >= 0xFF - NEAR { GaveBack::FullSpeed } else { GaveBack::Unknown })
        });
        done.unwrap_or(GaveBack::Unknown)
    }

    fn nuvoton(&self, ports: &mut impl Ports) -> Option<Readings> {
        let got = self.nuvoton_batch(ports);
        // Bank 0 goes back whatever happened: the firmware's own code shares these ports and may count on it.
        let _ = self.bank(ports, 0);
        got.ok().flatten()
    }

    fn nuvoton_batch(&self, ports: &mut impl Ports) -> Res<Option<Readings>> {
        if !self.is_itself(ports)? {
            return Ok(None);
        }
        // The chip counts in RPM itself. All ones is no number of turns: it is what a port nobody answers gives.
        let fans = NCT_FAN[..self.fans].iter().map(|&r| {
            let rpm = u16::from(self.banked(ports, 4, r).ok()?) << 8 | u16::from(self.banked(ports, 4, r + 1).ok()?);
            (rpm != 0xFFFF).then_some(f32::from(rpm))
        });
        let fans = fans.collect();
        let temps = (0x90..).zip(NCT_TEMP).filter_map(|(r, name)| Some((name.to_string(), celsius(self.banked(ports, 4, r).ok()?)?))).collect();
        // The clock battery is only measured while its own switch is on (bank 0, register 0x5D, bit 0). The firmware
        // sets that one; with it off the register holds an old value.
        let battery = self.banked(ports, 0, 0x5D).is_ok_and(|v| v & 0x01 != 0);
        let halved = if matches!(self.name, "Nuvoton NCT6798D" | "Nuvoton NCT6799D") { NCT_HALVED_98 } else { NCT_HALVED };
        let volts = (0u8..15).filter(|&n| n != 8 || battery).filter_map(|n| Some((n, volts(self.banked(ports, 4, 0x80 + n).ok()?, 8.0, halved >> n & 1 != 0)?)));
        Ok(Some((fans, temps, volts.collect())))
    }

    fn ite(&self, ports: &mut impl Ports) -> Option<Readings> {
        let got = self.ite_batch(ports).ok().flatten()?;
        self.ite_bank_0(ports).ok()?.then_some(got)
    }

    /// ITE: registers 0x10 to 0xAF show another bank's contents while another tool has one selected (bits 5 to 7 of
    /// register 6). Cinder never selects one, so it checks before and after a pass and drops a pass that wasn't
    /// bank 0 throughout: a fan count read from the wrong bank is a believable wrong number.
    fn ite_bank_0(&self, ports: &mut impl Ports) -> Res<bool> {
        Ok(self.reg(ports, 0x06)? & 0xE0 == 0)
    }

    fn ite_batch(&self, ports: &mut impl Ports) -> Res<Option<Readings>> {
        // ITE's id is 0x90 in register 0x58, and in register 0 bit 7 is clear and bit 4 set on these chips. Bit 0 is
        // what the Linux driver sets to start monitoring (no reference says more of it); Cinder only reads, so with
        // it clear there are no readings rather than values that may be standing ones.
        if !self.ite_bank_0(ports)? || self.reg(ports, 0x58)? != 0x90 || self.reg(ports, 0x00)? & 0x91 != 0x11 {
            return Ok(None);
        }
        // An input that isn't in use holds a count that means nothing, so it gets no reading.
        let fans = ITE_FAN[..self.fans].iter().map(|&(low, high, on, bit)| {
            if self.reg(ports, on).ok()? >> bit & 1 == 0 {
                return None;
            }
            ite_rpm(u16::from(self.reg(ports, low).ok()?) | u16::from(self.reg(ports, high).ok()?) << 8)
        });
        let fans = fans.collect();
        // Inputs 4 to 6 share their pins with voltages: register 0x77 has two bits for each, 2 or 3 for a temperature.
        let pins = self.reg(ports, 0x77).ok();
        let temps = (0u8..6).filter_map(|n| {
            if n >= 3 && pins? >> (2 * (n - 3)) & 0x03 < 2 {
                return None;
            }
            Some((format!("Temperature {}", n + 1), celsius(self.reg(ports, 0x29 + n).ok()?)?))
        }).collect();
        // Register 0x50 has a bit for each of inputs 0 to 7. With none set, voltages aren't measured at all: Linux
        // then switches them on, Cinder reads none. 8 is the clock battery and always inside the chip, as is 9 on the
        // IT8689E (the IT8686E's needs a configuration register to tell, so it is left out). 10 to 12 are the pins
        // of temperatures 4 to 6, which register 0x77 can also set to a voltage (1).
        // 7 is the chip's own standby supply on every one of these that Linux knows, which isn't the IT8688E.
        let on = self.reg(ports, 0x50).unwrap_or(0);
        let volts = (0u8..13).filter(|_| on != 0).filter_map(|n| {
            let (reg, used) = match n {
                0..=7 => (0x20 + n, on >> n & 1 != 0),
                8 => (0x28, true),
                9 => (0x2F, self.name == "ITE IT8689E"),
                _ => (0x2C + n - 10, pins.is_some_and(|p| p >> (2 * (n - 10)) & 0x03 == 1)),
            };
            let halved = matches!(n, 8 | 9) || n == 7 && self.name != "ITE IT8688E";
            used.then(|| self.reg(ports, reg).ok()).flatten().and_then(|v| Some((n, volts(v, 12.0, halved)?)))
        });
        Ok(Some((fans, temps, volts.collect())))
    }
}

#[cfg(test)]
pub(in crate::hw) mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A made-up chip that behaves as the references describe a real one (no real chip was compared with it): it only answers at the configuration ports after its own
    /// family's key, the driver refuses its monitoring ports until `allow_chip_ports` was called in configuration
    /// mode, and it keeps every write that was tried.
    #[derive(Default)]
    pub(in crate::hw) struct Sim {
        ite: bool,
        id: u16,
        /// In configuration mode.
        open: bool,
        /// What was written to 0x2E since it last left configuration mode: the key so far.
        key: Vec<u8>,
        index: u8,
        device: u8,
        /// Configuration registers by (device, register); those below 0x30 belong to no device (0xFF).
        cfg: HashMap<(u8, u8), u8>,
        /// Register 0x28 as the firmware left it.
        lock: u8,
        /// What the id turns into once register 0x28 has been read: another chip answers at these ports now.
        id_later: Option<u16>,
        /// The device-select register doesn't take what is written to it.
        deaf_select: bool,
        /// The base address register gives another value on every read.
        shaky_base: bool,
        /// The driver lets the monitoring ports through.
        allowed: bool,
        base: u16,
        hw_index: u8,
        /// Something else puts its own register number in right after the reader's: (the reader's, the other's).
        index_taken: Option<(u8, u8)>,
        /// Nuvoton: the bank register.
        bank: u8,
        /// Nuvoton: the bank something else selects after every register read (firmware sharing the ports).
        bank_moved_to: Option<u8>,
        /// Nuvoton: the maker's id in register 0x4F, the byte with bit 7 of the bank register set and the one without.
        maker: (u8, u8),
        /// Monitoring registers by bank << 8 | register.
        pub(in crate::hw) hw: HashMap<u16, u8>,
        /// Values a monitoring register doesn't take.
        pub(in crate::hw) refuses: Vec<(u16, u8)>,
        /// ITE: what register 6 turns into once it has been read (another tool selects a bank during the pass).
        bank_later: Option<u8>,
        /// Every write tried, in order: port, value, whether it reached the chip.
        writes: Vec<(u16, u8, bool)>,
        /// The writes to a monitoring register that reached the chip, the bank's left out: the register and the value.
        pub(in crate::hw) set: Vec<(u16, u8)>,
        /// Port operations so far, and the ones (counted from 0) that fail.
        pub(in crate::hw) ops: usize,
        pub(in crate::hw) fail: std::ops::Range<usize>,
    }

    /// A board with this chip: monitoring on, at 0x290 (Nuvoton) or 0xA40 (ITE), identifying as it should.
    fn sim(name: &str) -> Sim {
        let id = SUPPORTED.iter().find(|c| c.0 == name).unwrap().1;
        let ite = name.starts_with("ITE");
        let mut s = Sim { ite, id, base: if ite { 0x0A40 } else { 0x0290 }, maker: (0x5C, 0xA3), ..Sim::default() };
        s.cfg.insert((s.monitoring(), 0x30), 0x01);
        s.reports_base(s.base);
        if ite {
            s.hw.extend([(0x58, 0x90), (0x00, 0x13)]);
        }
        s
    }

    impl Sim {
        fn monitoring(&self) -> u8 {
            if self.ite { 0x04 } else { 0x0B }
        }

        fn reports_base(&mut self, at: u16) {
            let device = self.monitoring();
            self.cfg.extend([((device, 0x60), (at >> 8) as u8), ((device, 0x61), at as u8)]);
        }

        fn locked(mut self, reg_28: u8) -> Sim {
            self.lock = reg_28;
            self.cfg.insert((0xFF, 0x28), reg_28);
            self
        }

        fn with_id(mut self, id: u16) -> Sim {
            self.id = id;
            self
        }

        fn op(&mut self) -> Res<()> {
            self.ops += 1;
            if self.fail.contains(&(self.ops - 1)) { Err(Fail::Busy) } else { Ok(()) }
        }

        fn cfg_key(&self, reg: u8) -> (u8, u8) {
            (if reg < 0x30 { 0xFF } else { self.device }, reg)
        }

        fn hw_key(&self) -> u16 {
            u16::from(self.bank & 0x0F) << 8 | u16::from(self.hw_index)
        }

        fn hw_read(&mut self) -> u8 {
            let stored = self.hw.get(&self.hw_key()).copied().unwrap_or(0);
            if self.ite {
                if self.hw_index == 0x06 && let Some(bank) = self.bank_later.take() {
                    self.hw.insert(0x06, bank);
                }
                return stored;
            }
            let v = match self.hw_index {
                _ if self.cfg.get(&(0xFF, 0x28)).is_some_and(|v| v & 0x10 != 0) => 0xFF,
                0x4E => self.bank,
                0x4F if self.bank & 0x80 != 0 => self.maker.0,
                0x4F => self.maker.1,
                _ => stored,
            };
            self.bank = self.bank_moved_to.unwrap_or(self.bank);
            v
        }
    }

    impl Ports for Sim {
        fn inb(&mut self, port: u16) -> Res<u8> {
            self.op()?;
            match port {
                DATA if !self.open => Ok(0xFF),
                DATA => Ok(match self.index {
                    0x20 => (self.id >> 8) as u8,
                    0x21 => self.id as u8,
                    0x07 => self.device,
                    reg => {
                        let key = self.cfg_key(reg);
                        let v = self.cfg.get(&key).copied().unwrap_or(0);
                        if reg == 0x61 && self.shaky_base {
                            self.cfg.insert(key, v ^ 0x08);
                        }
                        if reg == 0x28 && let Some(id) = self.id_later.take() {
                            self.id = id;
                        }
                        v
                    }
                }),
                p if self.allowed && p == self.base + 6 => Ok(self.hw_read()),
                p if self.allowed && p == self.base + 5 => Ok(self.hw_index),
                _ => Err(Fail::Denied),
            }
        }

        fn outb(&mut self, port: u16, v: u8) -> Res<()> {
            let op = self.op();
            let let_through = port == INDEX || port == DATA || (self.allowed && (port == self.base + 5 || port == self.base + 6));
            self.writes.push((port, v, op.is_ok() && let_through));
            op?;
            match port {
                INDEX if self.open && !self.ite && v == 0xAA => self.open = false,
                INDEX if self.open => self.index = v,
                INDEX => {
                    self.key.push(v);
                    let key: &[u8] = if self.ite { &[0x87, 0x01, 0x55, 0x55] } else { &[0x87, 0x87] };
                    if self.key.ends_with(key) {
                        self.open = true;
                        self.key.clear();
                    }
                }
                DATA if !self.open => {}
                DATA => match self.index {
                    0x07 if self.deaf_select => {}
                    0x07 => self.device = v,
                    0x02 if self.ite && v & 0x02 != 0 => self.open = false,
                    reg => {
                        self.cfg.insert(self.cfg_key(reg), v);
                    }
                },
                _ if !let_through => return Err(Fail::Denied),
                p if p == self.base + 5 => self.hw_index = self.index_taken.filter(|taken| taken.0 == v).map_or(v, |taken| taken.1),
                _ if !self.ite && self.hw_index == 0x4E => self.bank = v,
                _ => {
                    let key = self.hw_key();
                    self.set.push((key, v));
                    if !self.refuses.contains(&(key, v)) {
                        self.hw.insert(key, v);
                    }
                }
            }
            Ok(())
        }
    }

    impl Unlock for Sim {
        fn allow_chip_ports(&mut self) -> Res<()> {
            self.op()?;
            if !self.open {
                return Err(Fail::Absent);
            }
            // The real module goes through every device to find the addresses and leaves the last one selected.
            (self.allowed, self.device) = (true, 0xFE);
            Ok(())
        }
    }

    /// An NCT6798D with fans on inputs 1 and 7, and decoys where a wrong bank or a wrong register would read.
    fn nuvoton_board() -> Sim {
        let mut s = sim("Nuvoton NCT6798D");
        s.hw.extend([
            (0x4C0, 0x04), (0x4C1, 0xB0), // fan 1: 0x04B0 = 1200 RPM
            (0x4C4, 0xFF), (0x4C5, 0xFF), // fan 3: all ones
            (0x4CC, 0x1F), (0x4CD, 0xFF), // where fan 7 is not
            (0x4CE, 0x02), (0x4CF, 0x58), // fan 7: 0x0258 = 600 RPM
            (0x490, 34), (0x491, 41), (0x492, 0x80), (0x493, 0), (0x494, 126), (0x495, 124),
            (0x480, 67), (0x481, 126), (0x483, 206), (0x484, 126), (0x488, 199), (0x489, 67), (0x48A, 84), (0x48E, 0xFF), (0x05D, 0x01),
            (0x0C0, 0x99), (0x0C1, 0x99), (0x090, 77), (0x081, 77), (0x45D, 0x00), // the same registers in another bank
        ]);
        s
    }

    /// The same with the firmware running the fans: headers 1 to 5 and 7 are wired as outputs, 6 isn't.
    pub(in crate::hw) fn fan_board() -> Sim {
        let mut s = nuvoton_board();
        for (bank, mode, duty) in [(1u16, 0x41, 0x60), (2, 0x10, 0x70), (3, 0x00, 0x80), (8, 0x30, 0x90), (9, 0x23, 0xA0), (0xB, 0x42, 0x50)] {
            s.hw.extend([(bank << 8 | 0x02, mode), (bank << 8 | 0x09, duty)]);
        }
        s
    }

    #[test]
    fn the_headers_wired_as_fan_outputs_are_those_linux_finds() {
        // what nct6775_check_fan_inputs of Linux's nct6775-platform.c, compiled, says of 20,000 made-up register sets,
        // each answer's fan output bits folded into one number
        for (name, linux) in [
            ("Nuvoton NCT6791D", 0xe9170e71a7351f81),
            ("Nuvoton NCT6792D", 0x4cbc6a62daa01f81),
            ("Nuvoton NCT6793D", 0xb43333959674fdd1),
            ("Nuvoton NCT6795D", 0x34229749a3850a51),
            ("Nuvoton NCT6796D", 0x08ffc83476da3a61),
            ("Nuvoton NCT6797D", 0x9f0519d5257c7391),
            ("Nuvoton NCT6798D", 0xaaac77d07eef8d41),
            ("Nuvoton NCT6799D", 0xc0059955a64e4781),
        ] {
            let mut x = 1u32;
            let mut next = || {
                x = x.wrapping_mul(1103515245).wrapping_add(12345);
                (x >> 16) as u8
            };
            let mut all = 0xcbf29ce484222325u64;
            for _ in 0..20_000 {
                let [r1b, r1c, r1d, r2a, r2d, r2f, e0, e6, eb, ed] = std::array::from_fn(|_| next());
                all = (all ^ u64::from(pwm_pins(name, &Pins { r1b, r1c, r1d, r2a, r2d, r2f, e0, e6, eb, ed }))).wrapping_mul(0x100000001b3);
            }
            assert_eq!(all, linux, "{name}");
        }
        assert!(SUPPORTED.iter().filter(|c| c.0.starts_with("Nuvoton")).all(|c| pwm_pins(c.0, &Pins::default()) & 3 == 3));
        assert_eq!(pwm_pins("ITE IT8688E", &Pins::default()), 0);
    }

    #[test]
    fn only_a_chip_whose_wiring_could_be_read_has_fans_to_set() {
        assert_eq!(detect(&mut fan_board()).unwrap().pwm(), [1, 2, 3, 4, 5, 7]);
        assert!(detect(&mut ite_board()).unwrap().pwm().is_empty());
        // each operation of the search failing in turn: all of the headers or none
        let mut clean = fan_board();
        detect(&mut clean).unwrap();
        let found: Vec<_> = (0..clean.ops).filter_map(|n| detect(&mut Sim { fail: n..n + 1, ..fan_board() }).ok()).map(|c| c.pwm().len()).collect();
        assert!(found.contains(&0) && found.iter().all(|n| [0, 6].contains(n)), "{found:?}");
    }

    #[test]
    fn a_chip_whose_wiring_couldnt_be_read_is_searched_for_again_while_a_fan_waits_to_go_back() {
        let mut s = fan_board();
        let mut chip = Chip { pwm: 0, ..detect(&mut s).unwrap() };
        assert!(read_or_find(&mut chip, &mut s, true, false, &mut Status::default()).is_none(), "no fan is waiting");
        assert!(read_or_find(&mut chip, &mut s, false, true, &mut Status::default()).is_none(), "not every second");
        assert_eq!(read_or_find(&mut chip, &mut s, true, true, &mut Status::default()), Some(Ok(())));
        assert_eq!(chip.pwm(), [1, 2, 3, 4, 5, 7]);
        // found again with any one operation failing, a chip keeps the wiring it had
        for n in 0..200 {
            let mut chip = detect(&mut fan_board()).unwrap();
            let _ = read_or_find(&mut chip, &mut Sim { fail: n..n + 1, ..fan_board() }, true, true, &mut Status::default());
            assert_eq!(chip.pwm().len(), 6, "{n}");
        }
    }

    #[test]
    fn a_header_that_isnt_an_output_is_never_written() {
        let mut s = fan_board();
        let chip = detect(&mut s).unwrap();
        assert_eq!((chip.fan_regs(&mut s, 6), chip.take(&mut s, 6, 0x40, 128), chip.set(&mut s, 0, 128)), (Err(Fail::Denied), Err(Fail::Denied), Err(Fail::Denied)));
        assert_eq!(chip.give_back(&mut s, 8, (0x40, 1)), GaveBack::Unknown);
        assert!(s.set.is_empty());
    }

    #[test]
    fn a_header_is_taken_set_and_given_back_through_its_two_registers_only() {
        let mut s = fan_board();
        let chip = detect(&mut s).unwrap();
        assert_eq!(chip.fan_regs(&mut s, 7), Ok((0x42, 0x50)));
        // not when its mode isn't the one that was noted
        assert!(chip.take(&mut s, 7, 0x41, 128).is_err() && s.set.is_empty());
        chip.take(&mut s, 7, 0x42, 128).unwrap();
        chip.set(&mut s, 7, 140).unwrap();
        assert_eq!(chip.give_back(&mut s, 7, (0x42, 0x50)), GaveBack::Firmware);
        // the speed before the mode as it is taken, the mode before the speed as it goes back
        assert_eq!(s.set, [(0xB09, 128), (0xB02, 0x02), (0xB09, 128), (0xB09, 140), (0xB02, 0x42), (0xB09, 0x50)]);
        assert_eq!(s.bank, 0);
        // one the firmware runs already is left alone
        assert_eq!((chip.give_back(&mut s, 7, (0x42, 0x50)), s.set.len()), (GaveBack::Firmware, 6));
        // a chip that isn't itself gets no fan register
        s.maker = (0, 0);
        assert_eq!((chip.set(&mut s, 7, 200), chip.give_back(&mut s, 7, (0x42, 0x50)), s.set.len()), (Err(Fail::Absent), GaveBack::Unknown, 6));
    }

    #[test]
    fn a_header_that_doesnt_take_its_mode_back_runs_at_full_speed() {
        let mut s = fan_board();
        let chip = detect(&mut s).unwrap();
        chip.take(&mut s, 1, 0x41, 60).unwrap();
        s.refuses = vec![(0x102, 0x41)];
        assert_eq!((chip.give_back(&mut s, 1, (0x41, 0x60)), s.hw[&0x109]), (GaveBack::FullSpeed, 0xFF));
        s.refuses.push((0x109, 0xFF));
        s.hw.insert(0x109, 60);
        assert_eq!(chip.give_back(&mut s, 1, (0x41, 0x60)), GaveBack::Unknown);
    }

    /// An IT8688E with every kind of fan count, and inputs 4 to 6 set to temperature, voltage, temperature.
    fn ite_board() -> Sim {
        let mut s = sim("ITE IT8688E");
        s.hw.extend([
            (0x13, 0x70), (0x0C, 0x30), // inputs 1 to 5 in use, 6 not
            (0x0D, 0xA3), (0x18, 0x02), // fan 1: 0x02A3 = 675, 1350000 / (675 * 2) = 1000 RPM
            (0x0E, 0xFF), (0x19, 0xFF), // fan 2: no pulses
            (0x0F, 0x00), (0x1A, 0x00), // fan 3: no reading
            (0x80, 0x3F), (0x81, 0x00), // fan 4: 0x003F, too fast to be a fan
            (0x82, 0x00), (0x83, 0x02), // fan 5: 0x0200 = 512, 1350000 / 1024 = 1318.359375 RPM
            (0x4C, 0xA3), (0x4D, 0x02), // fan 6: a believable count on an input that isn't in use
            (0x77, 0b10_01_11),
            (0x29, 30), (0x2A, 45), (0x2B, 0), (0x2C, 50), (0x2D, 60), (0x2E, 38),
            (0x50, 0xBF), (0x20, 100), (0x21, 168), (0x26, 90), (0x27, 138), (0x28, 127), (0x2F, 137), // input 6 isn't switched on
        ]);
        s
    }

    fn pass(s: &mut Sim) -> Result<(String, Status), String> {
        let chip = detect(s)?;
        let mut out = Status::default();
        chip.read(s, &mut out);
        Ok((chip.name(), out))
    }

    fn temps(list: &[(&str, f32)]) -> Vec<(String, f32)> {
        list.iter().map(|&(name, c)| (name.to_string(), c)).collect()
    }

    /// Every write tried is one the reader may make, and a value never follows a register number that failed.
    fn only_allowed_writes(s: &Sim) {
        let (number, value) = (s.base + 5, s.base + 6);
        let mut before = None;
        for &(port, v, ok) in &s.writes {
            let fine = match port {
                // Keys, exits and the numbers of the configuration registers that are read.
                INDEX => [0x87, 0x01, 0x55, 0xAA, 0x20, 0x21, 0x07, 0x30, 0x60, 0x61, 0x28, 0x02].contains(&v)
                    || !s.ite && [0x1B, 0x1C, 0x1D, 0x2A, 0x2D, 0x2F, 0xE6, 0xE0, 0xEB, 0xED].contains(&v),
                // Device select, ITE's exit, and the lock bit when (and only when) the firmware had set it.
                DATA => {
                    before == Some((INDEX, 0x07, true)) && (v == s.monitoring() || !s.ite && v == 0x12)
                        || before == Some((INDEX, 0x02, true)) && v == 0x02
                        || before == Some((INDEX, 0x28, true)) && !s.ite && s.lock & 0x10 != 0 && v == s.lock & !0x10
                }
                // ITE: the registers that are read; never 1 to 3, where reading clears the alarms.
                p if p == number && s.ite => matches!(v, 0x00 | 0x06 | 0x0C..=0x0F | 0x13 | 0x18..=0x1A | 0x29..=0x2E | 0x20..=0x28 | 0x2F | 0x50 | 0x4C | 0x4D | 0x58 | 0x77 | 0x80..=0x83),
                p if p == number => matches!(v, 0x4E | 0x4F | 0x5D | 0x80..=0x8E | 0x90..=0x95 | 0xC0..=0xCB | 0xCE | 0xCF),
                // Nuvoton's bank and nothing else.
                p if p == value => !s.ite && before == Some((number, 0x4E, true)) && matches!(v, 0x80 | 0x00 | 0x04),
                _ => false,
            };
            assert!(fine, "{:#x} written to port {port:#x} after {before:x?} ({})", v, s.id);
            assert!(!(0x4E..=0x4F).contains(&port));
            before = Some((port, v, ok));
        }
    }

    /// The last thing tried at the configuration ports was an exit.
    fn exit_was_sent(s: &Sim) -> bool {
        let cfg: Vec<_> = s.writes.iter().filter(|w| w.0 == INDEX || w.0 == DATA).collect();
        matches!(cfg.as_slice(), [.., (INDEX, 0xAA, _)] | [.., (INDEX, 0x02, true), (DATA, 0x02, _)] | [.., (INDEX, 0x02, false)])
    }

    fn wrote_to_monitoring(s: &Sim) -> bool {
        s.writes.iter().any(|w| w.0 != INDEX && w.0 != DATA)
    }

    #[test]
    fn each_supported_chip_is_found_named_and_read_with_allowed_writes_only() {
        for &(name, id, fans) in SUPPORTED {
            for reg_28 in [0x00, 0x10] {
                let mut s = sim(name).locked(reg_28);
                let (named, out) = pass(&mut s).unwrap();
                assert_eq!(named, name);
                assert_eq!(out.fans, vec![if s.ite { None } else { Some(0.0) }; fans], "{name}");
                assert!(!s.open && s.bank == 0, "{name} left open, or on bank {}", s.bank);
                assert_eq!(s.ite, id >> 8 == 0x86);
                only_allowed_writes(&s);
            }
        }
    }

    #[test]
    fn the_supported_chips_are_the_thirteen_the_references_agree_on() {
        // Written out again from the notes, so that a slip in the table is not also the tests' expectation.
        let agreed: [(&str, u16, usize); 13] = [
            ("Nuvoton NCT6791D", 0xC803, 6), ("Nuvoton NCT6792D", 0xC911, 6), ("Nuvoton NCT6793D", 0xD121, 6), ("Nuvoton NCT6795D", 0xD352, 6),
            ("Nuvoton NCT6796D", 0xD423, 6), ("Nuvoton NCT6797D", 0xD451, 7), ("Nuvoton NCT6798D", 0xD42B, 7), ("Nuvoton NCT6799D", 0xD802, 7),
            ("ITE IT8620E", 0x8620, 5), ("ITE IT8628E", 0x8628, 6), ("ITE IT8686E", 0x8686, 6), ("ITE IT8688E", 0x8688, 6), ("ITE IT8689E", 0x8689, 6),
        ];
        assert_eq!(SUPPORTED, agreed);
    }

    #[test]
    fn nuvoton_fans_and_temperatures_are_what_the_registers_say() {
        let mut s = nuvoton_board();
        let (_, out) = pass(&mut s).unwrap();
        assert_eq!(out.fans, [Some(1200.0), Some(0.0), None, Some(0.0), Some(0.0), Some(0.0), Some(600.0)]);
        // AUXTIN0 reads -128, AUXTIN1 0 and AUXTIN2 126: nothing is connected there.
        assert_eq!(out.board_temps, temps(&[("SYSTIN", 34.0), ("CPUTIN", 41.0), ("AUXTIN3", 124.0)]));
        assert_eq!(s.bank, 0);
    }

    /// Whole millivolts, so that the comparison isn't about rounding.
    fn millivolts(out: &Status) -> Vec<(u8, i32)> {
        out.board_volts.iter().map(|v| (v.0, (v.1 * 1000.0).round() as i32)).collect()
    }

    #[test]
    fn nuvoton_voltages_are_doubled_where_that_chip_halves_them_and_only_there() {
        // 8 mV a count. Inputs 3 and 8 are doubled on every one of these chips, 9 and 10 on the NCT6798D and NCT6799D.
        // The rest reads zero, and input 14 all ones: not there. (The numbers are this test's own.)
        for (id, nine, ten) in [(0xD42B, 1072, 1344), (0xD802, 1072, 1344), (0xD423, 536, 672), (0xC803, 536, 672)] {
            let mut s = nuvoton_board().with_id(id);
            let (name, out) = pass(&mut s).unwrap();
            assert_eq!(millivolts(&out), [(0, 536), (1, 1008), (3, 3296), (4, 1008), (8, 3184), (9, nine), (10, ten)], "{name}");
            only_allowed_writes(&s);
        }
        // the battery's switch is off, or can't be read: its register holds an old value
        let mut s = nuvoton_board();
        s.hw.insert(0x05D, 0xFE);
        assert!(!pass(&mut s).unwrap().1.board_volts.iter().any(|v| v.0 == 8));
        // a chip that stops answering takes its voltages with it
        let chip = detect(&mut s).unwrap();
        let mut out = Status { board_volts: vec![(4, 1.0)], ..Status::default() };
        chip.read(&mut s.locked(0x10), &mut out);
        assert!(out.board_volts.is_empty());
    }

    #[test]
    fn ite_voltages_are_only_those_the_chip_says_it_measures() {
        // 12 mV a count, twice that inside the chip. Input 6's bit is clear; input 11's pin is set to a voltage.
        let mut s = ite_board();
        assert_eq!(millivolts(&pass(&mut s).unwrap().1), [(0, 1200), (1, 2016), (7, 1656), (8, 3048), (11, 720)]);
        only_allowed_writes(&s);
        let mut s = ite_board().with_id(0x8689);
        assert_eq!(millivolts(&pass(&mut s).unwrap().1), [(0, 1200), (1, 2016), (7, 3312), (8, 3048), (9, 3288), (11, 720)]);
        let mut s = ite_board().with_id(0x8686);
        assert_eq!(millivolts(&pass(&mut s).unwrap().1), [(0, 1200), (1, 2016), (7, 3312), (8, 3048), (11, 720)]);
        // the same pin set to a temperature is that, never both
        s.hw.insert(0x77, 0b10_10_11);
        let (_, out) = pass(&mut s).unwrap();
        assert!(out.board_temps.iter().any(|t| t.0 == "Temperature 5") && !out.board_volts.iter().any(|v| v.0 == 11));
        // measuring switched off: no voltage, and it stays off
        s.hw.insert(0x50, 0);
        assert!(pass(&mut s).unwrap().1.board_volts.is_empty() && s.hw[&0x50] == 0);
        only_allowed_writes(&s);
    }

    #[test]
    fn a_chip_with_six_fan_inputs_is_not_asked_for_a_seventh() {
        let mut s = nuvoton_board().with_id(0xD423);
        let (name, out) = pass(&mut s).unwrap();
        assert_eq!((name.as_str(), out.fans.len()), ("Nuvoton NCT6796D", 6));
        assert!(!s.writes.contains(&(s.base + 5, 0xCE, true)));
    }

    #[test]
    fn ite_fans_and_temperatures_are_what_the_registers_say() {
        let mut s = ite_board();
        let (_, out) = pass(&mut s).unwrap();
        assert_eq!(out.fans, [Some(1000.0), Some(0.0), None, None, Some(1_350_000.0 / 1024.0), None]);
        // Input 3 reads 0; input 5's pin is a voltage.
        assert_eq!(out.board_temps, temps(&[("Temperature 1", 30.0), ("Temperature 2", 45.0), ("Temperature 4", 50.0), ("Temperature 6", 38.0)]));
        only_allowed_writes(&s);
    }

    #[test]
    fn a_nuvoton_bank_that_something_else_moves_between_reads_does_not_change_the_readings() {
        // After every read the bank is back on 0, where the board has other numbers in the same registers.
        let mut s = Sim { bank_moved_to: Some(0), ..nuvoton_board() };
        let (_, out) = pass(&mut s).unwrap();
        assert_eq!(out.fans, [Some(1200.0), Some(0.0), None, Some(0.0), Some(0.0), Some(0.0), Some(600.0)]);
        assert_eq!(out.board_temps, temps(&[("SYSTIN", 34.0), ("CPUTIN", 41.0), ("AUXTIN3", 124.0)]));
        only_allowed_writes(&s);
    }

    #[test]
    fn each_ite_fan_input_is_read_when_its_own_bit_says_it_is_in_use_and_only_then() {
        // Per input: count low byte, count high byte, and the register and bit that switch it on.
        let inputs: [(u16, u16, u16, u8); 6] = [(0x0D, 0x18, 0x13, 4), (0x0E, 0x19, 0x13, 5), (0x0F, 0x1A, 0x13, 6), (0x80, 0x81, 0x0C, 4), (0x82, 0x83, 0x0C, 5), (0x4C, 0x4D, 0x0C, 2)];
        for (n, &(.., on, bit)) in inputs.iter().enumerate() {
            let mut s = ite_board();
            // Input 1 counts 600, input 2 700 and so on, so that no two give the same speed.
            for (i, &(low, high, ..)) in (0u16..).zip(&inputs) {
                let count = 600 + 100 * i;
                s.hw.extend([(low, count as u8), (high, (count >> 8) as u8)]);
            }
            s.hw.extend([(0x13, 0x00), (0x0C, 0x00)]);
            s.hw.insert(on, 1 << bit);
            let mut right = [None; 6];
            right[n] = Some(1_350_000.0 / ((600.0 + 100.0 * n as f32) * 2.0));
            assert_eq!(pass(&mut s).unwrap().1.fans, right, "input {}", n + 1);
        }
    }

    #[test]
    fn each_of_ite_temperatures_4_to_6_is_shown_when_its_own_pin_is_a_temperature_and_only_then() {
        // Register 0x77: bits 1:0 are input 4's, 3:2 input 5's, 5:4 input 6's. The board reads 50, 60 and 38 there.
        for (shift, shown) in [(0, ("Temperature 4", 50.0)), (2, ("Temperature 5", 60.0)), (4, ("Temperature 6", 38.0))] {
            for (kind, others) in [(2, 0b00_00_00), (3, 0b01_01_01)] {
                let mut s = ite_board();
                s.hw.insert(0x77, others & !(0x03 << shift) | kind << shift);
                assert_eq!(pass(&mut s).unwrap().1.board_temps, temps(&[("Temperature 1", 30.0), ("Temperature 2", 45.0), shown]), "{kind} << {shift}");
            }
        }
        for none in [0b00_00_00, 0b01_01_01] {
            let mut s = ite_board();
            s.hw.insert(0x77, none);
            assert_eq!(pass(&mut s).unwrap().1.board_temps, temps(&[("Temperature 1", 30.0), ("Temperature 2", 45.0)]));
        }
    }

    #[test]
    fn fan_counts_temperatures_and_addresses_decode_as_the_references_say() {
        assert_eq!([0x0000, 0x003F, 0x0040, 0xFFFE, 0xFFFF].map(ite_rpm), [None, None, Some(1_350_000.0 / 128.0), Some(1_350_000.0 / 131_068.0), Some(0.0)]);
        assert_eq!([0u8, 1, 125, 126, 127, 0x80, 0xFF].map(celsius), [None, Some(1.0), None, None, None, None, None]);
        assert_eq!((base(0x0290, 0x0290, false), base(0x0A40, 0x0A40, true)), (Some(0x0290), Some(0x0A40)));
        // Nuvoton may give its register-number port; no other odd address is taken, and never from an ITE chip.
        assert_eq!((base(0x0295, 0x0295, false), base(0x0295, 0x0295, true), base(0x0297, 0x0297, false)), (Some(0x0290), None, None));
        assert_eq!([(0x0290, 0x0298), (0, 0), (0x00F8, 0x00F8), (0x1290, 0x1290), (0xFFFF, 0xFFFF)].map(|(a, b)| base(a, b, false)), [None; 5]);
    }

    #[test]
    fn an_id_cinder_does_not_know_or_the_references_disagree_about_is_named_and_not_read() {
        // Unknown revisions, the ids Linux and LibreHardwareMonitor read as different chips, and other makers' chips.
        for (name, id) in [("Nuvoton NCT6798D", 0xD428), ("Nuvoton NCT6798D", 0xD42A), ("Nuvoton NCT6799D", 0xD806), ("Nuvoton NCT6799D", 0xD801), ("Nuvoton NCT6792D", 0xC913), ("Nuvoton NCT6791D", 0xC800), ("Nuvoton NCT6791D", 0x1234), ("ITE IT8628E", 0x8625), ("ITE IT8689E", 0x8696)] {
            let mut s = sim(name).with_id(id).locked(0x10);
            assert_eq!(detect(&mut s).unwrap_err(), format!("A chip Cinder doesn't know (id {id:#06x})."));
            assert!(!s.open && !s.allowed && !wrote_to_monitoring(&s), "{id:#x}");
            assert_eq!(s.cfg[&(0xFF, 0x28)], 0x10);
            only_allowed_writes(&s);
        }
    }

    #[test]
    fn ports_nobody_answers_at_get_both_keys_both_exits_and_nothing_else() {
        let mut s = sim("Nuvoton NCT6798D").with_id(0xFFFF);
        assert_eq!(detect(&mut s).unwrap_err(), "No sensor chip found.");
        let sent: Vec<_> = s.writes.iter().map(|w| (w.0, w.1)).collect();
        let id = [(INDEX, 0x20), (INDEX, 0x21)];
        let nuvoton = [(INDEX, 0x87), (INDEX, 0x87), id[0], id[1], (INDEX, 0xAA)];
        let ite = [(INDEX, 0x87), (INDEX, 0x01), (INDEX, 0x55), (INDEX, 0x55), id[0], id[1], (INDEX, 0x02), (DATA, 0x02)];
        assert_eq!(sent, [&id[..], &nuvoton[..], &ite[..]].concat());
        assert!(!s.open);
    }

    #[test]
    fn a_monitoring_device_the_firmware_switched_off_is_reported_and_not_switched_on() {
        for name in ["Nuvoton NCT6799D", "ITE IT8689E"] {
            let mut s = sim(name).locked(0x10);
            s.cfg.insert((s.monitoring(), 0x30), 0x00);
            assert_eq!(detect(&mut s).unwrap_err(), format!("{name}: its monitoring is switched off by the firmware."));
            assert_eq!((s.cfg[&(s.monitoring(), 0x30)], s.cfg[&(0xFF, 0x28)]), (0x00, 0x10));
            assert!(!s.open && !wrote_to_monitoring(&s));
            only_allowed_writes(&s);
        }
    }

    #[test]
    fn an_address_that_cannot_be_right_is_refused() {
        for name in ["Nuvoton NCT6795D", "ITE IT8620E"] {
            for at in [0x0000, 0x00F8, 0x0293, 0x1290, 0xFFFF] {
                let mut s = sim(name);
                s.reports_base(at);
                assert_eq!(detect(&mut s).unwrap_err(), format!("{name}: it gives an address Cinder can't use ({at:#06x})."));
                assert!(!s.open && !wrote_to_monitoring(&s));
            }
            let mut s = Sim { shaky_base: true, ..sim(name) };
            assert!(detect(&mut s).unwrap_err().contains("an address Cinder can't use"));
            assert!(!s.open && !wrote_to_monitoring(&s));
        }
    }

    #[test]
    fn an_ite_chip_that_must_be_left_alone_gets_nothing_after_its_id_was_read() {
        for id in LEAVE_ALONE {
            // As the firmware leaves them: in configuration mode, answering without a key.
            let mut s = Sim { open: true, ..sim("ITE IT8689E").with_id(id) };
            assert_eq!(detect(&mut s).unwrap_err(), format!("An ITE chip that must be left alone (id {id:#06x})."));
            assert_eq!(s.writes, [(INDEX, 0x20, true), (INDEX, 0x21, true)]);
            assert!(s.open && !s.allowed);
            // Even one that only answered to the key: no exit, which is what would hang the PC.
            let mut s = sim("ITE IT8689E").with_id(id);
            assert!(detect(&mut s).unwrap_err().contains("must be left alone"));
            assert_eq!(s.writes[s.writes.len() - 2..], [(INDEX, 0x20, true), (INDEX, 0x21, true)]);
            assert!(s.open && !s.allowed);
        }
    }

    #[test]
    fn a_chip_the_firmware_left_in_configuration_mode_gets_no_key_and_no_exit() {
        let mut s = Sim { open: true, ..ite_board() };
        let (name, out) = pass(&mut s).unwrap();
        assert_eq!((name.as_str(), out.fans[0]), ("ITE IT8688E", Some(1000.0)));
        assert!(s.open && !s.writes.iter().any(|w| w.0 == INDEX && matches!(w.1, 0x87 | 0x02 | 0xAA)));
        only_allowed_writes(&s);
        // And one Cinder doesn't know, found that way, is left that way too.
        let mut s = Sim { open: true, ..sim("ITE IT8689E").with_id(0x8613) };
        assert_eq!(detect(&mut s).unwrap_err(), "A chip Cinder doesn't know (id 0x8613).");
        assert_eq!(s.writes, [(INDEX, 0x20, true), (INDEX, 0x21, true)]);
    }

    #[test]
    fn the_nuvoton_lock_bit_is_cleared_when_set_and_register_28_is_not_written_when_it_is_clear() {
        let mut s = nuvoton_board().locked(0x5A);
        let (_, out) = pass(&mut s).unwrap();
        assert_eq!((s.cfg[&(0xFF, 0x28)], out.fans[0]), (0x4A, Some(1200.0)));
        assert_eq!(s.writes.iter().filter(|w| w.0 == DATA).map(|w| w.1).collect::<Vec<_>>(), [0x0B, 0x4A, 0x12]);

        let mut s = nuvoton_board().locked(0x4A);
        pass(&mut s).unwrap();
        assert_eq!(s.writes.iter().filter(|w| w.0 == DATA).map(|w| w.1).collect::<Vec<_>>(), [0x0B, 0x12]);

        // ITE chips have no such bit: register 0x28 isn't even read.
        let mut s = ite_board().locked(0x10);
        pass(&mut s).unwrap();
        assert!(s.cfg[&(0xFF, 0x28)] == 0x10 && !s.writes.contains(&(INDEX, 0x28, true)));
    }

    #[test]
    fn a_nuvoton_chip_that_stops_identifying_gives_nothing_and_its_bank_goes_back_to_0() {
        let mut s = nuvoton_board();
        let chip = detect(&mut s).unwrap();
        let mut out = Status::default();
        chip.read(&mut s, &mut out);
        assert_eq!(out.fans.len(), 7);
        // The firmware locks the ports again (as after sleep): every register reads all ones.
        s = s.locked(0x10);
        chip.read(&mut s, &mut out);
        assert_eq!((out.fans.len(), out.board_temps.len(), s.bank), (0, 0, 0));
        // Empty fans is the cue `read` documents: finding the chip again opens the lock and the readings are back.
        let (_, out) = pass(&mut s).unwrap();
        assert_eq!((s.cfg[&(0xFF, 0x28)], out.fans[0], out.fans.len()), (0x00, Some(1200.0), 7));
        only_allowed_writes(&s);
    }

    #[test]
    fn a_chip_that_stops_answering_is_found_again_when_the_caller_allows_and_only_then() {
        let mut s = nuvoton_board();
        let mut chip = detect(&mut s).unwrap();
        let mut out = Status::default();
        // it answers: nothing is searched for, allowed or not (no key goes to the configuration ports)
        let keys = |s: &Sim| s.writes.iter().filter(|w| *w == &(INDEX, 0x87, true)).count();
        let before = keys(&s);
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), None);
        assert_eq!((out.fans.len(), out.fans[0], keys(&s)), (7, Some(1200.0), before));
        // the firmware closes the lock (as after sleep): no answer, and no search while the caller holds it back
        s = s.locked(0x10);
        assert_eq!(read_or_find(&mut chip, &mut s, false, false, &mut out), None);
        assert_eq!((out.fans.len(), out.board_temps.len(), keys(&s), s.cfg[&(0xFF, 0x28)]), (0, 0, before, 0x10));
        // which is a second without readings, not a chip without fan inputs
        chip.no_reading(&mut out);
        assert_eq!((out.fans.as_slice(), out.board_temps.len()), (&[None; 7][..], 0));
        // allowed: found again, the lock opened, and this same pass has the readings
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), Some(Ok(())));
        assert_eq!((out.fans.len(), out.fans[0], out.fans[6], s.cfg[&(0xFF, 0x28)]), (7, Some(1200.0), Some(600.0), 0x00));
        assert_eq!(out.board_temps, temps(&[("SYSTIN", 34.0), ("CPUTIN", 41.0), ("AUXTIN3", 124.0)]));
        assert!(!s.open && s.bank == 0);
        only_allowed_writes(&s);
        // a search that finds no chip Cinder knows says so, leaves the pass empty and keeps the chip for the next try
        let mut gone = nuvoton_board();
        let mut chip = detect(&mut gone).unwrap();
        gone = gone.locked(0x10).with_id(0xD42A);
        assert_eq!(read_or_find(&mut chip, &mut gone, true, false, &mut out), Some(Err("A chip Cinder doesn't know (id 0xd42a).".into())));
        assert_eq!((out.fans.len(), chip.name().as_str(), gone.cfg[&(0xFF, 0x28)]), (0, "Nuvoton NCT6798D", 0x10));
    }

    #[test]
    fn a_nuvoton_chip_is_searched_for_three_times_in_a_row_and_then_left_alone_until_it_reads_again() {
        let mut s = nuvoton_board();
        let mut chip = detect(&mut s).unwrap();
        let mut out = Status::default();
        let keys = |s: &Sim| s.writes.iter().filter(|w| *w == &(INDEX, 0x87, true)).count();
        let before = keys(&s);
        // it stops identifying and no search brings it back (its lock is open: something else is wrong with it)
        s.maker = (0x5C, 0x00);
        let searched: Vec<_> = (0..6).map(|_| read_or_find(&mut chip, &mut s, true, false, &mut out)).collect();
        let still_quiet = || Some(Err("It was found again and still gives no readings.".to_string()));
        assert_eq!(searched, [still_quiet(), still_quiet(), still_quiet(), None, None, None]);
        // three searches, each one Nuvoton key of two bytes, and none after them
        assert_eq!((keys(&s), out.fans.len(), chip.name().as_str()), (before + 6, 0, "Nuvoton NCT6798D"));
        assert!(!s.open && s.bank == 0);
        only_allowed_writes(&s);
        // it reads by itself again: the count starts over, and the next time it goes quiet it is searched for again
        s.maker = (0x5C, 0xA3);
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), None);
        assert_eq!((out.fans.len(), keys(&s)), (7, before + 6));
        s.maker = (0x5C, 0x00);
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), still_quiet());
        assert_eq!(keys(&s), before + 8);
    }

    #[test]
    fn an_ite_chip_that_stops_answering_is_never_searched_for_again() {
        // an IT8689E after resume: another bank is left selected, which nothing Cinder may write puts right
        let mut s = ite_board().with_id(0x8689);
        let mut chip = detect(&mut s).unwrap();
        let mut out = Status::default();
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), None);
        assert_eq!(out.fans[0], Some(1000.0));
        s.hw.insert(0x06, 0x40);
        let at_configuration_ports = |s: &Sim| s.writes.iter().filter(|w| w.0 == INDEX || w.0 == DATA).count();
        let before = at_configuration_ports(&s);
        for _ in 0..5 {
            assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), None);
            assert!(out.fans.is_empty() && out.board_temps.is_empty());
        }
        // not a byte went to 0x2E or 0x2F, and the bank register was not written
        assert_eq!(at_configuration_ports(&s), before);
        assert!(!s.writes.iter().any(|w| w.0 == s.base + 6));
        // the bank goes back by itself (the other tool put it back): the readings are back without a search
        s.hw.insert(0x06, 0x00);
        assert_eq!(read_or_find(&mut chip, &mut s, true, false, &mut out), None);
        assert_eq!((out.fans[0], at_configuration_ports(&s)), (Some(1000.0), before));
    }

    #[test]
    fn an_ite_value_read_after_something_else_moved_the_register_number_is_no_reading() {
        // fan 1's count is 0x02A3 (1000 RPM). Something puts fan 2's low byte's number (0x0E, which holds 0xFF) in
        // right after Cinder asked for fan 1's (0x0D): the value that comes back would make 0x02FF, 880 RPM
        let mut s = Sim { index_taken: Some((0x0D, 0x0E)), ..ite_board().with_id(0x8689) };
        let (name, out) = pass(&mut s).unwrap();
        assert_eq!(name, "ITE IT8689E");
        assert_eq!(out.fans, [None, Some(0.0), None, None, Some(1_350_000.0 / 1024.0), None]);
        only_allowed_writes(&s);
        // the same with a register the whole pass depends on (the maker's id): no pass at all, rather than a wrong one
        let mut s = Sim { index_taken: Some((0x58, 0x0E)), ..ite_board().with_id(0x8689) };
        let (_, out) = pass(&mut s).unwrap();
        assert!(out.fans.is_empty() && out.board_temps.is_empty());
        // every ITE chip but the IT8688E is checked this way
        for &(name, id, _) in SUPPORTED.iter().filter(|c| c.0.starts_with("ITE") && c.1 != 0x8688) {
            let mut s = Sim { index_taken: Some((0x0D, 0x0E)), ..ite_board().with_id(id) };
            assert_eq!(pass(&mut s).unwrap().1.fans[0], None, "{name}");
        }
        // the known limit: an IT8688E's reads aren't, and the wrong byte goes through (1 350 000 / (767 × 2))
        let mut s = Sim { index_taken: Some((0x0D, 0x0E)), ..ite_board() };
        assert_eq!(pass(&mut s).unwrap().1.fans[0], Some(1_350_000.0 / 1534.0));
    }

    #[test]
    fn a_nuvoton_chip_with_either_byte_of_the_makers_id_wrong_gives_nothing() {
        for maker in [(0x5C, 0x00), (0x00, 0xA3), (0xA3, 0x5C), (0xFF, 0xFF)] {
            let mut s = Sim { maker, ..nuvoton_board() };
            let (_, out) = pass(&mut s).unwrap();
            assert!(out.fans.is_empty() && out.board_temps.is_empty() && s.bank == 0, "{maker:x?}");
            only_allowed_writes(&s);
        }
    }

    #[test]
    fn the_lock_is_not_touched_when_the_device_select_did_not_take_or_the_id_changed() {
        let deaf = Sim { deaf_select: true, ..nuvoton_board().locked(0x10) };
        // The id of another chip of the family, and nothing at all.
        let other = Sim { id_later: Some(0xD42A), ..nuvoton_board().locked(0x10) };
        let gone = Sim { id_later: Some(0xFFFF), ..nuvoton_board().locked(0x10) };
        for mut s in [deaf, other, gone] {
            assert!(detect(&mut s).unwrap_err().contains("couldn't be read"));
            // Register 0x28 is as the firmware left it, and the device select is the only value that was sent.
            assert_eq!(s.cfg[&(0xFF, 0x28)], 0x10);
            assert_eq!(s.writes.iter().filter(|w| w.0 == DATA).map(|w| w.1).collect::<Vec<_>>(), [0x0B]);
            assert!(!s.open && !wrote_to_monitoring(&s));
            only_allowed_writes(&s);
        }
        // An ITE chip's select is checked the same way.
        let mut s = Sim { deaf_select: true, ..ite_board() };
        assert!(detect(&mut s).is_err() && !s.open && !wrote_to_monitoring(&s));
    }

    #[test]
    fn an_ite_chip_that_does_not_identify_gives_nothing() {
        // Another maker's id; LibreHardwareMonitor's second id, which Linux doesn't take; register 0 bit 7 set; bit 4 clear; bit 0 clear (monitoring not started).
        for (reg, v) in [(0x58, 0x5C), (0x58, 0x7F), (0x00, 0x93), (0x00, 0x03), (0x00, 0x12)] {
            let mut s = ite_board();
            s.hw.insert(reg, v);
            let chip = detect(&mut s).unwrap();
            let mut out = Status::default();
            chip.read(&mut s, &mut out);
            assert!(out.fans.is_empty() && out.board_temps.is_empty(), "{reg:#x} = {v:#x}");
            // and the log's line says what the register held, with nothing written to find out
            let before = s.writes.len();
            let said = chip.quiet(&mut s);
            assert!(said.starts_with("ITE ") && said.contains(&format!("{v:#04x}")), "{said}");
            assert!(s.writes[before..].iter().all(|w| w.0 == chip.base + 5), "{:?}", &s.writes[before..]);
        }
    }

    #[test]
    fn an_ite_bank_that_is_not_0_before_or_after_drops_the_whole_pass() {
        for bank in [0x20, 0x40, 0x80] {
            let mut before = ite_board();
            before.hw.insert(0x06, bank);
            let mut after = Sim { bank_later: Some(bank), ..ite_board() };
            for s in [&mut before, &mut after] {
                let chip = detect(s).unwrap();
                let mut out = Status { fans: vec![Some(900.0)], board_temps: temps(&[("Temperature 1", 40.0)]), ..Status::default() };
                chip.read(s, &mut out);
                assert!(out.fans.is_empty() && out.board_temps.is_empty(), "bank bits {bank:#x}");
                // The bank register is never written, not even to put it right.
                assert!(!s.writes.iter().any(|w| w.0 == s.base + 6));
            }
        }
        // The low bits of that register are not the bank.
        let mut s = ite_board();
        s.hw.insert(0x06, 0x1F);
        assert_eq!(pass(&mut s).unwrap().1.fans[0], Some(1000.0));
    }

    #[test]
    fn a_port_failure_anywhere_gives_no_reading_rather_than_a_wrong_one_and_still_leaves_configuration_mode() {
        let boards: [fn() -> Sim; 4] = [|| nuvoton_board().locked(0x10), nuvoton_board, ite_board, || Sim { open: true, ..ite_board() }];
        for board in boards {
            let mut clean = board();
            let (_, right) = pass(&mut clean).unwrap();
            assert!(clean.ops > 40);
            // One operation fails, or that one and every one after it (the driver went away).
            for fail in (0..clean.ops).flat_map(|n| [n..n + 1, n..usize::MAX]) {
                let mut s = Sim { fail: fail.clone(), ..board() };
                let was_open = s.open;
                let got = pass(&mut s);
                only_allowed_writes(&s);
                if s.writes.iter().any(|w| w.1 == 0x87) {
                    assert!(exit_was_sent(&s), "{fail:?}: no exit after a key");
                } else {
                    assert_eq!(s.open, was_open, "{fail:?}");
                }
                // Nuvoton: once a bank was selected, the last thing tried at the monitoring ports is bank 0.
                let (number, value) = (s.base + 5, s.base + 6);
                let hw: Vec<_> = s.writes.iter().filter(|w| w.0 == number || w.0 == value).collect();
                if hw.iter().any(|w| w.0 == value) {
                    assert!(matches!(hw.as_slice(), [.., (_, 0x4E, true), (_, 0x00, _)] | [.., (_, 0x4E, false)]), "{fail:?}: bank not put back");
                }
                let Ok((_, out)) = got else { continue };
                assert!(out.fans.is_empty() || out.fans.len() == right.fans.len(), "{fail:?}");
                for (fan, right) in out.fans.iter().zip(&right.fans) {
                    assert!(fan.is_none() || fan == right, "{fail:?}: {fan:?} for {right:?}");
                }
                assert!(out.board_temps.iter().all(|t| right.board_temps.contains(t)), "{fail:?}: {:?}", out.board_temps);
                assert!(out.board_volts.iter().all(|v| right.board_volts.contains(v)), "{fail:?}: {:?}", out.board_volts);
            }
        }
    }
}
