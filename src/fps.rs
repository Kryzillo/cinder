//! Frames per second. Linux: src/fps/linux.rs, for game sessions only (MangoHud draws the overlay there).
//!
//! Windows: for the game overlay and game sessions, without putting anything inside the game. Windows records
//! every frame a program presents in its event trace (the way Intel's PresentMon reads them); Cinder listens for
//! those records and counts them for the program in front.
//!
//! Windows only lets administrators and members of its "Performance Log Users" group listen, so a one-time setup
//! (one Windows permission prompt) lets the user's account listen to just the records Cinder reads, and that counts at
//! once. (Up to Beta 0.21.5 it joined the group, which took a new sign-in; those accounts still may.)

use std::sync::atomic::{AtomicBool, AtomicU32};

/// What the overlay shows about the game's frames: a rate, and the last frame times in ms for the graph.
pub struct Frames {
    pub fps: f32,
    pub ms: Vec<f32>,
}

impl Frames {
    pub fn none() -> Self {
        Frames { fps: f32::NAN, ms: Vec::new() }
    }
}

/// The frames in the last second of `stamps` (frame times in ticks, oldest first, `freq` ticks a second) and the
/// last 64 frame times. Nothing if the last frame is over two seconds old: the program stopped drawing (Windows
/// hands the records over about once a second, so the newest is often nearly that old).
pub fn frames(stamps: &[i64], now: i64, freq: i64) -> Frames {
    let Some(&last) = stamps.last() else { return Frames::none() };
    if freq <= 0 || now - last > 2 * freq {
        return Frames::none();
    }
    // counted, not worked out from the gaps: two frames a millisecond apart in an idle window aren't 1000 FPS
    let fps = (stamps.len() - stamps.partition_point(|t| *t <= last - freq)) as f32;
    let tail = &stamps[stamps.len().saturating_sub(65)..];
    Frames { fps, ms: tail.windows(2).map(|w| (w[1] - w[0]) as f32 * 1000.0 / freq as f32).collect() }
}

/// The program drawing the most frames a second out of `programs` (process id, its frame times as its graphics
/// library reported them and as the kernel did, like `frames` takes them), and that rate. `skip` says which ids
/// don't count; it's only asked from the busiest down.
pub fn busiest(programs: &[(u32, Vec<i64>, Vec<i64>)], now: i64, freq: i64, skip: impl Fn(u32) -> bool) -> Option<(u32, f32)> {
    // as in `of`: the library's count where there is one, else the kernel's
    let rate = |api: &[i64], kernel: &[i64]| Some(frames(api, now, freq).fps).filter(|f| f.is_finite()).unwrap_or_else(|| frames(kernel, now, freq).fps);
    let mut rates: Vec<(u32, f32)> = programs.iter().map(|(pid, api, kernel)| (*pid, rate(api, kernel))).filter(|r| r.1.is_finite()).collect();
    rates.sort_by(|a, b| b.1.total_cmp(&a.1));
    rates.into_iter().find(|r| !skip(r.0))
}

/// A Windows account's SID as the elevated setup accepts it: S-1-5-21-… (a local or domain account) or S-1-12-1-…
/// (a Microsoft Entra account), digits and dashes only.
pub fn sid_ok(s: &str) -> bool {
    (s.starts_with("S-1-5-21-") || s.starts_with("S-1-12-1-")) && s.len() < 128 && s[2..].split('-').all(|p| !p.is_empty() && p.len() <= 10 && p.bytes().all(|b| b.is_ascii_digit()))
}

/// The frame counter for the Game overlay page: 0 not running, `RUNNING`, or the Windows error that stopped it
/// (5: this account may not listen yet).
pub static STATE: AtomicU32 = AtomicU32::new(0);
pub const RUNNING: u32 = u32::MAX;
/// Linux: the user hasn't set the counter up (`allow`). 0 there: set up, and it starts with the next session.
pub const NOT_SET_UP: u32 = u32::MAX - 1;
/// Beside the switch that gives the permission, and what it lets happen.
pub const ASKS: &str = "Windows asks for permission once.";
pub const LETS: &str = "Lets programs on this Windows account read when other programs draw frames and how much they send over the network. Uninstalling Cinder takes it back.";
/// Windows' ERROR_ACCESS_DENIED.
pub const DENIED: u32 = 5;
/// How the last try to start the counter went, kept after the counter is stopped again: 0 never tried, else as
/// `STATE`. The Games page reads it to say whether sessions can keep frame rates.
pub static TRIED: AtomicU32 = AtomicU32::new(0);
/// A game session is being watched and wants its frames (set by the session detector): the overlay's thread, which
/// owns the counter, keeps it running for it with the overlay off too.
pub static WANTED: AtomicBool = AtomicBool::new(false);
/// The Games page wants to know whether the counter may run: the overlay's thread tries once.
pub static PROBE: AtomicBool = AtomicBool::new(false);

