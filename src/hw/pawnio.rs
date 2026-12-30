//! PawnIO, the signed kernel driver: Cinder's only way to the registers, and this module its only user.
//!
//! The service talks to the driver's device directly, with the driver's three control codes (load a module, run one
//! of the module's functions, ask the version): PawnIO's helper DLL isn't loaded, so nothing from PawnIO's folder
//! runs inside a SYSTEM process. One handle holds one module. Only the modules' reading functions are named here.
//!
//! What goes over the wire and what an answer means is in plain functions at the top, tested on every system; the
//! Windows calls are below.

use super::bus::Fail;
use super::cpuid::Vendor;
use super::setup::{MIN_DRIVER, PAWNIO_SITE};

/// The driver's device as Win32 names it. Not `\\.\PawnIO`: PawnIO 2.1.0 had no such name.
const DEVICE: &str = r"\\?\GLOBALROOT\Device\PawnIO";
/// The driver's control codes: device type 41394, functions 0x821, 0x841 and 0x861, buffered, any access.
const LOAD: u32 = 0xA1B2_2084;
const EXECUTE: u32 = 0xA1B2_2104;
const VERSION: u32 = 0xA1B2_2184;

// the driver's and the modules' answers (NTSTATUS), as PawnIO.Modules' ntstatus.inc numbers them
const NOT_IMPLEMENTED: u32 = 0xC000_0002;
const INFO_LENGTH_MISMATCH: u32 = 0xC000_0004;
const ACCESS_VIOLATION: u32 = 0xC000_0005;
const INVALID_PARAMETER: u32 = 0xC000_000D;
const ACCESS_DENIED: u32 = 0xC000_0022;
const PRIVILEGED_INSTRUCTION: u32 = 0xC000_0096;
const NOT_SUPPORTED: u32 = 0xC000_00BB;

/// The lock monitoring programs hold while they use AMD's management network (an address register, then a data one).
pub const PCI: &str = r"Global\Access_PCI";
/// The same for the sensor chip's ports.
pub const ISA: &str = r"Global\Access_ISABUS.HTP.Method";
/// Who may use those locks, as Windows writes such rules: everyone, every right, which is what the other monitoring
/// programs give them. A lock made by SYSTEM with Windows' default rights would shut them out for as long as the
/// service runs.
pub const LOCK_SDDL: &str = "D:(A;;GA;;;WD)";

/// What running a module's function sends: the function's name in 32 bytes, filled up with zeros, then each argument
/// as 8 bytes, lowest first. None for a name the driver would refuse: it wants "ioctl_" in front and a zero within
/// the 32 bytes, so 31 characters at most.
pub fn request(name: &str, cells: &[u64]) -> Option<Vec<u8>> {
    if name.len() > 31 || !name.starts_with("ioctl_") || !name.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let mut buf = vec![0u8; 32];
    buf[..name.len()].copy_from_slice(name.as_bytes());
    buf.extend(cells.iter().flat_map(|c| c.to_le_bytes()));
    Some(buf)
}

/// The driver's version from the number it answers with: major, minor and patch, a byte each below the major
/// (2.2.0 is 0x00020200).
pub fn version(raw: u32) -> [u32; 3] {
    [raw >> 16, raw >> 8 & 0xff, raw & 0xff]
}

/// Whether a control call was answered, from the driver's status (below zero: it failed), the bytes it says it
/// answered with and the bytes asked for. Err: the status. The answer may only be read after Ok: the driver shares
/// one buffer for both directions and leaves in it what it didn't write.
pub fn answer(status: i32, wrote: usize, want: usize) -> Result<(), u32> {
    match status {
        s if s < 0 => Err(s as u32),
        // an answer of another size isn't the answer that was asked for
        _ if wrote != want => Err(INFO_LENGTH_MISMATCH),
        _ => Ok(()),
    }
}

/// PawnIO's module for this processor's registers, out of Intel's and AMD's: its name and the module itself. The
/// other one is never loaded, and a processor of neither maker gets none.
pub fn module_for<'a>(vendor: Vendor, intel: &'a [u8], amd: &'a [u8]) -> Option<(&'static str, &'a [u8])> {
    match vendor {
        Vendor::Intel => Some(("IntelMSR", intel)),
        Vendor::Amd => Some(("AMDFamily17", amd)),
        Vendor::Other => None,
    }
}

/// What a failed call means to a reader. `Other` keeps the code for the log: the driver's own (0xC…) or, from the
/// calls around it, Windows' (a small number).
pub fn fail(status: u32) -> Fail {
    match status {
        ACCESS_DENIED => Fail::Denied,
        // the processor refused the read and the driver caught that; which of the two Windows calls it isn't written
        // down anywhere
        ACCESS_VIOLATION | PRIVILEGED_INSTRUCTION => Fail::Absent,
        // the one function that answers this is AMD's management-network read, when the PC's first host bridge isn't
        // AMD's (a virtual machine): the network isn't there, and asking again won't bring it
        NOT_SUPPORTED => Fail::Absent,
        other => Fail::Other(other),
    }
}

fn update() -> String {
    let [a, b, c] = MIN_DRIVER;
    format!("is older than {a}.{b}.{c}, which Cinder needs. Update it from its site ({PAWNIO_SITE}).")
}

/// Why the device didn't open, from Windows' error code.
pub fn open_error(code: u32) -> String {
    match code {
        // no such file, no such path
        2 | 3 => format!("PawnIO isn't installed, or Windows hasn't loaded it. It comes from its site ({PAWNIO_SITE})."),
        _ => format!("Windows wouldn't open PawnIO (error {code})."),
    }
}

/// The driver's answer to "which version": its number, or the status it failed with.
pub fn version_answer(answer: Result<u32, u32>) -> Result<[u32; 3], String> {
    match answer {
        Ok(raw) => Ok(version(raw)),
        // PawnIO 2.0 can't be asked
        Err(NOT_IMPLEMENTED) => Err(format!("This PawnIO {}", update())),
        Err(status) => Err(format!("PawnIO didn't say its version (status {status:#010X}).")),
    }
}

/// The sentence for a driver older than `MIN_DRIVER`.
pub fn too_old(v: [u32; 3]) -> Option<String> {
    (v < MIN_DRIVER).then(|| format!("PawnIO {}.{}.{} {}", v[0], v[1], v[2], update()))
}

/// The sentence for a module the driver didn't take, or that didn't take this PC.
pub fn refused(module: &str, status: u32) -> String {
    format!("PawnIO didn't take its {module} module on this PC (status {status:#010X}).")
}