/// The permission was just given: what was refused before is worth another try (the Network page's list).
#[cfg_attr(not(windows), allow(dead_code))]
pub static ALLOWED: AtomicBool = AtomicBool::new(false);

/// Frame times kept per program: four seconds' worth at 1000 FPS, so a reader that comes with every sample (five
/// seconds apart at the slowest) loses nothing a game really draws.
pub const RING: usize = 4096;
/// A longer wait between two frames is the program not drawing (a loading screen, a minimized game), not a frame.
pub const MAX_FRAME_MS: f32 = 1000.0;

/// The part of `stamps` (oldest first) that is newer than `after`.
pub fn newer(stamps: &[i64], after: i64) -> &[i64] {
    &stamps[stamps.partition_point(|t| *t <= after)..]
}

/// Whether a program's frames are to be read from the kernel's records rather than its graphics library's, by the newest
/// stamp of each: the library has none, or stopped two seconds before the kernel did (a Direct3D start screen, and then
/// a game that draws with Vulkan).
pub fn kernel_leads(api: Option<&i64>, kernel: Option<&i64>, freq: i64) -> bool {
    kernel.is_some_and(|k| api.is_none_or(|a| k - a > 2 * freq))
}

/// The frame times in ms that a program's `new` stamps (ticks, oldest first, `freq` a second) add; `last` is its
/// newest stamp from the look before, so the frame that spans the two looks counts once. Waits over `MAX_FRAME_MS`
/// are left out, and with a full ring the frame across the looks is too: stamps in between were lost.
pub fn intervals(last: Option<i64>, new: &[i64], freq: i64) -> Vec<f32> {
    if freq <= 0 {
        return Vec::new();
    }
    let last = last.filter(|_| new.len() < RING);
    let ms = |a: i64, b: i64| (b - a) as f32 * 1000.0 / freq as f32;
    last.iter().zip(new.first()).map(|(a, b)| ms(*a, *b)).chain(new.windows(2).map(|w| ms(w[0], w[1]))).filter(|ms| *ms > 0.0 && *ms <= MAX_FRAME_MS).collect()
}

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::*;

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::{Frames, RING, busiest, frames, kernel_leads, newer, sid_ok};
    use crate::sys::wide;
    use std::collections::{BTreeMap, VecDeque};
    use std::ptr::{null, null_mut};
    use std::sync::Mutex;
    use windows_sys::Win32::System::Diagnostics::Etw::*;
    use windows_sys::core::GUID;

    // Windows' providers and the event each writes once a frame.
    /// Microsoft-Windows-DXGI, Present start: Direct3D 10, 11 and 12.
    const DXGI: (GUID, u16) = (GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9), 42);
    /// Microsoft-Windows-D3D9, Present start.
    const D3D9: (GUID, u16) = (GUID::from_u128(0x783aca0a_790e_4d7f_8451_aa850511c6b9), 1);
    /// Microsoft-Windows-DxgKrnl, Present: every frame that reaches the graphics kernel, so Vulkan and OpenGL too.
    const KRNL: (GUID, u16) = (GUID::from_u128(0x802ec45a_1e99_4b83_9920_87c98277ba9d), 184);

    /// One program's recent frames, as the graphics library it calls reported them and as the kernel did.
    #[derive(Default)]
    struct Seen {
        api: VecDeque<i64>,
        kernel: VecDeque<i64>,
    }

    static SEEN: Mutex<BTreeMap<u32, Seen>> = Mutex::new(BTreeMap::new());

    /// What a trace listens to: Windows' providers with the records wanted from each, and what takes them in.
    pub struct Source {
        /// The session's name, before the sign-in session's number.
        pub name: &'static str,
        pub events: &'static [(GUID, &'static [u16])],
        /// The size of a buffer in KB and how many there may be, for records that come thousands at a time; 0: Windows'
        /// own choice.
        pub buffers: (u32, u32),
        /// Called by Windows on the trace's thread for every record.
        pub on_event: unsafe extern "system" fn(*mut EVENT_RECORD),
        /// Drops what was taken in, once the trace has ended.
        pub forget: fn(),
    }

    static FRAMES: Source = Source { name: "Cinder FPS", events: &[(DXGI.0, &[DXGI.1]), (D3D9.0, &[D3D9.1]), (KRNL.0, &[KRNL.1])], buffers: (0, 0), on_event, forget };

    fn forget() {
        if let Ok(mut seen) = SEEN.lock() {
            seen.clear();
        }
    }

    unsafe extern "system" fn on_event(rec: *mut EVENT_RECORD) {
        // SAFETY: Windows passes a valid record for the length of the call
        let h = unsafe { &(*rec).EventHeader };
        let is = |p: &(GUID, u16)| p.0.data1 == h.ProviderId.data1 && p.1 == h.EventDescriptor.Id;
        let api = is(&DXGI) || is(&D3D9);
        if !api && !is(&KRNL) {
            return;
        }
        if let Ok(mut seen) = SEEN.lock() {
            let s = seen.entry(h.ProcessId).or_default();
            let q = if api { &mut s.api } else { &mut s.kernel };
            if q.len() == RING {
                q.pop_front();
            }
            q.push_back(h.TimeStamp);
        }
    }

    fn ticks() -> (i64, i64) {
        let (mut now, mut freq) = (0, 0);
        // SAFETY: both fill an integer
        unsafe {
            windows_sys::Win32::System::Performance::QueryPerformanceCounter(&mut now);
            windows_sys::Win32::System::Performance::QueryPerformanceFrequency(&mut freq);
        }
        (now, freq)
    }

    /// The frames of the program with this process id.
    pub fn of(pid: u32) -> Frames {
        let (now, freq) = ticks();
        let Ok(mut seen) = SEEN.lock() else { return Frames::none() };
        // programs that stopped drawing (or closed) ten seconds ago
        seen.retain(|_, s| s.api.back().max(s.kernel.back()).is_some_and(|t| now - *t < freq * 10));
        let Some(s) = seen.get_mut(&pid) else { return Frames::none() };
        // the library's count is the game's own; the kernel's covers Vulkan and OpenGL, which have no such record
        let f = frames(s.api.make_contiguous(), now, freq);
        if f.fps.is_finite() { f } else { frames(s.kernel.make_contiguous(), now, freq) }
    }

    /// How many programs have frames counted, for the live check.
    #[cfg(test)]
    pub fn drawing() -> usize {
        SEEN.lock().unwrap().values().filter(|s| !s.api.is_empty() || !s.kernel.is_empty()).count()
    }

    /// The performance counter's ticks a second, which the frame stamps are in.
    pub fn freq() -> i64 {
        ticks().1
    }

    /// A program's frame stamps newer than `after`, oldest first, for a game session: every frame, where `of` gives
    /// the overlay the last few. Like `of` it forgets programs that stopped drawing ten seconds ago: with the overlay
    /// off this is the only reader, and without it every program that ever drew would be kept.
    pub fn since(pid: u32, after: i64) -> Vec<i64> {
        let (now, freq) = ticks();
        let Ok(mut seen) = SEEN.lock() else { return Vec::new() };
        seen.retain(|_, s| s.api.back().max(s.kernel.back()).is_some_and(|t| now - *t < freq * 10));
        let Some(s) = seen.get_mut(&pid) else { return Vec::new() };
        let q = if kernel_leads(s.api.back(), s.kernel.back(), freq) { &mut s.kernel } else { &mut s.api };
        newer(q.make_contiguous(), after).to_vec()
    }

    /// The rate and file name ("game.exe") of the program drawing the most frames, for the Display page. Read from
    /// the overlay's running trace: this never starts one. Cinder itself and Windows' compositor (dwm.exe, which
    /// draws every frame on screen) don't count, nor does a program whose name Windows won't give.
    /// shortcut: the busiest program anywhere, not the one on a given monitor; match the window's monitor when
    /// testers with two monitors ask for it
    pub fn busiest_program() -> Option<(f32, String)> {
        let (now, freq) = ticks();
        // copied out, so the trace's thread isn't kept waiting while names are looked up
        let programs: Vec<(u32, Vec<i64>, Vec<i64>)> = SEEN.lock().ok()?.iter().map(|(pid, s)| (*pid, s.api.iter().copied().collect(), s.kernel.iter().copied().collect())).collect();
        let name = std::cell::RefCell::new(String::new());
        let skip = |pid: u32| {
            *name.borrow_mut() = program_name(pid).unwrap_or_default();
            pid == std::process::id() || name.borrow().is_empty() || name.borrow().eq_ignore_ascii_case("dwm.exe")
        };
        // the name left in the cell is the found program's: it was the last one asked about
        let (_, fps) = busiest(&programs, now, freq, skip)?;
        Some((fps, name.into_inner()))
    }

    /// A running program's file name.
    pub fn program_name(pid: u32) -> Option<String> {
        use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW};
        let (mut path, mut len) = ([0u16; 1024], 1024);
        // SAFETY: the handle is checked and closed; `len` is the buffer's length going in and the path's coming out
        let ok = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) != 0;
            windows_sys::Win32::Foundation::CloseHandle(process);
            ok
        };
        let path = String::from_utf16_lossy(path.get(..len as usize).filter(|_| ok)?);
        path.rsplit('\\').next().map(String::from).filter(|n| !n.is_empty())
    }

    /// The session's name: one per Windows sign-in session, so two signed-in accounts don't end each other's, and a
    /// Cinder that was killed leaves a name that the next one in the same sign-in finds. After a sign-out nothing finds
    /// it, so the overlay's window ends the session then (src/hud.rs).
    fn session(name: &str) -> Vec<u16> {
        let mut id = 0;
        // SAFETY: fills an integer
        unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(std::process::id(), &mut id) };
        wide(&format!("{name} {id}"))
    }

    /// The ids Cinder's traces go by, which is what an account is let to start. Windows runs one trace to an id at a
    /// time, whoever started it: two for each Cinder (frames, and the Network page's list), for three signed-in accounts.
    const IDS: [GUID; 6] = {
        let mut ids = [GUID::from_u128(0x5b0f6c1e_2f7a_4d0c_9a64_7c1de2b3f010); 6];
        let mut i = 0;
        while i < ids.len() {
            ids[i].data4[7] += i as u8;
            i += 1;
        }
        ids
    };

    /// The session's settings: Windows' struct with the name behind it, as StartTrace and ControlTrace want it.
    fn props(name: &str) -> Vec<u64> {
        let size = size_of::<EVENT_TRACE_PROPERTIES>() + session(name).len() * 2;
        let mut buf = vec![0u64; size.div_ceil(8)];
        // SAFETY: the buffer is zeroed, aligned and larger than the struct
        let p = unsafe { &mut *buf.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
        p.Wnode.BufferSize = size as u32;
        p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        p.Wnode.ClientContext = 1; // times from the performance counter
        p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
        p.LoggerNameOffset = size_of::<EVENT_TRACE_PROPERTIES>() as u32;
        buf
    }

    /// Ends the frame counter's session by name: Windows keeps one alive after its program is gone, so this runs when Cinder opens
    /// and closes and before a start (a Cinder that was killed leaves one behind).
    pub fn stop() {
        stop_named(FRAMES.name);
    }

    /// `stop` for any trace of Cinder's.
    pub fn stop_named(name: &str) {
        // SAFETY: the name and the settings outlive the call
        unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, session(name).as_ptr(), props(name).as_mut_ptr().cast(), EVENT_TRACE_CONTROL_STOP) };
    }

    /// The running trace. Dropping it ends it.
    pub struct Trace {
        session: CONTROLTRACE_HANDLE,
        consumer: PROCESSTRACE_HANDLE,
        thread: Option<std::thread::JoinHandle<()>>,
        source: &'static Source,
    }

    impl Trace {
        /// The frame counter. Err: the Windows error code (5 when this account may not listen).
        pub fn start() -> Result<Trace, u32> {
            Self::listen(&FRAMES)
        }

        pub fn listen(source: &'static Source) -> Result<Trace, u32> {
            let mut name = session(source.name);
            let stop = || stop_named(source.name);
            let props = |id: GUID| {
                let mut p = props(source.name);
                // SAFETY: the buffer starts with the struct
                let s = unsafe { &mut *p.as_mut_ptr().cast::<EVENT_TRACE_PROPERTIES>() };
                s.Wnode.Guid = id;
                (s.BufferSize, s.MaximumBuffers) = source.buffers;
                p
            };
            // SAFETY: every pointer is to a local that outlives its call; the callback is a plain function
            unsafe {
                let mut session = CONTROLTRACE_HANDLE { Value: 0 };
                // one of this name that is left over goes first: then "already exists" can only mean that the id is taken
                stop();
                let mut err = 0;
                for id in IDS {
                    err = StartTraceW(&mut session, name.as_ptr(), props(id).as_mut_ptr().cast());
                    if err != windows_sys::Win32::Foundation::ERROR_ALREADY_EXISTS {
                        break;
                    }
                }
                if err != 0 {
                    return Err(err);
                }
                let mut enabled = 0;
                for (guid, wanted) in source.events {
                    // only these events of each provider: the graphics kernel writes thousands of others a second.
                    // An EVENT_FILTER_EVENT_ID as it lies in memory, which ends in as many ids as it says: FilterIn 1
                    // and Reserved 0 (a byte each), Count, Events
                    let mut ids: Vec<u16> = [1, wanted.len() as u16].iter().chain(*wanted).copied().collect();
                    let mut filter = EVENT_FILTER_DESCRIPTOR { Ptr: ids.as_mut_ptr() as u64, Size: ids.len() as u32 * 2, Type: EVENT_FILTER_TYPE_EVENT_ID };
                    let params = ENABLE_TRACE_PARAMETERS { Version: ENABLE_TRACE_PARAMETERS_VERSION_2, EnableFilterDesc: &mut filter, FilterDescCount: 1, ..Default::default() };
                    err = EnableTraceEx2(session, guid, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_VERBOSE as u8, 0, 0, 0, &params);
                    enabled += (err == 0) as u32;
                }
                if enabled == 0 {
                    stop();
                    return Err(err);
                }
                let mut log = EVENT_TRACE_LOGFILEW { LoggerName: name.as_mut_ptr(), ..Default::default() };
                log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD | PROCESS_TRACE_MODE_RAW_TIMESTAMP;
                log.Anonymous2.EventRecordCallback = Some(source.on_event);
                let consumer = OpenTraceW(&mut log);
                if consumer.Value == u64::MAX {
                    let err = windows_sys::Win32::Foundation::GetLastError();
                    stop();
                    return Err(err.max(1));
                }
                let handle = consumer.Value;
                // ProcessTrace returns when the session ends
                let thread = std::thread::Builder::new().name(source.name.into()).spawn(move || {
                    ProcessTrace(&PROCESSTRACE_HANDLE { Value: handle }, 1, null(), null());
                });
                Ok(Trace { session, consumer, thread: thread.ok(), source })
            }
        }

        /// The session was ended from outside (another tool, or a Cinder that was restarting): start a new one.
        pub fn ended(&self) -> bool {
            self.thread.as_ref().is_none_or(|t| t.is_finished())
        }
    }

    impl Trace {
        /// Whether Windows had to throw records away so far: they came faster than they were taken in.
        pub fn lost(&self) -> bool {
            let mut p = props(self.source.name);
            // SAFETY: the handle is this trace's; the settings outlive the call, which fills in the struct at their start
            unsafe {
                let err = ControlTraceW(self.session, null(), p.as_mut_ptr().cast(), EVENT_TRACE_CONTROL_QUERY);
                let s = &*p.as_ptr().cast::<EVENT_TRACE_PROPERTIES>();
                err == 0 && (s.EventsLost > 0 || s.RealTimeBuffersLost > 0)
            }
        }
    }

    impl Drop for Trace {
        fn drop(&mut self) {
            // SAFETY: the handles are this trace's. Ended by handle, not name: if this one was already ended, a
            // newer session of the same name is left alone
            unsafe {
                ControlTraceW(self.session, null(), props(self.source.name).as_mut_ptr().cast(), EVENT_TRACE_CONTROL_STOP);
                CloseTrace(self.consumer);
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
            (self.source.forget)();
        }
    }

    /// This account's SID, from Windows' own `whoami`.
    pub fn my_sid() -> Option<String> {
        let out = crate::sys::quiet(r"System32\whoami.exe").args(["/user", "/fo", "csv", "/nh"]).output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let sid = text.trim().rsplit(',').next()?.trim_matches('"').to_string();
        sid_ok(&sid).then_some(sid)
    }

    /// The one-time setup: Windows asks for permission, then this account may listen.
    pub fn allow() -> Result<(), String> {
        let sid = my_sid().ok_or("Cinder couldn't read this Windows account's id, so FPS isn't set up.")?;
        crate::nvtask::run_elevated(&format!("--fps-setup {sid}")).map_err(|code| match code {
            windows_sys::Win32::Foundation::ERROR_CANCELLED => "Windows didn't get permission, so FPS isn't set up.".into(),
            c => format!("Windows refused to set up FPS (code {c})."),
        })
    }

    /// The modes `--fps-setup <account SID>` and `--fps-remove <account SID>` (both elevated), and `--fps-undo`, with
    /// which the uninstaller takes back what this account was given, if it was. None for any other start.
    pub fn run_mode(args: &[String]) -> Option<i32> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        Some(match args[..] {
            ["--fps-setup", sid] if sid_ok(sid) => with_sid(sid, give) as i32,
            ["--fps-remove", sid] if sid_ok(sid) => with_sid(sid, take_back) as i32,
            ["--fps-setup" | "--fps-remove", ..] => 10,
            ["--fps-undo"] => match my_sid().filter(|sid| with_sid(sid, |me| given(me) as u32) == 1) {
                Some(sid) => crate::nvtask::run_elevated(&format!("--fps-remove {sid}")).err().unwrap_or(0) as i32,
                None => 0,
            },
            _ => return None,
        })
    }

    /// Runs `what` with the account as Windows holds it, its SID in binary.
    fn with_sid(sid: &str, what: impl FnOnce(&[u8]) -> u32) -> u32 {
        use windows_sys::Win32::Foundation::{GetLastError, LocalFree};
        use windows_sys::Win32::Security::Authorization::ConvertStringSidToSidW;
        use windows_sys::Win32::Security::GetLengthSid;
        let mut p = null_mut();
        // SAFETY: Windows allocates the SID and says its length; it's copied, then freed
        let bytes = unsafe {
            if ConvertStringSidToSidW(wide(sid).as_ptr(), &mut p) == 0 {
                return GetLastError().max(1);
            }
            let bytes = std::slice::from_raw_parts(p.cast::<u8>(), GetLengthSid(p) as usize).to_vec();
            LocalFree(p);
            bytes
        };
        what(&bytes)
    }

    /// What an account needs: on Cinder's own traces to start one, ask how it does and read its records; on each of
    /// Windows' providers only to have it write to such a trace. Nothing on any other provider or trace.
    fn rights() -> impl Iterator<Item = (GUID, u32)> {
        const WMIGUID_QUERY: u32 = 1;
        let providers = FRAMES.events.iter().chain(crate::sys::net::TCPIP.events);
        IDS.into_iter().map(|id| (id, WMIGUID_QUERY | TRACELOG_CREATE_REALTIME | TRACELOG_GUID_ENABLE | TRACELOG_ACCESS_REALTIME)).chain(providers.map(|p| (p.0, TRACELOG_GUID_ENABLE)))
    }

    /// One line of the rules Windows keeps for a provider or a trace: allowed or denied, which rights, and who (a SID).
    type Rule = (bool, u32, Vec<u8>);

    /// The rules for `id`: its own, or the ones Windows has for all that have none. Err: Windows' error code, or 1 for
    /// rules of a kind this doesn't know.
    fn rules(id: &GUID) -> Result<Vec<Rule>, u32> {
        use windows_sys::Win32::Foundation::ERROR_MORE_DATA;
        use windows_sys::Win32::Security::{ACE_HEADER, ACL, GetAce, GetSecurityDescriptorDacl};
        let mut size = 4096u32;
        for _ in 0..3 {
            let mut b = vec![0u64; size as usize / 8 + 1];
            size = b.len() as u32 * 8;
            // SAFETY: the buffer holds `size` bytes; Windows checks the descriptor it fills in before walking it, and
            // each entry says its own length
            unsafe {
                match EventAccessQuery(id, b.as_mut_ptr().cast(), &mut size) {
                    0 => {}
                    ERROR_MORE_DATA | 122 => continue,
                    e => return Err(e),
                }
                let (mut there, mut acl, mut default) = (0, null_mut::<ACL>(), 0);
                if GetSecurityDescriptorDacl(b.as_mut_ptr().cast(), &mut there, &mut acl, &mut default) == 0 || there == 0 || acl.is_null() {
                    return Err(1);
                }
                return (0..(*acl).AceCount as u32)
                    .map(|i| {
                        let mut ace = null_mut();
                        if GetAce(acl, i, &mut ace) == 0 {
                            return Err(1);
                        }
                        let h = &*ace.cast::<ACE_HEADER>();
                        // ACCESS_ALLOWED_ACE and ACCESS_DENIED_ACE: the header, the rights, then the SID
                        let bytes = std::slice::from_raw_parts(ace.cast::<u8>(), h.AceSize as usize);
                        match (h.AceType, bytes.get(4..8), bytes.get(8..)) {
                            (kind @ (0 | 1), Some(mask), Some(sid)) if sid.len() >= 8 => Ok((kind == 0, u32::from_le_bytes([mask[0], mask[1], mask[2], mask[3]]), sid[..(8 + 4 * sid[1] as usize).min(sid.len())].to_vec())),
                            _ => Err(1),
                        }
                    })
                    .collect();
            }
        }
        Err(1)
    }

    /// Whether this account was let in by `give` (and not only through a group), or that can't be told.
    fn given(me: &[u8]) -> bool {
        rights().any(|(id, _)| rules(&id).map_or(true, |r| r.iter().any(|r| r.2 == me)))
    }

    /// Whether `sid`'s account has every right already.
    pub fn is_allowed(sid: &str) -> bool {
        with_sid(sid, |me| rights().all(|(id, rights)| rules(&id).is_ok_and(|r| r.iter().any(|r| r.0 && r.1 & rights == rights && r.2 == me))) as u32) == 1
    }

    /// Elevated: adds this account's rights to Windows' rules, which stay as they are. 0, or Windows' error code.
    fn give(me: &[u8]) -> u32 {
        for (id, rights) in rights() {
            if rules(&id).is_ok_and(|r| r.iter().any(|r| r.0 && r.1 & rights == rights && r.2 == me)) {
                continue;
            }
            // SAFETY: the id and the SID outlive the call
            let err = unsafe { EventAccessControl(&id, EventSecurityAddDACL as u32, me.as_ptr() as _, rights, true) };
            if err != 0 {
                return err;
            }
        }
        0
    }

    /// Elevated: takes this account's rights out again. An id whose rules are then the ones Windows has for all goes back
    /// to those; one that somebody else has rules for (another account's Cinder) keeps the rest.
    fn take_back(me: &[u8]) -> u32 {
        // an id nobody has rules for
        let usual = rules(&GUID::from_u128(0x5b0f6c1e_2f7a_4d0c_9a64_7c1de2b3f0ff));
        let mut failed = 0;
        for (id, _) in rights() {
            let all = match rules(&id) {
                Ok(all) => all,
                Err(e) => {
                    failed = failed.max(e);
                    continue;
                }
            };
            let rest: Vec<&Rule> = all.iter().filter(|r| r.2 != me).collect();
            if rest.len() == all.len() {
                continue;
            }
            // SAFETY: the id and the SIDs outlive the calls
            let err = unsafe {
                if usual.as_ref().is_ok_and(|u| u.iter().eq(rest.iter().copied())) {
                    EventAccessRemove(&id)
                } else {
                    // the first one clears the list
                    rest.iter().enumerate().fold(0, |err, (i, r)| {
                        let how = if i == 0 { EventSecuritySetDACL } else { EventSecurityAddDACL };
                        err.max(EventAccessControl(&id, how as u32, r.2.as_ptr() as _, r.1, r.0))
                    })
                }
            };
            failed = failed.max(err);
        }
        failed
    }

    /// By hand as an administrator, on a PC for tests: gives an account that isn't this one its rights and takes them back.
    #[test]
    #[ignore = "changes Windows' rules for its own records, and puts them back"]
    fn rights_are_given_and_taken_back() {
        let all = || rights().map(|(id, _)| rules(&id).unwrap()).collect::<Vec<_>>();
        let before = all();
        let (a, b) = ("S-1-5-21-1-2-3-1001", "S-1-5-21-1-2-3-1002");
        let run = |sid: &str, f: fn(&[u8]) -> u32| with_sid(sid, f);
        let has = |sid: &str| with_sid(sid, |me| given(me) as u32) == 1;
        assert!(!has(a) && !has(b));
        assert_eq!((run(a, give), run(a, give), run(b, give)), (0, 0, 0));
        assert!(has(a) && has(b));
        assert!(all().iter().zip(&before).all(|(now, was)| now.len() == was.len() + 2 && now.starts_with(was)), "one line for each account, after the ones there were");
        assert_eq!(run(a, take_back), 0);
        assert!(!has(a) && has(b), "the other account's stay");
        assert_eq!(run(b, take_back), 0);
        assert!(!has(b));
        assert_eq!(all(), before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// This PC's frames for some seconds, by hand: `--ignored --nocapture this_pcs_frames`. Names no program. It ends
    /// the frame counter of a Cinder that runs in the same sign-in session.
    #[cfg(windows)]
    #[test]
    #[ignore = "listens to the PC it runs on"]
    fn this_pcs_frames() {
        let t = Trace::start().map_err(|e| format!("code {e}")).unwrap();
        for _ in 0..4 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            println!("{} programs draw; ended {}, records lost {}", win::drawing(), t.ended(), t.lost());
        }
    }

    #[test]
    fn frames_are_counted_over_the_last_second() {
        // 60 frames a second for three seconds, at 1000 ticks a second
        let stamps: Vec<i64> = (0..180).map(|i| i * 1000 / 60).collect();
        let now = *stamps.last().unwrap() + 5;
        let f = frames(&stamps, now, 1000);
        assert!((f.fps - 60.0).abs() < 1.0, "{}", f.fps);
        assert_eq!(f.ms.len(), 64);
        assert!(f.ms.iter().all(|ms| (16.0..=17.0).contains(ms)), "{:?}", f.ms);
        // records arrive up to a second late; a program that stopped drawing over two seconds ago, one frame, and none
        assert!((frames(&stamps, now + 1500, 1000).fps - 60.0).abs() < 1.0);
        assert!(frames(&stamps, now + 2001, 1000).fps.is_nan());
        assert_eq!(frames(&[10], 20, 1000).fps, 1.0);
        // an idle window that draws twice in a millisecond once a second: 2, not 1000
        assert_eq!(frames(&[0, 1, 1000, 1001], 1001, 1000).fps, 2.0);
        assert!(frames(&[], 20, 1000).fps.is_nan() && frames(&[], 20, 1000).ms.is_empty());
        // five frames a second still reads
        assert!((frames(&[0, 200, 400, 600, 800, 1000], 1000, 1000).fps - 5.0).abs() < 0.01);
    }

    #[test]
    fn the_busiest_program_is_the_one_drawing_most() {
        // at 1000 ticks a second: a game at 100 FPS (library and kernel records), a video at 25 (kernel only), a
        // compositor at 125, a program that stopped three seconds ago, and one that never drew
        let at = |fps: i64, until: i64| (0..fps * 2).map(|i| until - 2000 + i * 1000 / fps).collect::<Vec<i64>>();
        let now = 10_000;
        let programs = vec![(10, at(100, now), at(200, now)), (20, vec![], at(25, now)), (30, vec![], at(125, now)), (40, at(250, now - 3000), vec![]), (50, vec![], vec![])];
        let pick = |skip: &[u32]| busiest(&programs, now, 1000, |pid| skip.contains(&pid)).map(|(pid, fps)| (pid, fps.round()));
        assert_eq!(pick(&[]), Some((30, 125.0)));
        // without the compositor it's the game, by its library's count; then the video; then nobody
        assert_eq!(pick(&[30]), Some((10, 100.0)));
        assert_eq!(pick(&[30, 10]), Some((20, 25.0)));
        assert_eq!((pick(&[30, 10, 20]), busiest(&[], now, 1000, |_| false)), (None, None));
        // names are only asked for from the busiest down, stopping at the first that counts
        let asked = std::cell::RefCell::new(Vec::new());
        busiest(&programs, now, 1000, |pid| {
            asked.borrow_mut().push(pid);
            pid == 30
        });
        assert_eq!(*asked.borrow(), [30, 10]);
    }

    #[test]
    fn a_session_gets_every_frame_once() {
        // at 1000 ticks a second: a look that saw stamps up to 40, then one that finds 50, 60 and 75
        let ring = [10, 20, 30, 40, 50, 60, 75];
        assert_eq!(newer(&ring, 40), [50, 60, 75]);
        assert_eq!((newer(&ring, 75), newer(&ring, i64::MIN).len(), newer(&[], 5)), (&[][..], 7, &[][..]));
        // the frame from 40 to 50 spans the two looks and counts once, with the second
        assert_eq!(intervals(Some(40), &[50, 60, 75], 1000), [10.0, 10.0, 15.0]);
        assert_eq!(intervals(None, &[50, 60, 75], 1000), [10.0, 15.0], "a first look has no frame before it");
        assert!(intervals(Some(40), &[], 1000).is_empty() && intervals(Some(40), &[50], 0).is_empty());
        // a loading screen (three seconds without a frame) isn't a three-second frame; nor is a stamp out of order
        assert_eq!(intervals(Some(40), &[3040, 3050, 3045, 4045], 1000), [10.0, 1000.0]);
        // a ring that filled up between the looks lost stamps: the frame across the looks can't be told
        let full: Vec<i64> = (0..RING as i64).map(|i| 100 + i).collect();
        assert_eq!(intervals(Some(99), &full, 1000).len(), RING - 1);
        // the ticks' rate is honored (Windows' counter runs at ten million a second)
        assert_eq!(intervals(Some(0), &[166_667], 10_000_000), [16.6667]);
    }

    #[test]
    fn a_game_that_stops_using_direct3d_is_counted_by_the_kernel() {
        // the newest stamp of each record, at 1000 ticks a second
        assert!(kernel_leads(Some(&5_000), Some(&65_000), 1000), "a Direct3D start screen a minute ago");
        assert!(kernel_leads(None, Some(&65_000), 1000), "Vulkan or OpenGL from the start");
        // a Direct3D game is in both, the kernel a moment later: also while it's paused
        assert!(!kernel_leads(Some(&5_000), Some(&5_003), 1000) && !kernel_leads(Some(&5_000), None, 1000) && !kernel_leads(None, None, 1000));
    }

    #[test]
    fn account_ids_the_setup_accepts() {
        for ok in ["S-1-5-21-1004336348-1177238915-682003330-1001", "S-1-12-1-123-456-789-1011"] {
            assert!(sid_ok(ok), "{ok}");
        }
        for bad in ["", "S-1-5-18", "S-1-5-32-544", "S-1-5-21-", "S-1-5-21-12 --x", "S-1-5-21-1-2-3-\"", "S-1-5-21--5", "S-1-5-21-12345678901"] {
            assert!(!sid_ok(bad), "{bad}");
        }
    }
}