/// Where logical processor `n`, counted across processor groups in the system's order, sits: its group and its
/// number there. `sizes`: each group's processors.
pub fn place(n: usize, sizes: &[u32]) -> Option<(u16, u8)> {
    let mut left = n;
    for (group, size) in sizes.iter().enumerate() {
        if left < *size as usize {
            return Some((group as u16, left as u8));
        }
        left -= *size as usize;
    }
    None
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::hw::bus::{Msr, Ports, Res, Smn};
    use crate::hw::superio::Unlock;
    use crate::sys::wide;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use windows_sys::Wdk::System::IO::NtDeviceIoControlFile;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::Security::Authorization::ConvertStringSecurityDescriptorToSecurityDescriptorW;
    use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, SYNCHRONIZE};
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
    use windows_sys::Win32::System::Kernel::PROCESSOR_NUMBER;
    use windows_sys::Win32::System::SystemInformation::GROUP_AFFINITY;
    use windows_sys::Win32::System::Threading::{CreateMutexW, GetActiveProcessorCount, GetActiveProcessorGroupCount, GetCurrentProcessorNumberEx, GetCurrentThread, MUTEX_MODIFY_STATE, OpenMutexW, ReleaseMutex, SetThreadGroupAffinity, WaitForSingleObject};

    /// PawnIO's own signed modules (PawnIO.Modules 0.2.12), unchanged. They aren't in the repository:
    /// packaging\windows\pawnio-modules.ps1 fetches them and build.rs builds them in when they're there.
    pub struct Blobs {
        pub intel: &'static [u8],
        pub amd: &'static [u8],
        pub lpc: &'static [u8],
    }

    #[cfg(pawnio_modules)]
    pub const BLOBS: Option<Blobs> = Some(Blobs {
        intel: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/pawnio/IntelMSR.bin")),
        amd: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/pawnio/AMDFamily17.bin")),
        lpc: include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/assets/pawnio/LpcIO.bin")),
    });
    #[cfg(not(pawnio_modules))]
    pub const BLOBS: Option<Blobs> = None;

    /// A security descriptor made from its text form, freed when dropped.
    pub struct Descriptor(pub *mut c_void);

    impl Descriptor {
        pub fn new(sddl: &str) -> Option<Descriptor> {
            let (text, mut sd) = (wide(sddl), null_mut());
            // SAFETY: the text outlives the call; Windows allocates the descriptor, which `drop` frees
            (unsafe { ConvertStringSecurityDescriptorToSecurityDescriptorW(text.as_ptr(), 1, &mut sd, null_mut()) } != 0).then_some(Descriptor(sd))
        }
    }

    impl Drop for Descriptor {
        fn drop(&mut self) {
            // SAFETY: allocated by Windows for us in `new`
            unsafe { LocalFree(self.0) };
        }
    }

    /// Each processor group's processors, in the system's order.
    pub fn group_sizes() -> Vec<u32> {
        // SAFETY: plain queries
        (0..unsafe { GetActiveProcessorGroupCount() }).map(|g| unsafe { GetActiveProcessorCount(g) }).collect()
    }

    /// One open handle to the driver, with one module in it: the driver keeps a module per handle and never swaps
    /// it. Closing the handle unloads the module; PawnIO can't be updated while one is open.
    pub struct Module(HANDLE);

    impl Drop for Module {
        fn drop(&mut self) {
            // SAFETY: our own handle, closed once
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Module {
        fn open() -> Result<Module, String> {
            let path = wide(DEVICE);
            // SAFETY: the path outlives the call
            let handle = unsafe { CreateFileW(path.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut()) };
            // SAFETY: plain call, right after the one that failed
            if handle == INVALID_HANDLE_VALUE { Err(open_error(unsafe { GetLastError() })) } else { Ok(Module(handle)) }
        }

        /// One control call. Err: the driver's own status, which Windows' DeviceIoControl would translate and blur
        /// (a refused register and one the processor doesn't have must stay apart). `out` only means something
        /// after Ok (see `answer`).
        fn control(&self, code: u32, input: &[u8], out: &mut [u8]) -> Result<(), u32> {
            let (from, to) = (if input.is_empty() { null() } else { input.as_ptr() }, if out.is_empty() { null_mut() } else { out.as_mut_ptr() });
            // SAFETY: both buffers are passed with their lengths and outlive the call, which the driver finishes
            // before it returns (the handle isn't opened for overlapped use)
            let (status, wrote) = unsafe {
                let mut io: IO_STATUS_BLOCK = std::mem::zeroed();
                let status = NtDeviceIoControlFile(self.0, null_mut(), None, null(), &mut io, code, from.cast(), input.len() as u32, to.cast(), out.len() as u32);
                (status, io.Information)
            };
            answer(status, wrote, out.len())
        }

        /// A fresh handle with the signed module `blob` in it. Err: the sentence for `Status::errors`.
        pub fn load(name: &str, blob: &[u8]) -> Result<Module, String> {
            let module = Module::open()?;
            module.control(LOAD, blob, &mut []).map_err(|status| refused(name, status))?;
            Ok(module)
        }

        /// Runs a function of the module that answers nothing.
        pub fn call(&self, name: &str, cells: &[u64]) -> Result<(), u32> {
            self.control(EXECUTE, &request(name, cells).ok_or(INVALID_PARAMETER)?, &mut [])
        }

        /// Runs a function of the module that answers one number.
        fn value(&self, name: &str, cells: &[u64]) -> Res<u64> {
            let mut out = [0u8; 8];
            self.control(EXECUTE, &request(name, cells).ok_or(Fail::Other(INVALID_PARAMETER))?, &mut out).map_err(fail)?;
            Ok(u64::from_le_bytes(out))
        }
    }

    /// The driver's version, asked of the driver itself (no module needed). Err: the sentence for `Status::errors`.
    pub fn driver() -> Result<[u32; 3], String> {
        let bare = Module::open()?;
        let mut raw = [0u8; 4];
        version_answer(bare.control(VERSION, &[], &mut raw).map(|()| u32::from_le_bytes(raw)))
    }

    /// A lock that monitoring programs share by name (`PCI`, `ISA`), so that one program's two-step read isn't cut
    /// in two by another's. It only works between programs that take it.
    pub struct Shared(HANDLE);

    impl Drop for Shared {
        fn drop(&mut self) {
            // SAFETY: our own handle, closed once
            unsafe { CloseHandle(self.0) };
        }
    }

    impl Shared {
        /// Err: the sentence for `Status::errors`.
        pub fn open(name: &str) -> Result<Shared, String> {
            let wide_name = wide(name);
            let handle = Descriptor::new(LOCK_SDDL).map_or(null_mut(), |sd| {
                let rights = SECURITY_ATTRIBUTES { nLength: size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd.0, bInheritHandle: 0 };
                // SAFETY: the name, the rights and the descriptor they point to outlive the calls
                unsafe {
                    let made = CreateMutexW(&rights, 0, wide_name.as_ptr());
                    // made by a program that kept the full rights to itself: waiting for it and letting it go is all
                    // the service does with it
                    if made.is_null() { OpenMutexW(SYNCHRONIZE | MUTEX_MODIFY_STATE, 0, wide_name.as_ptr()) } else { made }
                }
            });
            // SAFETY: plain call, right after the one that failed
            if handle.is_null() { Err(format!("Windows wouldn't open the lock that monitoring programs share ({name}, error {}).", unsafe { GetLastError() })) } else { Ok(Shared(handle)) }
        }

        /// Takes the lock for as long as the result lives, waiting `ms` at most: `Busy` when another program keeps
        /// it longer. A lock whose holder died is taken like a free one.
        pub fn hold(&self, ms: u32) -> Res<Held<'_>> {
            // SAFETY: our own handle
            match unsafe { WaitForSingleObject(self.0, ms) } {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Held(self)),
                WAIT_TIMEOUT => Err(Fail::Busy),
                // SAFETY: plain call, right after the one that failed
                _ => Err(Fail::Other(unsafe { GetLastError() })),
            }
        }
    }

    /// The lock, held: given back when dropped.
    pub struct Held<'a>(&'a Shared);

    impl Drop for Held<'_> {
        fn drop(&mut self) {
            // SAFETY: this thread took it in `hold`
            unsafe { ReleaseMutex(self.0.0) };
        }
    }

    /// A processor's registers through IntelMSR or AMDFamily17. The modules read on whichever processor the calling
    /// thread happens to run on, so the thread is moved to the wanted one first. Made for one pass: when it is
    /// dropped the thread may run where it could before.
    pub struct Msrs<'a> {
        module: &'a Module,
        sizes: Vec<u32>,
        /// The logical processor the thread is tied to now.
        on: Option<usize>,
        /// Where the thread could run before the first move.
        home: Option<GROUP_AFFINITY>,
    }

    impl<'a> Msrs<'a> {
        pub fn new(module: &'a Module) -> Msrs<'a> {
            Msrs { module, sizes: group_sizes(), on: None, home: None }
        }

        /// Ties the thread to logical processor `cpu`, unless it already is, and makes sure it runs there.
        fn pin(&mut self, cpu: usize) -> Res<()> {
            let (group, number) = place(cpu, &self.sizes).ok_or(Fail::Other(ERROR_INVALID_PARAMETER))?;
            // SAFETY: the calling thread's own pseudo-handle; the structs are locals that outlive the calls
            unsafe {
                if self.on != Some(cpu) {
                    self.on = None;
                    let (to, mut was) = (GROUP_AFFINITY { Mask: 1 << number, Group: group, Reserved: [0; 3] }, std::mem::zeroed::<GROUP_AFFINITY>());
                    if SetThreadGroupAffinity(GetCurrentThread(), &to, &mut was) == 0 {
                        return Err(Fail::Other(GetLastError()));
                    }
                    self.home.get_or_insert(was);
                    self.on = Some(cpu);
                }
                let mut at: PROCESSOR_NUMBER = std::mem::zeroed();
                GetCurrentProcessorNumberEx(&mut at);
                if (at.Group, at.Number) != (group, number) {
                    // a register of another core would be worse than none
                    self.on = None;
                    return Err(Fail::Busy);
                }
            }
            Ok(())
        }
    }

    impl Drop for Msrs<'_> {
        fn drop(&mut self) {
            if let Some(home) = self.home {
                // SAFETY: as in `pin`
                unsafe { SetThreadGroupAffinity(GetCurrentThread(), &home, null_mut()) };
            }
        }
    }

    impl Msr for Msrs<'_> {
        fn msr(&mut self, cpu: usize, reg: u32) -> Res<u64> {
            self.pin(cpu)?;
            self.module.value("ioctl_read_msr", &[reg as u64])
        }
    }

    /// AMD's management network through AMDFamily17. The module writes the address to one register and reads the
    /// answer from the next, so each read is made under the lock monitoring programs share for that pair.
    pub struct Smns<'a> {
        pub module: &'a Module,
        pub lock: &'a Shared,
    }

    impl Smn for Smns<'_> {
        fn smn(&mut self, addr: u32) -> Res<u32> {
            let _held = self.lock.hold(10)?;
            Ok(self.module.value("ioctl_read_smn", &[addr as u64])? as u32)
        }
    }

    /// Byte ports through LpcIO, for the sensor chip at 0x2E. The caller holds the `ISA` lock around a whole search
    /// for the chip or a whole pass of reads: a chip register takes an index write and a data read.
    pub struct Lpc<'a>(pub &'a Module);

    impl Ports for Lpc<'_> {
        fn inb(&mut self, port: u16) -> Res<u8> {
            Ok(self.0.value("ioctl_pio_inb", &[port as u64])? as u8)
        }

        fn outb(&mut self, port: u16, value: u8) -> Res<()> {
            self.0.call("ioctl_pio_outb", &[port as u64, value as u64]).map_err(fail)
        }
    }

    impl Unlock for Lpc<'_> {
        fn allow_chip_ports(&mut self) -> Res<()> {
            self.0.call("ioctl_find_bars", &[]).map_err(fail)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_the_name_in_32_bytes_then_each_argument_in_8() {
        // reading register 0x19C: 40 bytes, the name padded with zeros, then 0x19C lowest byte first
        let r = request("ioctl_read_msr", &[0x19C]).unwrap();
        assert_eq!(r.len(), 40);
        assert_eq!(&r[..14], b"ioctl_read_msr");
        assert!(r[14..32].iter().all(|b| *b == 0));
        assert_eq!(r[32..], [0x9C, 0x01, 0, 0, 0, 0, 0, 0]);
        // no arguments: the name alone; two: 16 bytes more, in order
        assert_eq!(request("ioctl_find_bars", &[]).unwrap().len(), 32);
        let r = request("ioctl_pio_outb", &[0x2E, 0x87]).unwrap();
        assert_eq!((r.len(), r[32], r[40]), (48, 0x2E, 0x87));
        assert_eq!(request("ioctl_read_smn", &[0x0005_9800]).unwrap()[32..36], [0x00, 0x98, 0x05, 0x00]);
    }

    #[test]
    fn a_name_the_driver_would_refuse_is_never_sent() {
        let long = format!("ioctl_{}", "x".repeat(25));
        assert_eq!(long.len(), 31);
        assert_eq!(request(&long, &[]).unwrap()[31], 0, "31 characters still leave the zero that ends the name");
        assert_eq!(request(&format!("{long}x"), &[]), None);
        for bad in ["read_msr", "IOCTL_read_msr", "", "ioctl_a\0b", "ioctl_a b", "ioctl_é"] {
            assert_eq!(request(bad, &[1]), None, "{bad:?}");
        }
    }

    #[test]
    fn the_control_codes_are_the_drivers_device_type_and_function_numbers() {
        let code = |function: u32| 41394 << 16 | function << 2;
        assert_eq!((LOAD, EXECUTE, VERSION), (code(0x821), code(0x841), code(0x861)));
    }

    #[test]
    fn the_drivers_version_number_is_a_byte_for_each_part() {
        assert_eq!(version(0x0002_0200), [2, 2, 0]);
        assert_eq!(version(0x0002_0103), [2, 1, 3]);
        assert_eq!(version_answer(Ok(0x0002_0200)), Ok([2, 2, 0]));
    }

    #[test]
    fn an_old_driver_is_told_apart_from_a_missing_one_and_both_name_the_site() {
        assert_eq!(too_old([2, 2, 0]), None);
        assert_eq!(too_old([3, 0, 0]), None);
        let old = too_old([2, 1, 0]).unwrap();
        assert!(old.starts_with("PawnIO 2.1.0 is older than 2.2.0") && old.contains(PAWNIO_SITE), "{old}");
        // PawnIO 2.0 doesn't know the question
        let ancient = version_answer(Err(NOT_IMPLEMENTED)).unwrap_err();
        assert!(ancient.contains("older than 2.2.0") && ancient.contains(PAWNIO_SITE), "{ancient}");
        assert!(version_answer(Err(0xC000_0001)).unwrap_err().contains("0xC0000001"));
        assert!(open_error(2).contains("isn't installed") && open_error(2).contains(PAWNIO_SITE));
        assert_eq!(open_error(5), "Windows wouldn't open PawnIO (error 5).");
        assert_eq!(refused("IntelMSR", 0xC000_00BB), "PawnIO didn't take its IntelMSR module on this PC (status 0xC00000BB).");
    }

    #[test]
    fn a_refused_register_a_missing_one_and_anything_else_stay_apart() {
        assert_eq!(fail(0xC000_0022), Fail::Denied);
        assert_eq!((fail(0xC000_0005), fail(0xC000_0096)), (Fail::Absent, Fail::Absent));
        // AMD's management network behind a host bridge that isn't AMD's: not there, rather than a read to try again
        assert_eq!(fail(0xC000_00BB), Fail::Absent);
        // the module isn't ready, the chip's id reads as nothing, a fault inside the module: kept with their codes
        for other in [0xC000_00A3, 0xC000_0225, 0xC000_0001, 0xC000_000D] {
            assert_eq!(fail(other), Fail::Other(other));
        }
    }

    #[test]
    fn an_answer_is_only_good_after_success_and_at_the_size_asked_for() {
        assert_eq!((answer(0, 8, 8), answer(0, 4, 4), answer(0, 0, 0)), (Ok(()), Ok(()), Ok(())));
        // a failure is the driver's status, also one that claims to have answered in full
        assert_eq!(answer(0xC000_0022u32 as i32, 0, 8), Err(0xC000_0022));
        assert_eq!(answer(0xC000_0005u32 as i32, 8, 8), Err(0xC000_0005));
        assert_eq!(answer(0x8000_0005u32 as i32, 8, 8), Err(0x8000_0005), "a warning isn't an answer either");
        // success with nothing, with half, or with more than was asked for: the buffer holds something else
        for (wrote, want) in [(0, 8), (4, 8), (8, 4), (8, 0)] {
            assert_eq!(answer(0, wrote, want), Err(INFO_LENGTH_MISMATCH), "{wrote} of {want}");
        }
    }

    #[test]
    fn only_this_processors_module_is_picked() {
        assert_eq!(module_for(Vendor::Intel, b"intel", b"amd"), Some(("IntelMSR", &b"intel"[..])));
        assert_eq!(module_for(Vendor::Amd, b"intel", b"amd"), Some(("AMDFamily17", &b"amd"[..])));
        assert_eq!(module_for(Vendor::Other, b"intel", b"amd"), None);
    }

    #[test]
    fn the_shared_locks_are_open_to_every_other_program() {
        // one entry: allow, no flags, every right (GA), no object types, everyone (WD); a rule that named fewer
        // would lock the other monitoring programs out of a lock the service made first
        assert_eq!(LOCK_SDDL, "D:(A;;GA;;;WD)");
        assert_eq!((PCI, ISA), (r"Global\Access_PCI", r"Global\Access_ISABUS.HTP.Method"));
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn the_modules_register_writing_functions_are_named_nowhere_in_cinder() {
        let src = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src"));
        if !src.is_dir() {
            return; // the test program was copied to a PC without the source (the Windows test machine); every build machine has it
        }
        let mut files = Vec::new();
        sources(src, &mut files);
        assert!(files.iter().any(|f| f.ends_with("hw/pawnio.rs")) && files.iter().any(|f| f.ends_with("main.rs")), "{files:?}");
        // (in two halves, so that this file doesn't name it either)
        let writing = ["ioctl_", "write"].concat();
        for file in files {
            assert!(!std::fs::read_to_string(&file).unwrap().contains(&writing), "{}", file.display());
        }
    }

    #[test]
    fn the_modules_are_fetched_by_release_size_and_hash_before_the_build() {
        let script = include_str!("../../packaging/windows/pawnio-modules.ps1");
        for pin in [
            "'https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip'",
            "$size = 83556",
            "$sha256 = '09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d'",
            "$names = 'IntelMSR.bin', 'AMDFamily17.bin', 'LpcIO.bin'",
        ] {
            assert!(script.contains(pin), "{pin}");
        }
        // both checks come before anything is unpacked
        let at = ["$got -ne $size", "$got -ne $sha256", "ExtractToFile"].map(|part| script.find(part).expect(part));
        assert!(at.is_sorted(), "{at:?}");
        // and CI's Windows job runs it before it builds anything
        let fetched_first = |ci: &str| {
            // (git may give the file Windows line endings on Windows, where CI runs this test)
            let ci = ci.replace('\r', "");
            let windows = ci.split("\n  windows:\n").nth(1).unwrap();
            windows.find("pawnio-modules.ps1").unwrap() < windows.find("cargo ").unwrap()
        };
        let ci = include_str!("../../.github/workflows/build.yml");
        assert!(fetched_first(ci) && fetched_first(&ci.replace('\r', "").replace('\n', "\r\n")));
        // the files themselves stay out of the repository
        assert!(include_str!("../../.gitignore").lines().any(|l| l == "assets/pawnio/*.bin"));
    }

    #[test]
    fn a_logical_processor_is_found_in_its_group() {
        assert_eq!(place(0, &[8]), Some((0, 0)));
        assert_eq!(place(7, &[8]), Some((0, 7)));
        assert_eq!(place(8, &[8]), None);
        // two groups of different sizes: number 64 is the first of the second
        assert_eq!((place(63, &[64, 32]), place(64, &[64, 32]), place(95, &[64, 32])), (Some((0, 63)), Some((1, 0)), Some((1, 31))));
        assert_eq!(place(96, &[64, 32]), None);
        assert_eq!(place(0, &[]), None);
    }
}
