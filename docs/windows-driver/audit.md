# Hardware access audit and Windows/Linux comparison

Audited: Cinder Beta 0.20.0, `main` at `4f1eee9`, on 2026-12-28, before any change for Beta 0.21.0.

No source file was changed and nothing was built, run or written to hardware. Seven readers each covered one area; a second reader then re-opened the cited code and tried to refute each report. What follows is the corrected version of each report. Kernel and Windows API units were checked from memory, not from a machine: treat them as unconfirmed until a reading is compared on real hardware.

# Part 1: feature comparison

## 1. Feature comparison

Paths: L = src/sys/linux.rs, W = src/sys/windows.rs, T = src/tune.rs, H = src/helper.rs, S = src/sampler.rs. "(mem)" = from memory, not in the repo.

| Feature | Linux today (source) | Windows today (source) | Gap | Closing it needs |
|---|---|---|---|---|
| CPU utilization | `/proc/stat` deltas, unclamped (L:455-482) | PDH `% Idle Time`, sysinfo fallback (W:711, 901) | None material; per-process share uses the wrong CPU count on both (src/procs.rs:104; W:1403) | user mode |
| GPU monitoring | NVML; amdgpu sysfs; Intel hwmon + fdinfo (S:855-869; L:377-430) | NVML; D3DKMT + ADL + PDH; IGCL (W:578-627; src/igcl.rs:242-258) | Windows: AMD/Intel power cap, GPU PCIe link, VBIOS, asleep state. Linux: Intel VRAM | user mode |
| CPU temperatures | hwmon coretemp/k10temp/zenpower: package, Intel per-core, AMD CCD (L:555-590, 815-817) | None, NaN (W:726, 894-897); CPU alert hidden (src/pages/prefs.rs:109) | Whole feature | kernel driver |
| CPU power | powercap `energy_uj`, usually through the root helper; zenpower fallback (L:592-596, 818-841; H:379-391) | None; total power = GPU only (W:981-986) | Whole feature | kernel driver |
| CPU voltage | Intel only, MSR 0x198 through the helper (T:924, 966-969) | None (W:894) | Whole feature; AMD on neither | kernel driver |
| Per-core clocks | `scaling_cur_freq` per thread, mean and max (L:806-814) | PDH performance % × frequency (W:709-711, 902-903) | Average defined differently; possible double scaling under a cap; never run on a real CPU (SUPPORT_MATRIX.md:52) | user mode |
| Thermal throttling history | Intel sysfs counters; AMD APU `gpu_metrics`; AMD desktop "can't tell" (L:842-884, 605-617; src/history.rs:488-545) | Firmware thermal zones only, filed as CPU (W:718, 954; S:893-903) | No CPU thermal status | kernel driver |
| Power/current limit detection | Intel MSR 0x1B1, 0x64F, first CPU, 1 Hz (T:930-942, 1033-1047) | Zone reason "current" only (S:893-903) | Whole feature; AMD on neither | kernel driver |
| Motherboard temperatures | Generic hwmon Sensors rows only, no metric (L:980-1035) | None | Whole feature | kernel driver |
| Case fan monitoring | First `nct67*` chip, `fan1..8_input`, held between reads (L:619-620, 887-895) | None (W:736, 793-794) | Whole feature | kernel driver |
| Fan control | Root helper writes `pwmN`: Fixed/Curve, hand-back (H:202-324; T:1054-1190) | GPU fans only (src/nvtask.rs:410-443; src/sys/adlx.rs:446-470) | Case fans | kernel driver + admin service |
| CPU tuning | Boost, max clock P/E, EPP; boot apply, 10 s guard (T:809-879; H:686-717) | Boost, max clock via power plan, on Apply only (src/powerplan.rs:268-328; src/setup.rs:56-66) | Windows: EPP refused (powerplan.rs:105-107), no start-up apply or guard, Stock "—". Linux: no restore on uninstall (src/setup.rs:247) | user mode |
| CPU power limits | Intel PL1/PL2, powercap `intel-rapl:0`, 5-300 W (T:826-838) | None (powerplan.rs:105-107) | Whole feature; Tau, PL4, AMD PPT on neither | kernel driver |
| GPU tuning | Helper: AMD sysfs + guard; NVIDIA once (T:466-543, 590-592) | ADLX in-app; NVIDIA SYSTEM task (adlx.rs:554-614; nvtask.rs:346-451) | Windows AMD: no re-apply, profile, minimum PWM. Linux: minimum clock, NVIDIA re-apply after sleep. Shared keys change unit (adlx.rs:558) | user mode (NVIDIA writes: admin, exists) |
| Hardware health | UDisks2 SMART, EDAC (src/sys/linux/health.rs:114-297) | IOCTLs, NVMe log, WHEA 47 (src/sys/windows/health.rs:31-160) | Windows: SATA thresholds, uncorrected/per-module errors, DIMM temperatures | admin service only; DIMM temperatures kernel driver |
| Storage monitoring | `/sys/block/*/stat` (L:900, 1409-1435) | PDH + `IOCTL_DISK_PERFORMANCE` (W:910-925) | Windows: no hard-drive byte totals or temperatures | user mode |
| Drive benchmarking | Shared engine (src/bench/engine.rs:1-2) | Same engine; blocks sleep (src/bench.rs:744, 758) | Linux: no sleep inhibit | user mode |
| Game detection | Steam, Heroic, Legendary (src/games.rs:144) | Steam, Epic, GOG, Xbox (src/games.rs:142) | Launcher sets differ | user mode |
| Per-game performance history | Shared sessions, no FPS (src/sessions.rs:194) | ETW FPS after a one-time group grant (src/fps.rs:5-6, 113-117) | Linux: FPS. Windows: no CPU temperature, power or throttle time | Windows: kernel driver. Linux FPS: method not found |
| Stress testing | Shared runner, heat stop, pinning (src/stress.rs:62; src/stress/cpu.rs:213) | No CPU heat stop or pinning (src/pages/stress.rs:227; stress/cpu.rs:216-243) | Windows: heat stop, pinning. Linux: sleep inhibit (stress.rs:682-689) | heat stop kernel driver; rest user mode |
| VRR diagnostics | DRM properties + KWin (src/sys/linux/drm.rs:1-3) | NVAPI, ADLX, registry switch (src/sys/windows/display.rs:29-56) | Windows: Intel driver state blind; NVAPI and ADLX paths never run on real hardware (SUPPORT_MATRIX.md:146-148) | user mode |
| Update | Tarball, new `--install` (src/update.rs:691-700) | Unelevated setup, `/SILENT` (update.rs:753-801) | Neither updates privileged copies (src/setup.rs:329-340; nvtask.rs:73); one asset per family; nothing signed | admin service only |
| Game overlay | MangoHud config (src/overlay.rs:1-3) | Own topmost window (src/hud.rs:204-216) | Windows: exclusive fullscreen; CPU power/temperature rows off (overlay.rs:57-63) | user-mode graphics hook (RELEASE_PLAN.md:135-136); CPU rows kernel driver |

## 2. What genuinely needs kernel access on Windows

The code shows only Linux's sysfs layer unless marked confirmed; the interface beneath is (mem).

- **Core voltage**: MSR 0x198 bits 47:32. Confirmed (T:924, 966-969). Intel only.
- **Limit reasons**: MSR 0x1B1, 0x64F, read-only. Confirmed (T:930-942).
- **CPU temperature**: hwmon coretemp/k10temp (L:555). Beneath: Intel thermal MSRs; AMD PCI config/SMN (mem).
- **CPU power**: powercap `energy_uj` (L:592-596). Beneath: RAPL energy MSRs (mem).
- **Thermal throttle counts**: sysfs `thermal_throttle` (L:842-856). Beneath: thermal-status MSRs (mem).
- **PL1/PL2**: powercap constraints (T:826-838). Beneath: MSR 0x610 plus an MMIO copy Linux ignores (mem).
- **Board temperatures, fan RPM, fan PWM**: nct67xx hwmon (L:619; H:218-260). Beneath: Super I/O I/O ports (mem); the code only acknowledges an ACPI route (S:935-937).
- **DIMM temperatures**: spd5118/jc42 on i2c (L:634, 906). Beneath: SMBus controller (mem).
- EC access, AMD SMU, any MSR write: not found on Linux either.

The plan names PawnIO, a third-party signed driver, not an in-house one (RELEASE_PLAN.md:129-132). The service in front of it must not copy today's SYSTEM-task pattern: an unsigned exe copied from a user-writable install (nvtask.rs:160-191, 274-296) taking requests from a user-writable `tune.json` (T:614-649).

## 3. What does NOT need a driver

- EPP through a power-plan setting (mem); today refused (powerplan.rs:105-107).
- Start-up apply and a guard for the power plan and AMD tune (src/setup.rs:56-66; S:1017-1020).
- Clock average as the mean of per-core clocks (W:902); P/E kinds joined by key, not position (W:898).
- GPU PCIe link (NVMe link code exists, W:1329-1361); NVIDIA fan RPM from D3DKMT (W:577); AMD/Intel power cap.
- Stress-test pinning; sleep inhibit on Linux.
- Per-process CPU count on both systems.
- Admin rights only: SATA SMART thresholds (src/health.rs:851), whole-drive format, FPS grant (exists, never removed: src/fps.rs:359-389).
- Honest labels now: total power = GPU only (W:981-986); a thermal zone filed as the processor (src/history.rs:181).

## 4. Linux reference problems (worst first)

1. **No fan floor or stall detection**; 0 % accepted, tach never read (T:1125-1140; H:222-224). Unsafe.
2. **Fixed rule ignores a missing CPU temperature**; panic needs both unreadable; sleeping GPU = 0 °C (T:1110, 219; H:237-241). Unsafe, pinned by test H:975.
3. **No hardware-side fallback** on a hung helper or kernel (H:719; src/setup.rs:299-300). Unsafe.
4. **CPU_FAN and pump headers not identified** (L:619-620; src/pages/tuning.rs:1099-1105); tach N paired with PWM N by index only (L:620, 716; H:587).
5. **Trust boundary**: user-owned rules plus password-free restart (src/setup.rs:310-314; T:637-641); root helper bytes from a user-owned file, length-checked only (setup.rs:132-137, 344-357). Unsafe.
6. **Power limits are absolute 5-300 W**, PL2 ≥ PL1 only in the UI, re-applied after a crash (T:665, 831, 334; H:493-503). Unsafe.
7. **`status.json` is world-readable** with CPU power and voltages (H:73-76, 138-146; setup.rs:300).
8. **RAPL handling**: `intel-rapl:0` only, constraints by index, no MMIO zone, enable/clamp bits unchecked (T:741-744, 771-773, 826-843); energy zone choice not deterministic (L:594; H:380).
9. **MSR reads never run on real hardware** (SUPPORT_MATRIX.md:27, 140); fixed model lists, first-CPU reasons, instantaneous bits (T:930-948, 1023-1047).
10. **Fan robustness**: a failing pwm write leaves manual mode (H:259-272); hwmon path never re-resolved (H:584-590, uncertain); stale `fan-modes` across boots (H:592-597, 300-318); every Apply hands back and retakes (src/app.rs:498-501).
11. **"Stock" is a late per-boot snapshot**, and unset controls are forced back to it (H:347-366; T:793, 812-813, 829-830, 868).
12. **False power readings**: spike after s2idle (L:795, 822-828; H:386-390); frozen helper value shown as live (H:624-630); zenpower mixed into the RAPL series (L:839-841).
13. **Multi-socket/node** temperature and power cover one chip or zone (L:555, 579, 590, 593-594); AMD limit guessed 95/100 °C (L:580-589, 1737-1752); Tctl taken with no offset (L:578-579, uncertain).
14. **Throttle counters**: count likely double-counted (L:845-849, uncertain); time from cpu0 only (L:850); hold-open tied to `temp_crit − 3` (src/sys/linux/throttle.rs:81-93, uncertain).
15. **Mislabels**: "hottest core" includes package and CCD (L:816-817); fan RPM held, stored as current (L:887-895); clock mixes measured and requested (L:806, uncertain); total power has several meanings (L:956-974); ms labelled as a count (src/diag.rs:310); hardcoded "about a minute" and 1.52× (src/pages/cputune.rs:497, 106-117).
16. **Fan scope**: first `nct67*` chip only (L:619; T:658-660); fixed 90 °C panic on AMD edge temperature (T:1085, 199); falling curves accepted (T:1139).
17. **Lifecycle**: NVIDIA tune not re-applied after sleep (T:590-592); CPU and GPU stay tuned after stop and uninstall (H:726-728; setup.rs:247).

## 5. Abstraction layer

1. Typed capability table on `Info`: reading → `health::Gap` {Unsupported, Restricted, Failed} (src/health.rs:39-60), filled where each `Sampler::new` pushes `missing` text (L:653-669; W:726-737).
2. `seen: [bool; m::N]` on `Shared`, set in `push` like `fan_turned` (S:679-681): NaN with `seen` = no reading this pass; without = look up the gap.
3. Pages look that up instead of `cfg!(windows)` literals and `NO_DRIVER` (src/pages/cputune.rs:24, 174, 189, 436, 761; src/pages/stress.rs:156) and `starts_with("NVIDIA")` (src/pages/tuning.rs:477).
4. Service readings enter inside Windows `sample` through the existing ignored `_helper_cpu_w` slot (W:880), not `merge_helper`, which runs after the Sensors snapshot (W:987-988; S:1030-1031).
5. Service status merges via `nvtask::merge`, not `helper_status()` (S:1022-1025), and must publish every second (S:1172).
6. Set `ctl.rediscover` when the service appears (src/app.rs:649); `Info` is fixed in `new` (W:766, 793).
7. Board temperatures need a second Sensors list (W:993-1009): the metric array is full and everything from `FAN1` is assumed a fan (S:66-68).
8. Keep zone throttling apart from service reasons (cputune.rs:381-386); set `Core` fields to NaN explicitly (S:78-87).

## 6. Unknowns

- Every (mem) item: the interfaces beneath hwmon/powercap, PERFEPP, PDH counter semantics, nct6775 read-back.
- What PawnIO exposes (MSR, SMN, port I/O, SMBus) and its access control: not in the repo.
- ADL PMLOG indices 52-57 and 73 (W:388-390); `gpu_metrics` v3.0 offsets.
- Windows processor tuning and the NVIDIA task on real hardware (TESTING.md:205; SUPPORT_MATRIX.md:48).
- No recorded Windows test machine with an Intel CPU or a known Super I/O chip (SUPPORT_MATRIX.md:14, 33).
- AMD has no Linux reference for voltage, limit reasons, power limits or desktop throttling.
- Whether a thermal-zone temperature counter gives a user-mode board temperature (mem).
- Driver signing, WDK in CI: not found.

Skipped: I re-read only W:700-990, RELEASE_PLAN.md:120-144, prefs.rs:96-111, games.rs:136-148, sessions.rs:184-199 and overlay.rs:50-63; every other citation is carried from the verified reports, and AUDIT.md/BUGS.md were not compared beyond the fan area. Risk: the kernel-interface column in section 2 is mostly from memory, so confirm it on real hardware before it becomes the driver's specification.

# Part 2: area reports

## Linux: processor readings


### Sampling and transport
- App sampler thread: one pass per `interval_ms`, clamped 250–5000 ms, default 1000; the period is max(interval, pass time) (src/sampler.rs:1204-1208, src/settings.rs:279).
- "Unavailable": `f32::NAN` in `Sample::v` (src/sampler.rs:131-132); `None` for throttle count and ms (src/sampler.rs:158, 171); `Throttle.can == 0` means "cannot tell" (src/sampler.rs:109-117); `cpu_locked` (src/sys/linux.rs:835); `core_mv` 0 means no answer (src/tune.rs:1013).
- Root helper: sleeps 1 s between passes (src/helper.rs:35, 618) and rewrites `/run/cinder/status.json` each pass (src/helper.rs:138-150, 720) with plain `fs::write` + rename (src/helper.rs:73-76) in a 0755 directory (src/setup.rs:300), so any local user can read it. The app reads it each pass (src/sampler.rs:1022, 1194-1196) and ignores it when `at` (whole wall-clock seconds, src/tune.rs:43-45) is more than 3 s off (src/sampler.rs:1172, 1178).
- CPU chip: the first hwmon in numeric order named `coretemp`/`k10temp`/`zenpower` (src/sys/linux.rs:51-55, 555). The app has no acpitz or Super I/O fallback; no chip gives NaN plus a "missing" note (src/sys/linux.rs:663-669). The helper's fan-curve source uses the same chip but falls back to its `temp1_input` (src/tune.rs:1182-1189).
- `CINDER_FAKE_ROOT` redirects only linux.rs reads; tune.rs and the helper read the real /sys (src/sys/linux.rs:1-3).

### Temperatures (plain user; hwmon millidegrees / 1000, matches the ABI)
- Package (`CPU_TEMP`): first exact label among `Package id 0`, `Tdie`, `Tctl` on that one chip (src/sys/linux.rs:579; src/tune.rs:118-124), read every pass (src/sys/linux.rs:815). Cinder does no offset arithmetic: it relies on the driver exposing Tdie when Tctl carries an offset.
- Per-core: label `Core {core_id}` from `topology/core_id`; with several coretemp chips, the one whose device path ends `coretemp.{physical_package_id}` (src/sys/linux.rs:565-577). SMT siblings share it. AMD: NaN.
- AMD CCD: `Tccd1..12` on the same chip (src/sys/linux.rs:590), only folded into `CPU_HOT`; per CCD only as generic Sensors rows.
- `CPU_HOT`: NaN-skipping max of package, core and CCD temps (src/sys/linux.rs:816-817), labelled "CPU hottest core" (src/pages/overview.rs:592; src/sampler.rs:70).
- Limit: the package sensor's `_crit` if 60–125 °C; else, if any k10temp/zenpower chip exists, 95 °C, or 100 °C when the model string looks mobile, flagged as an estimate; else NaN (src/sys/linux.rs:584-589, 1737-1752). No package sensor: NaN.

### Power
- Zone: a `/sys/class/powercap` entry whose `name` starts `package` and that has `energy_uj`, lowest name (src/sys/linux.rs:592-595). It is matched by name, not driver; on Zen the same intel-rapl zone carries AMD's counter (mem), which is why zenpower is the fallback "for Ryzens without a readable energy counter" (src/sys/linux.rs:504).
- App: W = ΔµJ / 1e6 / Δt; a decrease adds `max_energy_range_uj` (parsed through f32, src/sys/linux.rs:46-48, 596); Δt is from the monotonic `Instant` at the top of `sample()`; kept only if Δt > 0.05 s and 0 ≤ W < 1000 (src/sys/linux.rs:795, 818-831). Units match the powercap ABI.
- Helper: used only when the app's own read fails (setup runs `chmod 0400` on every zone, src/setup.rs:185). Same formula, f64 range, no `energy_uj` existence check, stamped after the read, rounded to 0.1 W, always a ~1 s window (src/helper.rs:379-391, 624-630).
- Neither: `cpu_locked` unless zenpower exists (src/sys/linux.rs:833-836). Whenever `CPU_W` is NaN: zenpower `SVI2_P_Core` + `SVI2_P_SoC`, µW / 1e6 (src/sys/linux.rs:591, 839-841).
- `TOTAL_W` = CPU + discrete GPU, plus "Rest of system" on battery; on an APU with no CPU figure, amdgpu's power is shown as "Processor" (src/sys/linux.rs:956-973).
- Per-core power, `amd_energy`, direct MSR RAPL: not found.

### Voltage
- Intel only, helper: `/dev/cpu/N/msr` 0x198 bits 47:32 × 1000 / 8192 mV (truncating), kept if 200–2000 (src/tune.rs:924, 966-969, 995-1001); family-6 allow-lists (src/tune.rs:942-948, 980-991). Every CPU online at helper start, each second, which wakes idle cores (src/helper.rs:616-617, 631-633).
- UI: `core_mv[]` into `Core.mv` by CPU index (src/sampler.rs:1185-1190); the app itself sets NaN (src/sys/linux.rs:804). Needs `msr`, which setup loads on Intel (src/setup.rs:171-174).
- AMD: not found beyond generic `in*` rows (src/sys/linux.rs:981).

### Frequency
- `cpufreq/scaling_cur_freq` kHz / 1000 per thread (src/sys/linux.rs:806); `CPU_MHZ` is the unweighted mean, `CPU_MHZ_MAX` the max (src/sys/linux.rs:810-814). On x86 the file is aperf/mperf-derived for recently busy CPUs and the last request otherwise (mem). Requested-versus-effective split and `cpuinfo_cur_freq`: not found.
- Top clock: max `cpuinfo_max_freq` at discovery (src/sys/linux.rs:680), raised by helper-recorded stock tops (src/sampler.rs:652-655).

### Utilization
- `/proc/stat`, first 8 fields; idle = idle + iowait; usage = 100 × (1 − Δidle/Δtotal), Δidle floored at 0, NaN unless total grew, not clamped (src/sys/linux.rs:455-482). Offline CPUs and the first pass read NaN. The math is correct.

### Core kinds and boost
- P/E: `/sys/devices/cpu_core/cpus`, `cpu_atom/cpus`, else 0 (src/sys/linux.rs:562-563). AMD CCD or preferred-core identification in monitoring: not found; `amd_pstate_prefcore_ranking` is read only by the stress test (src/stress/cpu.rs:213).
- Boost: `intel_pstate/no_turbo` inverted, else `cpufreq/boost`, else None (src/tune.rs:747-750, 774); read every 60th pass, every 5th on the tuning page (src/sampler.rs:1057-1060).

### Throttling
- Intel thermal, plain user, enabled if cpu0 has the files (src/sys/linux.rs:602). count = sum of all CPUs' `core_throttle_count` (every 10th pass) + cpu0 `package_throttle_count`; ms = cpu0 package total, else cpu0 core total (src/sys/linux.rs:842-856). `CpuHeat::step`: throttling if count or ms grew; held open while package ≥ limit − 3 with no end seen; the first read and backwards counters are baselines (src/sys/linux/throttle.rs:81-93).
- Intel reasons, helper, first online CPU, instantaneous bits once a second: 0x1B1 bits 0/2/4 thermal, 10 power; 0x64F bits 0/1/5/6 thermal, 7/8 current, 10/11 power; sticky log bits ignored (src/tune.rs:930-942, 1033-1047). Merged at src/sampler.rs:1179-1184. Bit meanings match Intel's manual (mem).
- AMD APU: amdgpu `gpu_metrics` (v2.2–2.4 u64 at byte 120, matches the kernel struct (mem); v3.0 residency at 228, unverified) through `amd_cpu_why` (src/sys/linux/throttle.rs:24-58; src/sys/linux.rs:874-884; src/sampler.rs:825-827).
- AMD desktop and VMs: `can == 0`, note only (src/sys/linux.rs:605-617).
- History: from `cpu_thr` only; an event needs 3 s of accumulated on-time (each sample adds min(Δt, 2 s), off-time decays at half rate); 15 s / 60 s hold; 400 / 200 kept; the clock recorded is `CPU_MHZ` (src/history.rs:20-30, 181, 488-545). Throttled ms = Δ`cpu_throttle_ms`, CPU thermal track only (src/history.rs:496-498, 537).
- `src/health.rs`, `src/sys/linux/health.rs`: no CPU code found.

### Not checked
The v3.0 `gpu_metrics` offsets; UI pages were only spot-read; AUDIT.md and BUGS.md were not compared. Every (mem) item needs confirming on real hardware before it becomes the Windows driver's reference.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | minor | A counter reset is told from a wrap only by the 0–1000 W window; the helper has no minimum-interval guard. | src/sys/linux.rs:822-828; src/helper.rs:386-391 | Rare one-sample errors and a hard 1 kW ceiling. |
| confirmed | minor | In the app max_energy_range_uj passes through num(), which returns f32. | src/sys/linux.rs:46-48, 596 | About 2.6e11 µJ rounds to a 16384 µJ grid, so a wrap sample is off by up to about 8 mJ; the helper parses f64 directly. |
| confirmed | minor | The app's Δt comes from the Instant at the top of sample(), but energy_uj is read after /proc/stat and every per-thread cpufreq and temperature file. | src/sys/linux.rs:795, 798-819, 823 | Pass-to-pass variation in read time goes into the watts figure, worst at 250 ms on many-core machines. |
| confirmed | minor | Topology, core kinds and core-temperature paths are resolved once when the sampler is built. | src/sys/linux.rs:561-577 | A CPU offline at start has no core_id and gets no core temperature until rediscovery. |
| confirmed | mislabel | CPU_HOT is labelled "CPU hottest core" / cpu_hottest_core_c but is seeded with the package temperature and includes AMD CCD sensors. | src/sys/linux.rs:816-817; src/pages/overview.rs:592; src/sampler.rs:70 | On AMD it is never a core reading; on an APU with no Tccd it equals CPU_TEMP exactly. A Windows equivalent must match this definition, not a true per-core maximum. |
| confirmed | mislabel | The AMD throttle limit is assumed (95 °C desktop, 100 °C mobile) from a string match that misses suffixes such as HX3D and three-digit mobile names; desktop X3D parts and older Threadrippers limit lower. | src/sys/linux.rs:580-589, 1737-1752 | It drives the "at limit" note (src/pages/overview.rs:84) and the stress-test heat limit (src/stress.rs:62). |
| confirmed | mislabel | The zenpower SVI2 fallback fills CPU_W on any pass where it is NaN, including the first pass and rejected RAPL samples on a PC that also has RAPL. | src/sys/linux.rs:839-841 | One series mixes regulator telemetry with the package energy counter. |
| confirmed | robustness | Multi-socket Intel: the package temperature is missing if the lowest-numbered coretemp hwmon is not socket 0, because the label must be exactly "Package id 0". | src/sys/linux.rs:555, 579; helper: src/tune.rs:1183-1189 | CPU_TEMP, the alert and cpu_limit become NaN, and the helper's fan curve would follow the other socket's temp1_input. |
| confirmed | robustness | A CPU chip without matching labels gives no CPU temperature and no "missing" note; the helper falls back to temp1_input where the app does not. | src/sys/linux.rs:579, 663-669; src/tune.rs:1188-1189 | The app shows nothing and explains nothing while the helper's fan curve follows a temperature. |
| confirmed | robustness | Two powercap zones can both be named "package-0" (intel-rapl:0 and intel-rapl-mmio:0); min_by_key returns whichever read_dir lists first, and the app, helper and tune.rs can choose differently. | src/sys/linux.rs:594; src/helper.rs:380; src/tune.rs:741-744 | The zone choice is not deterministic, and power-limit code reads a hard-coded zone. |
| confirmed | robustness | The helper assigns cpu_w only when the energy read succeeds, so a read that starts failing leaves the last value in status.json while 'at' keeps updating. | src/helper.rs:624-630, 720; src/sampler.rs:1172 | The app would show a frozen CPU power as live. |
| confirmed | robustness | MSR readings have fixed scope: reasons from the first online CPU only, CPU list frozen at helper start, hard-coded model lists, truncating mV conversion. | src/tune.rs:942-948, 967, 1023-1047; src/helper.rs:616-617 | Other sockets' reasons are missed, later-onlined CPUs get no voltage, newer Intel models lose voltage and 0x64F reasons. |
| confirmed | wrong-reading | Multi-socket or multi-node AMD: only the first k10temp/zenpower chip is read for Tdie/Tctl and Tccd*. | src/sys/linux.rs:555, 590, 816-817 | CPU_HOT and the stress-test heat limit cover one socket or node only. |
| confirmed | wrong-reading | CPU power is one package zone only, so a multi-socket PC under-reads CPU_W and TOTAL_W. | src/sys/linux.rs:593-594; src/helper.rs:378-380 | The figure is still labelled CPU and total power. |
| confirmed | wrong-reading | Throttled time uses cpu0 only: its package total, or else cpu0's own core total. | src/sys/linux.rs:850 | Without package counters, throttling on other cores is counted but never timed, so throttled_ms under-reads. |
| new | doc-mismatch | The docs say core voltage is the first processor's only, but the code reads it for every online CPU. | SUPPORT_MATRIX.md:278-280; src/tune.rs:1024-1028 | The document is stricter than the code; only the limit reasons are first-CPU only. |
| new | minor | The helper's CPU power is always a ~1 s window, whatever the app's interval. | src/helper.rs:35, 624-630; src/sampler.rs:1172, 1207 | At 250 ms the app repeats one value four times; at 5 s it plots a 1 s snapshot rather than the interval's average. Root-only counters are the normal case, so this is the usual path. |
| new | minor | Per-thread usage is quantised by /proc/stat ticks and is not clamped to 0–100. | src/sys/linux.rs:477-481 | At the 250 ms interval a thread has about 25 ticks per pass, so usage moves in roughly 4 % steps; this matters when comparing with a Windows counter. |
| uncertain | mislabel | The thermal throttle count is the sum of core_throttle_count over every logical CPU plus cpu0's package_throttle_count. | src/sys/linux.rs:845-849; shown at src/pages/system.rs:106 | Likely counts SMT siblings twice and one event at both levels, so "Thermal throttle events" overstates; core counts refresh only every 10th pass. |
| uncertain | mislabel | Per-core clock is scaling_cur_freq only, with no requested-versus-effective distinction, and the average includes idle threads unweighted. | src/sys/linux.rs:806, 810-814; src/pages/cputune.rs:92-98; src/history.rs:181 | A Windows driver measuring aperf/mperf must match what this file reports. |
| new | mislabel | The diagnostics report prints throttled time under the label "CPU thermal throttle count". | src/diag.rs:310 | A support report shows milliseconds labelled as a count. |
| uncertain | robustness | An Intel thermal episode is held open only while package temperature is at or above temp_crit − 3 °C. | src/sys/linux.rs:851; src/sys/linux/throttle.rs:81-93; src/history.rs:21, 518 | With a TCC offset the processor throttles below TjMax, so the hold never applies and short episodes may not reach the history's 3 s. |
| new | robustness | Intel limit reasons are instantaneous status bits sampled once a second on one CPU; the sticky log bits are deliberately ignored. | src/tune.rs:930-938, 1035-1047; src/helper.rs:633 | Power or thermal limiting that comes and goes between samples is missed, and the history needs 3 s of accumulated hits, so intermittent PL1/PL2 limiting under-reports. |
| new | robustness | Per-socket core temperatures match the coretemp device suffix against physical_package_id. | src/sys/linux.rs:565-575 | From memory the coretemp platform device id is the logical die id, which differs from physical_package_id on multi-die packages or non-contiguous package ids; those cores would read NaN or another die's sensor. |
| new | unsafe | status.json is world-readable and carries CPU power and per-core voltages that the kernel restricts to root. | src/helper.rs:73-76, 138-146; src/setup.rs:185, 300 | The helper republishes to every local user what the 0400 energy_uj mode withholds as a power side channel. Resolution is coarse (1 s, 0.1 W), so the practical leak is small, but a Windows driver's interface should decide this deliberately. |
| uncertain | wrong-reading | When only Tctl exists it is taken as the CPU temperature with no offset handling in Cinder. | src/sys/linux.rs:578-579 | A Tctl offset unknown to the driver would be shown as package temperature. |
| new | wrong-reading | After resume from s2idle, the energy used while asleep is divided by about one sampling interval, in both the app and the helper. | src/sys/linux.rs:795, 822-828; src/helper.rs:386-390, 627-628 | Any sleep that used under about 1 kJ (at a 1 s interval) passes the 0–1000 W check and appears as a false CPU power spike, which also sets the recorded maximum. |

### Left out by the first read

- AMD processors get package power through the same powercap zone as Intel (from memory); the report presented RAPL as Intel-only and zenpower as if it were the AMD path (src/sys/linux.rs:504, 594).
- TOTAL_W composition was not described: CPU plus discrete GPU, integrated graphics not added twice, 'Rest of system' from the battery, and an APU's amdgpu power shown as 'Processor' when CPU_W is missing (src/sys/linux.rs:956-973).
- status.json is world-readable (plain fs::write in a 0755 runtime directory), and setup makes every zone's energy_uj root-only (src/helper.rs:73-76; src/setup.rs:185, 300).
- Reading MSR 0x198 on every core each second wakes idle cores, a documented side effect on idle power (src/helper.rs:631-632; SUPPORT_MATRIX.md:277-278).
- CINDER_FAKE_ROOT redirects only linux.rs; boost, power limits and the helper always read the real /sys, so simulations do not cover them (src/sys/linux.rs:1-3; src/sampler.rs:1060).
- Sampler::carry keeps prev_stat, prev_energy (same zone only) and the open throttle episode across a hardware rediscovery, but not core_throttles (src/sys/linux.rs:770-783).
- The history records CPU_MHZ, the all-thread mean, as the processor's clock for an event, and throttled_ms only on the CPU thermal track (src/history.rs:181, 537).
- The other representations of 'unavailable' beyond NaN: None, can == 0, cpu_locked, core_mv 0.
- The helper's zone selection differs from the app's (no energy_uj existence check) (src/helper.rs:380).
- The generic Sensors page scaling for every hwmon kind (temp, in, curr, power, energy, freq, humidity) was not checked by the report; it matches the hwmon ABI from memory (src/sys/linux.rs:981).
- Other consumers of these readings: the temperature alert uses CPU_TEMP (src/sampler.rs:708), sessions and the stress test use cpu_throttle_ms and cpu_limit_c (src/sessions.rs:396; src/stress.rs:62, 526).
- Not checked by either reader: the gpu_metrics v3.0 offsets against the kernel header, whether amd-pstate kernels always provide cpufreq/boost, and the older AUDIT.md and BUGS.md.

## Linux: motherboard sensors, fan speeds and fan control

### Discovery (Linux)
- hwmon chips come from `/sys/class/hwmon` in numeric order (src/sys/linux.rs:51-55, src/tune.rs:96-100).
- The fan controller is the **first** chip whose `name` starts with `nct67` (app: linux.rs:619; helper: tune.rs:658-660). it87, nct6683/nct6687, EC and WMI drivers get no fan charting or control. nct6106/nct6116 (same kernel driver, from memory) are missed too.
- Headers are the `fan1..8_input` files that exist (linux.rs:620). A header is controllable if `pwmN` exists (linux.rs:716). Tach N is assumed to belong to PWM N; nothing checks it.
- Setup runs `modprobe nct6775 ... || true` and persists it only if an `nct67*` chip appears (src/setup.rs:163-169). A failed load is silent.
- ACPI-WMI or EC code, pump or CPU_FAN detection, `_fault`/`_alarm`, `pwmN_mode`: **not found**. Cinder only spaces its reads because the kernel driver may reach the chip through ACPI (src/sampler.rs:935-937, linux.rs:790-792).
- Hardware is re-enumerated only after Setup, a drive change or a GPU pick (src/app.rs:649, src/procio.rs:64, src/pages/prefs.rs:266).

### Motherboard, VRM and chipset temperatures
- No dedicated metric (sampler.rs:41-68). They appear only in the generic Sensors list: every `*_input`/`*_average` of temp, fan, in, curr, power, energy, freq, humidity, divided by 1000/1/1000/1000/1e6/1e6/1e6/1000 (linux.rs:980-1035). This matches the hwmon ABI (from memory).
- Labels come from `*_label` through `pretty`: "System · SYSTIN", "CPU socket · CPUTIN", "Chipset · PCH_CHIP_TEMP" (linux.rs:1079-1099). Unlabelled inputs become "Temperature N", "Fan N" (linux.rs:1102-1114). `nct67*`/`it87*` chips are titled "Motherboard (name)" (linux.rs:998). VRM mapping: **not found**.
- The list is built at start and on rediscover (sampler.rs:984, 1004). Values refresh every 2nd pass with the Sensors page or overlay open, else every 30 passes (60 hidden) (sampler.rs:949-951, 1062).
- A temperature whose session max <= 0 or min >= 127 shows "Not connected" (src/pages/sensors.rs:129).

### Fan RPM
- Case fans: `fanN_input` goes into `m::FAN1+n-1`. The last value is **held** between reads (linux.rs:887-895).
- Read every pass on Tuning and 1 in 5 on other pages. Hidden: 1 in 60, or 1 in 10 during a recording, stress test or benchmark. Also at once when the window returns or hardware is re-found (sampler.rs:938-945, 1028-1029). A pass is 250-5000 ms, default 1000 (sampler.rs:1207, src/settings.rs:279).
- GPU fan: `fan1_input`; % = `pwm1/pwm1_max`, falling back to 255 (linux.rs:436-439). NVIDIA gives % only (src/nvml.rs:196-198, sampler.rs:862).
- Unreadable gives NaN, shown as "—" (linux.rs:46-48, src/widgets.rs:13-16). A header at 0 RPM is listed only if it has turned since the app started or the helper drives it (src/pages/mod.rs:79-83, sampler.rs:679-681).
- Names: "Fan n" with "Header n", or the user's (src/settings.rs:309-311, src/pages/tuning.rs:1082). The app never reads `pwmN` or `pwmN_enable`. The % beside a case fan is the helper's commanded duty (tuning.rs:1078, 1085).

### Fan control
- **Writer**: only the root helper (src/helper.rs:218, 260, 280). The app saves `tune.json` and runs `systemctl restart cinder.service` (tuning.rs:1447-1452, app.rs:498-501, setup.rs:441-442), password-free for the desktop user (setup.rs:310-314). The helper reads the file at start (helper.rs:474) and checks only owner and write bits (tune.rs:637-641). So every Apply hands all headers back and retakes them (helper.rs:726, 259).
- **Take-over**: read `pwmN_enable`, save it in `/var/lib/cinder/fan-modes` (temp file + rename), write `1` (helper.rs:202-219, 73-76). A pre-existing `1` is saved as `0` (212-214). An unreadable mode with no record is refused (207-209).
- **Scale**: `(pct*255+50)/100`, 0-255 hard-coded (helper.rs:222-224).
- **Rules**: `Fixed(pct)` or `Curve(Cpu|Gpu|Both, 2-8 [°C,%])` (tune.rs:1054-1077). Helper validation: header 1-9 (the app handles 1-8: linux.rs:620), whole pct 0-100, temps 20-100 strictly rising; speeds may fall (tune.rs:1125-1140, 1161). Invalid rules are dropped and reported (tune.rs:1165).
- **Interpolation**: linear, flat ends, rounded. Both = the larger of the two results (tune.rs:1090-1115).
- **Sources**: CPU = first coretemp/k10temp/zenpower chip, Package id 0/Tdie/Tctl else `temp1`, resolved once (tune.rs:1182-1190, helper.rs:603). GPU = hottest card: amdgpu `temp1` (edge), Intel pkg, NVIDIA via NVML. Asleep = 0 °C. APUs are skipped beside a running card. A vanished card reads NaN (tune.rs:187-225, helper.rs:638-645).
- **Timing**: 1 s sleep per tick (helper.rs:35, 618). Up at once, down at most 3 points per tick, no easing after a (re)take-over (tune.rs:1087, helper.rs:244-247). No temperature hysteresis. Writes only on change (helper.rs:256).
- **Failsafe**: 100% if CPU >= 90, GPU >= 90 or **both** unreadable (helper.rs:239-241, tune.rs:1085). A curve with an unreadable source goes to 100% (tune.rs:1108). Fixed ignores one missing sensor (tune.rs:1110).
- **Floor, stall detection, tach feedback**: **not found**.
- **Sleep**: no hook. Every 10 ticks `still_ours` wants enable `1` with pwm within ±3, or enable `0` with a target >= 97%. Otherwise it retakes the header, silently (helper.rs:229-235, 252-254, 650).
- **Restore**: SIGTERM/SIGINT runs `give_back_fans` (helper.rs:726). Crash, kill or watchdog (`WatchdogSec=10`, `Restart=on-failure`) runs `ExecStopPost ... release-fans` (setup.rs:299-300, helper.rs:51). The saved mode goes to recorded headers that read 0 or 1; on failure `0` is written and the record kept (helper.rs:300-324). A still-stuck header is only reported at the next start (helper.rs:326-339, 595-597). A kernel hang leaves manual mode at the last duty.
- **GPU fans**: AMD through firmware `gpu_od/fan_ctrl`, range-checked and non-falling (tune.rs:445-463, 512-541). NVIDIA through an NVML curve each tick, handed back on error, 30 tries (helper.rs:654-682, tune.rs:1337-1399).

### Old findings versus current code
| Finding | Status | Evidence |
|---|---|---|
| S1 (100% never handed back) | Fixed | helper.rs:204-206, 306 |
| S2 (no re-check after resume) | Fixed | helper.rs:252, 650 |
| S5 (GeForce/Intel → 100%) | Fixed, except GPUs with no temperature | tune.rs:187-203, helper.rs:640-645 |
| S7 (GPU fan files written where absent) | Fixed | tune.rs:519, 525, 531 |
| S30 (errors not reported) | Fixed | helper.rs:268-272, 706-709 |
| S41 (stopped fans hidden) | Fixed | pages/mod.rs:79-83 |
| W4 (fan-modes rewritten in place) | Fixed | helper.rs:73-76, 198 |
| W12 (control offered without pwm) | Fixed | tuning.rs:1080, linux.rs:716 |
| W20 (group-writable tune.json) | Fixed | tune.rs:640 |
| W21 (unordered GPU curve) | Fixed | tune.rs:455 |
| M1 (zeroed curve → 15%) | Fixed | tuning.rs:1010-1016, 1358 |
| B2 (one NVML failure ends curve) | Fixed | helper.rs:663-680 |
| B13 (Arc fan reads 0) | Fixed | linux.rs:1053-1064 |
| B17 (APU counted) | Fixed | tune.rs:223-224 |
| **W2 (Fixed ignores missing CPU temp)** | **Still open**, pinned by a test | tune.rs:1110, helper.rs:239-241, 975 |

All statuses are from reading the code; nothing was run.

### For the Windows driver project
- `pwm_enable` handling is nct6775-specific: manual at 255 reads back `0`, writing `0` means full speed, and the driver caches for 1.5 s (helper.rs:204-206, 226-234, 305-313; kernel behaviour from memory). Modes 2-5 are restored verbatim.
- The safety model is "hand back to the BIOS, else full speed", driven by a user-owned file. It has no floor, no tach feedback, no header identity and one chip family, so a port inherits those gaps.

Not checked: anything on real hardware, the kernel sources (nct6775 readback, hwmon index reuse, NVML and systemd behaviour are from memory), and the Windows side.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | minor | The panic thresholds are a fixed 90 C for CPU and GPU, and the AMD GPU value is the edge temperature, not the hotspot. | src/tune.rs:1085, src/tune.rs:199, src/helper.rs:239-241 | CPUs that sit above 90 C by design pin every custom fan at 100% under load; an AMD hotspot can be well above 90 C before the edge trips. |
| confirmed | minor | The helper accepts case-fan curves whose speed falls as temperature rises; only the UI enforces non-falling speeds. | src/tune.rs:1139, src/pages/tuning.rs:1312-1313, src/tune.rs:455 | A hand-edited tune.json can slow a fan as the PC heats, up to the 90 C panic. |
| confirmed | minor | The app shows the helper's per-header duty % from status.json without checking its timestamp. | src/pages/tuning.rs:1078, src/pages/mod.rs:81, src/app.rs:998-1002 | A hung helper still shows as actively controlling fans at the last percentage. |
| confirmed | minor | The duty scale and ownership check are hard-coded for nct6775: 0-255 with no pwmN_max, a small tolerance, and enable 0 accepted as ours at 97% or more. Another fan tool is overridden every 10 s with no note. | src/helper.rs:222-235, src/helper.rs:252-254 | These semantics do not carry over to other chips or to a Windows driver, and a fight with another fan tool is silent. |
| confirmed | robustness | If the switch to manual succeeds but the pwm write keeps failing, the header stays in manual mode at whatever duty it had. The helper retries each second and reports it, but never hands back or forces full speed while it runs. | src/helper.rs:259-272 | The fan sits at an unknown fixed duty with no thermal response for as long as the service runs. |
| confirmed | robustness | If the nct67xx driver is not loaded when the helper starts, each rule is reported as "case fan header n not found" and never retried until the service restarts. | src/helper.rs:584-590 | A late-loading driver disables fan rules for the whole boot, while the GPU list is rescanned every 10 s. |
| confirmed | robustness | A curve on Src::Gpu or Src::Both runs at 100% permanently when no GPU exposes a temperature. The legacy case_fan_header migration always produces Src::Both. | src/tune.rs:1108-1113, src/tune.rs:1171-1174, src/tune.rs:186-203, src/tune.rs:224 | It fails safe but is wrong behaviour, and only a newly created rule avoids it. |
| confirmed | robustness | Fan charting and control cover only the first chip named nct67*. it87, nct6683/nct6687, EC and WMI drivers get neither; a second nct67 chip is ignored; nct6106/nct6116 are missed. | src/sys/linux.rs:619-620, src/sys/linux.rs:998-1002, src/tune.rs:658-660, src/setup.rs:164-165 | The Linux reference has no multi-vendor Super I/O model to copy for parity. |
| confirmed | robustness | The fan-modes record survives reboots and is not cleared on the first start of a boot. Hand-back writes the saved mode to any listed header that reads 0 or 1, including one with no rule this boot. | src/helper.rs:592-597, src/helper.rs:300-318, src/helper.rs:206 | After an unclean shutdown a stale mode from an earlier boot can be written to a header the BIOS now runs differently. |
| confirmed | unsafe | No minimum duty floor and no stall protection. Fixed 0% and curve points at 0% are accepted and written as pwm 0. The helper never reads fanN_input. | src/tune.rs:1125-1127, src/tune.rs:1130-1140, src/helper.rs:222-224, src/pages/tuning.rs:1132, src/pages/tuning.rs:1151 | A fan or pump can be held stopped until the CPU or GPU reads 90 C, and a fan that fails to restart at a low duty is never noticed. |
| confirmed | unsafe | Old finding W2 is still open: a Fixed rule ignores a missing CPU temperature. The panic needs both temperatures unreadable, and a sleeping GPU counts as 0 C. | src/tune.rs:1110, src/helper.rs:237-241, src/tune.rs:219 | With no CPU temperature and a readable or sleeping GPU, a Fixed low or 0% speed never lifts. The code contradicts its own comment. |
| confirmed | unsafe | Every nct67xx header is presented as a generic case fan. CPU_FAN and pump headers are not identified, warned about or given a floor. | src/sys/linux.rs:619-620, src/sys/linux.rs:716, src/settings.rs:309-311, src/pages/tuning.rs:1082, src/pages/tuning.rs:1099-1105 | A user can put the CPU cooler or pump on Fixed 0% with no extra guard. |
| confirmed | wrong-reading | Case-fan RPM is held between reads and stored as if current. | src/sys/linux.rs:887-895, src/sampler.rs:938-945 | History, CSV and the overlay can show an old fan speed with no staleness mark; a fan that stalls behind a hidden window is seen late. |
| confirmed | wrong-reading | The "Not connected" rule (max <= 0 or min >= 127) applies to every temperature on every chip, and an empty header and a stopped fan are told apart only by whether the header has turned since the app started. | src/pages/sensors.rs:128-132, src/pages/mod.rs:79-83, src/sampler.rs:679-681 | A floating input reading a plausible value is shown as real, and a fan already stalled when Cinder started is treated as an empty header. |
| new | minor | The helper accepts header numbers 1-9 while the app enumerates and stores only 1-8. | src/tune.rs:1161, src/helper.rs:191, src/sys/linux.rs:620, src/sampler.rs:66-68 | A rule on header 9 would be driven by the root helper with no speed reading in the app. |
| new | minor | Setup's driver load is silent on failure, and the Case fans tab gives no reason when the chip is absent. | src/setup.rs:164-165, src/pages/tuning.rs:1039 | On boards where the driver refuses to load, the user sees only "No case fans found". |
| new | mislabel | Tach input N is assumed to belong to PWM output N. The RPM shown on a header's card and the pwm the helper drives are paired by index only. | src/sys/linux.rs:620, src/sys/linux.rs:716, src/helper.rs:587, src/pages/tuning.rs:1077-1085 | On a board where the tach and PWM pins are not paired by index, the user would set one fan while watching another's speed, and could stop the wrong fan. |
| uncertain | robustness | The helper resolves the fan chip's hwmonN path once at start and never re-resolves it or re-checks the chip name before writing. | src/helper.rs:584-590, src/helper.rs:260, src/tune.rs:658-660 | A module reload makes the path stale. If the index is reused by another chip with pwmN, the helper would write to the wrong device. |
| new | robustness | Every Apply restarts the service, so every custom header is handed back to the BIOS and retaken, even for a GPU-only or CPU-only change. | src/app.rs:498-501, src/setup.rs:441-442, src/helper.rs:726, src/helper.rs:586-590 | Fans change speed on each Apply. A header whose pre-Cinder mode was recorded as `0` gets a full-speed burst each time. During the new helper's start-up waits (up to 30 s each for an AMD and an NVIDIA card) the fans are on the BIOS. |
| new | robustness | The CPU temperature for case fans is the first coretemp/k10temp/zenpower chip only, and its path is resolved once at start. | src/tune.rs:1182-1190, src/helper.rs:603 | On a two-socket PC the second CPU is ignored. If the driver loads after the helper, CPU curves run at 100% and Fixed rules have no CPU protection until the service restarts. |
| new | unsafe | The fan rules come from a file owned by the desktop user, and that user can restart the root service without a password. Validation is the only guard, and it allows 0%. | src/setup.rs:310-314, src/tune.rs:637-641, src/tune.rs:1125-1127 | Any program running as the user can stop every controllable fan with no prompt. For a kernel-driver design this is the trust boundary to redraw. |
| new | unsafe | Nothing covers a helper that cannot be killed or a hung kernel: the header stays in manual mode at its last duty. | src/helper.rs:719, src/setup.rs:299-300 | With Fixed 0% or a low curve point in force, a kernel hang or a helper stuck in an uninterruptible driver call leaves the fan stopped; the hand-back runs only after the process exits. |
| new | wrong-reading | NVIDIA's fan percentage is NVML's fan-speed figure, shown beside measured RPM values from other cards as if it were the same kind of reading, and there is no RPM. | src/nvml.rs:196-198, src/sampler.rs:862, src/sys/linux.rs:1038 | A blocked or failed NVIDIA fan would still show its commanded percentage. |

### Left out by the first read

- Every Apply is a full service restart: all custom headers go back to the BIOS and are retaken, with no reload path (src/app.rs:498-501, src/setup.rs:441-442, src/helper.rs:726).
- Trust boundary: the fan rules live in a user-owned file and the desktop user can restart the root service without a password (src/setup.rs:310-314, src/tune.rs:637-641).
- The app never reads the board's pwmN or pwmN_enable, so a BIOS-controlled header's duty and mode are invisible; the % shown is the helper's commanded value (src/pages/tuning.rs:1078, 1085). pwm is also not among the Sensors kinds (src/sys/linux.rs:981).
- Tach N is paired with PWM N by index only (src/sys/linux.rs:620, 716; src/helper.rs:587).
- How often Sensors values refresh: every 2nd pass with the page or overlay open, else every 30 passes, 60 hidden (src/sampler.rs:949-951, 1062), and what triggers re-enumeration (src/app.rs:649, src/procio.rs:64, src/pages/prefs.rs:266).
- The sampling pass length is configurable, 250-5000 ms, so all 'N passes' figures scale with it (src/sampler.rs:1207, src/settings.rs:279).
- Header range mismatch: helper 1-9, app 1-8 (src/tune.rs:1161, src/sys/linux.rs:620).
- CPU source is the first CPU temperature chip only, resolved once at start (src/tune.rs:1182-1190, src/helper.rs:603).
- No easing after a first take-over or a re-take (src/helper.rs:246, 253, 269).
- A header that could not be handed back is only reported at the next start, never retried, and uninstall deletes the record (src/helper.rs:326-339, 595-597; src/setup.rs:250).
- Start-up waits of up to 30 s for an AMD card and 30 s for an NVIDIA card run before the fan loop, with fans on the BIOS meanwhile (src/helper.rs:476-486, 537-543).
- The NVIDIA fan curve uses the same validator as case fans, so it also accepts falling speeds, and its panic value is clamped to the card's maximum (src/tune.rs:1343, 1352-1355).
- Old findings S7 and W20 touch this area and read as fixed (src/tune.rs:519-541, src/tune.rs:640).
- Hardware features of the chip that go unused: pwmN_mode (DC or PWM), the driver's own floor/start/stop settings, and any _fault or _alarm files (not found in src).
- The Windows side of the same area is absent by design: README.md:31 and README.md:41 list board sensors and case-fan control as Linux only (also SUPPORT_MATRIX.md:475).

## Processor tuning on both systems

### Scope and method
Second read of `src/tune.rs` (320-443, 600-1049), `src/helper.rs` (1-100, 330-730), `src/powerplan.rs` (all), `src/pages/cputune.rs` (1-770), `src/setup.rs` (1-480), `src/main.rs` (55-184), `packaging/windows/cinder.iss`, and the CPU parts of `src/pages/tuning.rs`, `src/app.rs`, `src/sampler.rs`. Nothing built or run. "(memory)" marks kernel or Windows behaviour known from outside the repo.

### Linux: what exists
Every write is in `tune::apply_cpu` (tune.rs:809-879), called only by the root helper (helper.rs:571, 709). A write is skipped when the file already holds the value (tune.rs:819, 835, 855, 872).

| Control | Interface written | Validation |
|---|---|---|
| PL1 / PL2 | `/sys/class/powercap/intel-rapl:0/constraint_{0,1}_power_limit_uw`, W x 1,000,000 (tune.rs:826-838) | integer 5-300 W, absolute (tune.rs:665, 831); PL2 >= PL1 only in the UI (cputune.rs:491-500) |
| Boost | `intel_pstate/no_turbo` (inverted), else `cpufreq/boost` (tune.rs:747-750, 818-823) | bool or 0/1 (tune.rs:812-816) |
| Max clock, P and E | per-CPU `cpufreq/scaling_max_freq`, MHz x 1000 (tune.rs:848-866) | 400-7000 MHz, clamped to the range of the group's fastest core, then to each core's own top (tune.rs:762-764, 795, 853) |
| EPP | per-CPU `energy_performance_preference` (tune.rs:868-875) | one of four names and in the available list (tune.rs:667, 801) |

- **Not found:** Tau (`time_window_us`), PL4 (`constraint_2`), `intel-rapl-mmio`, a write to the zone's `enabled`, governor, `scaling_min_freq`, core parking, undervolt, AMD PPT/TDC/EDC, Curve Optimizer, SMU access, any MSR write.
- **MSRs are read-only:** 0x198, 0x1b1, 0x64f via `/dev/cpu/N/msr` (tune.rs:924-928, 995-1008). Setup loads `msr` on Intel, now and at boot (setup.rs:171-175).
- **Privilege:** root service `cinder-helper daemon <tune.json> <uid>` (helper.rs:49; setup.rs:296-306). The config must be a regular file of that uid, not group/other-writable, at most 64 KiB, opened O_NOFOLLOW (tune.rs:614-654); an unreadable one changes nothing (helper.rs:515). Apply is `systemctl restart cinder.service` through a polkit rule (setup.rs:310-315, 441-447), so every Apply, also a GPU-only one, re-runs the CPU part.
- **Read-back:** `put_checked` re-reads. EACCES/EPERM becomes "locked by the firmware (BIOS)"; a differing value becomes "the processor kept ..." (tune.rs:425-443). Unset clocks are written without read-back (tune.rs:860-864). Zone `enabled` = 0 is reported as "switched off in the firmware" and never changed (tune.rs:841-843). Errors show as "Not applied" (cputune.rs:266-271).
- **Persistence:** applied at each service start when the tune has CPU keys, or had some this boot (helper.rs:408-413, 569-575). A tune file that appears later (encrypted home) restarts the daemon in-process (helper.rs:620-623). The guard is on unless `guard` is false (helper.rs:580), checks every 10 s, re-runs the whole `apply_cpu`, and pauses after 5 restores in 10 minutes until the next service start (helper.rs:36-38, 424-428, 686-717). It skips what the hardware refused (helper.rs:418-422, 610).
- **Stock:** `read_cpu().stock()` is snapshotted at the first helper start of a boot into `/var/lib/cinder/cpu-stock.json`, keyed by boot id (helper.rs:348-375, 467-470), and carried over from HW Stats and across an uninstall/reinstall in one boot (setup.rs:146-148, 178-180). Unset keys go back to it; clocks go to the live `cpuinfo_max_freq`; EPP only if it is one of the four names (tune.rs:793, 813, 830, 868).
- **Stop and uninstall:** neither restores the CPU; it stays tuned until reboot (helper.rs:726-728; setup.rs:229-253).
- **Crash hold:** `RISKY` is GPU-only (tune.rs:334), so CPU keys are always re-applied (helper.rs:493-503; README.md:361).
- **Vendor and topology:** no constraint files (AMD) gives "no CPU power limit control" (tune.rs:826, 845). P/E comes from `cpu_core|cpu_atom/cpus` (tune.rs:755-757). Only `intel-rapl:0` is used, and only if named `package*` (tune.rs:741-744; SUPPORT_MATRIX.md:280).

### Windows: what exists
`src/powerplan.rs`, unprivileged, no driver.

- **Settings:** PERFBOOSTMODE, PROCFREQMAX (class 0) and PROCFREQMAX1 (class 1) on the active plan; the GUIDs (powerplan.rs:268-269) match winnt.h (memory). `PowerWriteAC/DCValueIndex` writes one value to both, then `PowerSetActiveScheme` (powerplan.rs:181, 308-328).
- **Validation:** 800-6500 MHz (powerplan.rs:17, 97). Boost off is 0; on is the plan's own mains mode if 1-6, else 2 (powerplan.rs:21, 96, 157). More than two efficiency classes get no clock control (powerplan.rs:98-104). PL1/PL2/EPP keys are rejected (powerplan.rs:105-107).
- **Record and reset:** the plan's [AC, DC] pair goes to `power-plan-own.json` before the first change and is written back on every recorded plan when the key leaves the tune (powerplan.rs:159-175, 188-203, 371-379). A damaged record is replaced by guesses for the active plan only (powerplan.rs:132-146).
- **`--cpu-restore`:** an empty tune (main.rs:94-97; powerplan.rs:367-369). The flag is not in the usage text; the uninstaller runs it and ignores the exit code (cinder.iss:95).
- **Persistence:** the values live in the plan. `apply_saved` is called only from Apply (setup.rs:56-66); there is no start-up apply, guard or crash hold. Only the first error is returned, and a graphics error hides it (powerplan.rs:375-378; setup.rs:62-65).
- **Verification:** VM only (TESTING.md:205; SUPPORT_MATRIX.md:52).

### Display and presets
- **Limits side by side:** Now / Saved / Stock / Can set for power, clocks and boost, with a drift line and Apply again (cputune.rs:590-644). There is no EPP row. On Windows Stock is always "—" (cputune.rs:616, 620, 640) and Now is the stored mains value (powerplan.rs:218-229).
- **Now on Linux:** read unprivileged from sysfs (sampler.rs:1060), from one core per group and EPP from one CPU (tune.rs:762-769).
- **Power presets:** Stock, Balanced (rated, 1.52x) and Eco (0.65x, rated), from `constraint_0_max_power_uw`, rounded to 5 W (cputune.rs:106-117; tune.rs:773). Sliders run from about 0.2x (5-25 W) to 3x, at most 300 W (cputune.rs:121-131).
- **Profiles:** the six CPU keys under a name (settings.rs:238; cputune.rs:324-350; tuning.rs:157-168).
- **Unsupported hardware:** no cpufreq gives "Nothing to tune" (sampler.rs:1089; cputune.rs:292-295); no RAPL gives "Set by the firmware" (cputune.rs:450-457); no boost file gives a note (cputune.rs:533); an empty EPP list hides the control (cputune.rs:569).

### Checks asked for
- **Units:** W to uW and MHz to kHz are correct (tune.rs:831, 853) and match the powercap and cpufreq ABIs (memory). Display truncates (cputune.rs:478, 598). Microseconds are never used.
- **BIOS lock:** found only when a write fails (tune.rs:428-431).
- **Bounds:** absolute, so limits can exceed the firmware's.
- **Defaults:** Linux uses a late per-boot sysfs snapshot. Windows uses the plan at first touch, or guesses when the record is damaged.

### Summary table
| Control | Linux today | Windows today | Gap |
|---|---|---|---|
| PL1 / PL2 | powercap `intel-rapl:0`, Intel, 5-300 W | none | Windows needs a driver (MSR 0x610 or MMIO); Linux lacks the mmio zone, enable bits, lock pre-check, stock-relative bounds |
| Tau, PL4 | not found | not found | both |
| AMD PPT/TDC/EDC, Curve Optimizer, undervolt | not found | not found | both |
| Boost | `no_turbo` or `cpufreq/boost` | PERFBOOSTMODE, active plan | Windows is per plan with no guard |
| Max clock | `scaling_max_freq`, P and E | PROCFREQMAX / PROCFREQMAX1 | Windows has no known top, shows the stored value, VM-tested only |
| EPP | sysfs, four names | rejected | Windows has none; Linux shows no current value |
| Governor, min clock, core parking | not found | not found | both |
| Stock record | late per-boot snapshot | per-plan record, not shown | neither is the firmware's value |
| Unset controls | forced to stock when any CPU key is saved | left alone | semantics differ |
| Reset on uninstall | no, until reboot | yes | Linux |
| Boot re-apply / guard | yes / 10 s | no / no | Windows |
| Crash hold | none for CPU | none | needed before voltage control |
| Limit reasons, core voltage | Intel MSRs, read-only | none (cputune.rs:24) | Windows needs a driver |

Not checked: real kernel and Windows behaviour (code reading only), the test modules, `src/sys/windows.rs` beyond line 830, CHANGELOG.md.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | doc-mismatch | Windows processor tuning is unverified on real hardware. | TESTING.md:205 | The Windows column of the parity table is untested behaviour. |
| confirmed | minor | EPP stock is restored only if it is one of four names, the EPP in force is read from one CPU, and it has no row in Limits side by side. | src/tune.rs:667, 768-769, 868; src/pages/cputune.rs:604-621 | A stock value outside the list is never put back, and the user cannot see current against saved. |
| confirmed | minor | cpu_turbo as 0/1 is applied by the helper and the power plan but not seen by the drift check or the editor. | src/tune.rs:815, 885; src/powerplan.rs:93; src/pages/tuning.rs:79 | A hand-edited integer is in force but shown as Stock, not guarded, and removed by the next editor Apply. |
| confirmed | minor | Linux leaves the CPU tuned after the service stops and after uninstall; Windows restores on uninstall. | src/helper.rs:726-728; src/setup.rs:229-253; src/main.rs:94-97 | A parity difference the driver project should settle. |
| confirmed | minor | Balanced's PL2 of 1.52x rated is called "Intel's own pairing" in code; Eco is 0.65x. Both are fixed ratios. | src/pages/cputune.rs:106-117 | Hardcoded guesses presented as worked out from the rating. |
| confirmed | mislabel | "Stock" on Linux is whatever sysfs showed at the first cinder.service start of the boot, not the firmware's value. | src/helper.rs:347-366, 467-470; src/setup.rs:299; src/pages/cputune.rs:484, 592 | The unit is ordered After=multi-user.target, so earlier changes by other tools are recorded as stock and later written back. The kexec case rests on boot_id being new per kernel boot while MSRs persist (memory). |
| confirmed | mislabel | Tau is neither read nor written, yet the PL2 slider says bursts last "up to about a minute". | src/pages/cputune.rs:497 | The burst window is a firmware value that varies by board; the text is hardcoded. |
| confirmed | mislabel | A BIOS lock is only discovered when a write fails; RAPL enabled=0 is reported as "switched off in the firmware (BIOS)". | src/tune.rs:425-433, 841-843; src/pages/cputune.rs:450 | Full sliders are offered on a locked processor until the first Apply. Any EACCES/EPERM is blamed on the firmware, and the enable flag can be cleared by software. |
| confirmed | mislabel | Windows restore uses hardcoded guesses when the record is damaged; boost-on writes mode 2 where the plan had boost off, and the mains mode is copied to battery. | src/powerplan.rs:21, 96, 132-146, 157, 181 | An OEM plan's own boost mode or ceilings are lost on the damaged-record path, and only the active plan is repaired. |
| confirmed | robustness | With any one CPU key saved, every unset CPU control is forced back to the boot-time snapshot on each service start and each guard restore. | src/tune.rs:793, 812-813, 829-830, 868; src/helper.rs:570-571, 708-709 | Another tool's EPP, boost, clock cap or RAPL change is silently undone. Since Apply restarts the service, a GPU-only or fan-only Apply does it too. Windows leaves unset settings alone. |
| confirmed | robustness | Windows applies CPU settings only on Apply; nothing re-applies at start-up or after a plan switch. | src/setup.rs:56-66; src/pages/cputune.rs:623-634 | Switching plans drops the limits until the user opens the tab and applies again; Linux has a 10-second guard. |
| confirmed | robustness | Windows restore failures are silent. | src/powerplan.rs:123, 191-201, 373; packaging/windows/cinder.iss:95 | A transient failure loses the only note of a plan's original values, and uninstall can leave Cinder's limits on a plan with no report. |
| confirmed | robustness | On Linux hybrids, CPUs in neither cpu_core nor cpu_atom are never capped or given the EPP; if the P group has no cpufreq data the E group becomes index 0. | src/tune.rs:755-766, 848-850, 870 | The mapping depends on two PMU lists and list position, so a third core kind or a missing group skips or mis-assigns limits. |
| confirmed | robustness | Clicking Custom on a processor with no rating and unlimited stock limits seeds a 5 W / 5 W draft. | src/pages/cputune.rs:471-475 | The starting point is a cap that would cripple the PC at every boot if applied. |
| confirmed | unsafe | Power limits can be raised well above the firmware's values, and CPU settings are never held back after a crash. | src/tune.rs:665, 831; src/pages/cputune.rs:121-131; src/tune.rs:334; src/helper.rs:493-503 | Bounds are absolute, PL2 >= PL1 is not checked in the helper, and the tune is re-applied at every boot including after a hang. This is the precedent a voltage control would inherit. |
| confirmed | wrong-reading | Only intel-rapl:0 is read and written, constraint_0/1 are assumed long-term/short-term without reading constraint_N_name, and intel-rapl-mmio is not handled. | src/tune.rs:741-744, 771-773, 826-838 | Where a second RAPL interface holds lower limits, the write and read-back succeed while the binding limit is elsewhere, so Now can show a limit that is not the one in force. |
| confirmed | wrong-reading | Windows Now values and the write read-back are the stored mains value of the active plan, not the effective setting. | src/powerplan.rs:183, 218-229, 300-306, 354-357 | Overlays, Game Mode or OEM software can override the plan, and on battery the mains value is shown. |
| new | minor | EPP writes take no account of the cpufreq governor. | src/tune.rs:868-875 | From memory, intel_pstate and amd-pstate-epp refuse an EPP other than performance while the governor is performance (EBUSY). The user gets a raw "energy preference couldn't be set: ..." line with no cause, and the governor is neither read nor offered. |
| new | minor | On Windows, switching a clock ceiling on seeds it from the momentary fastest-core clock. | src/pages/cputune.rs:545-550 | On an idle PC the draft ceiling starts at whatever low clock the cores happen to be at, down to 800 MHz. Like the 5 W seed, it is a draft and needs Apply. |
| new | minor | Resetting an unset clock limit truncates the top to whole MHz. | src/tune.rs:763-764, 793, 853 | Where cpuinfo_max_freq is not a multiple of 1000 kHz, the fastest core's scaling_max_freq is written up to 999 kHz below its real top whenever any CPU key is saved. Negligible in effect, but it is a write the user did not ask for. |
| new | robustness | The Windows record of a plan's own values is a per-user file, while (from memory) power plans are machine-wide. | src/powerplan.rs:372; src/settings.rs:44-46 | A second Windows account running Cinder would record the first account's Cinder values as the plan's own. If the settings folder is deleted, the record reads as NotFound = "nothing was changed", so restore does nothing and Cinder's limits stay on the plan for good. |
| new | robustness | On Windows a write that succeeds but reads back differently is never committed, and an AC write that succeeds before a DC failure is left in place. | src/powerplan.rs:181-186, 210, 311-316 | The plan can hold a half-written pair (new mains value, old battery value) that is reported as an error but not rolled back; `wrote` stays false so PowerSetActiveScheme may not run for values that did change. |
| new | wrong-reading | The enable state of the limits is only half checked: the helper reads the zone's `enabled` file after writing and never looks at PL2's own enable bit or the clamp bit, and never writes any of them. | src/tune.rs:833-843 | From memory, powercap's `enabled` reflects PL1's enable bit only, and writing a limit does not set enable or clamp. A PL2 the firmware left disabled is written, reads back correctly, shows under Now, and does nothing. Also from memory, newer kernels report enabled=0 for a locked domain, in which case the "switched off in the firmware ... has no effect" line is wrong (the firmware's limits are in force). Both points need checking against kernel source. |
| new | wrong-reading | On Linux, Now and the drift check read one core per group (the fastest) for the clock cap and one CPU for EPP. | src/tune.rs:762-769, 895-901 | A cap or EPP changed on other cores is not shown and not restored by the guard, although apply writes every core. |
| new | wrong-reading | The watts shown beside the power limits can come from a different RAPL zone than the one limited. | src/helper.rs:379-383; src/tune.rs:741-744; src/pages/cputune.rs:444-446 | The energy reading takes any powercap zone whose name starts with "package" (lowest name, ties by directory order), which from memory also matches intel-rapl-mmio:0 and other sockets; the limits use only intel-rapl:0. |

### Left out by the first read

- Writes are skipped when the file already holds the value (src/tune.rs:819, 835, 855, 872), and an unset clock limit is written without read-back (src/tune.rs:860-864).
- The tune guard is optional (`guard` key, default on, src/helper.rs:580; toggle at src/pages/tuning.rs:1381-1383), and once paused stays paused until the service is restarted (src/helper.rs:702).
- Apply on Linux restarts the whole service, so the CPU part is re-applied on GPU-only and fan-only changes too (src/setup.rs:441-447; src/helper.rs:569-575).
- Missing or unreadable tune file: a missing file is an empty tune and the daemon restarts in-process when the file appears, which covers a home folder unlocked at login (src/helper.rs:471-474, 620-623); an unreadable or wrongly owned file changes nothing (src/helper.rs:515).
- Stock-record migration paths: carried over from HW Stats (src/setup.rs:178-180), kept in /run/cinder-uninstalled across an uninstall/reinstall in one boot (src/setup.rs:146-149, 249), pre-1.0 helpers get cpu-tuned marked (src/setup.rs:138-144), and missing boost or top clocks are back-filled from live values (src/helper.rs:353-361). Top clocks are not recorded while boost is off (src/tune.rs:719-722).
- The zone's `enabled` file is never written, and nothing touches the limits' enable or clamp bits (src/tune.rs:840-843).
- The app reads the RAPL limit and cpufreq files itself, unprivileged, for the Now column (src/sampler.rs:1060); only the energy counter needs the helper.
- Helper errors reach the user as "Not applied: ..." lines from status entries prefixed "CPU: " (src/helper.rs:571; src/pages/cputune.rs:266-271).
- An E-core key on a processor with one kind of core is silently ignored on both systems (src/tune.rs:848 iterates one group; src/powerplan.rs:101).
- Windows UI details: the Stock column is always "—" (src/pages/cputune.rs:616, 620, 639-641); a clock ceiling is a switch plus the user's own number (543-555); once toggled, the boost key stays in the tune until Stock settings (529).
- Windows apply reporting: only the first power-plan error is returned (src/powerplan.rs:375-378), a graphics error takes precedence over it (src/setup.rs:62-65), and the APPLIED flag exists so the before/after comparison still starts (src/powerplan.rs:241; src/app.rs:619).
- Windows with graphics tuning off: Apply replaces only the CPU keys in tune.json (src/pages/tuning.rs:1446, 1479-1483).
- `--cpu-restore` is absent from the usage text and handled before the unknown-option check (src/main.rs:68-75, 94-97, 110). Settings in %APPDATA% (tune.json and the record) are kept on uninstall (packaging/windows/cinder.iss:45-47), and a portable copy deleted by hand never restores.
- Service hardening relevant to a driver design: ProtectSystem=strict, ProtectKernelModules=yes and others; ProtectKernelTunables is deliberately absent because it would make /sys read-only (src/setup.rs:294-303).
- The before/after minute comparison and per-profile stress results are part of the Processor tab (src/pages/cputune.rs:646-769) and were not described.
- Doc statements in the area not cited: README.md:374-382 (what each system offers), SUPPORT_MATRIX.md:273-276 (Windows limits), SUPPORT_MATRIX.md:418 and 475-476 (AMD on Linux, Windows gaps), SUPPORT_MATRIX.md:52 (what the VM test did and did not cover).
- The read-only MSR decoding depends on fixed model lists (src/tune.rs:939-948), so newer Intel models report less until added.

## Windows today, with no driver


### Processor
- **Usage**: PDH `\Processor Information(*)\% Idle Time`, shown as `100 - idle`, clamped (W:711, 176-178, 901); sysinfo fallback (W:190-192, 901).
- **Clock**: per core `% Processor Performance x Processor Frequency / 100`, MHz (W:189, 709-711); a core with no frequency row uses `_Total`'s (W:189, 891). Average = `_Total` x `_Total` (W:902); maximum = fastest core (W:903). Missing counter = NaN (W:91-97). An OS estimate, never checked on a real processor under a cap (SUPPORT_MATRIX.md:52): concerns 1, 2.
- **P/E kind**: efficiency classes sorted by (group, bit) (src/powerplan.rs:57-75, 332-352), joined to PDH rows by position (W:898).
- **Temperature, power, voltage**: not read. `Core.temp`/`mv` NaN (W:894-897); `CPU_TEMP`, `CPU_HOT`, `CPU_W` never written (default NaN, src/sampler.rs:189); `cpu_limit_c`, `cpu_max_mhz` NaN (W:766-768); `_helper_cpu_w` ignored (W:880); listed as missing (W:726, 737). No WMI in `src`; the zone `Temperature` counter is never added (W:718).
- **Throttle detection**: only PDH `\Thermal Zone Information(*)\Throttle Reasons` and `% Passive Limit` (W:718, 954), decoded by `zone_throttle` (src/sampler.rs:893-903): 1 = temperature, 2 = current, ORed over all zones; when the reasons counter has no rows, passive below 99.5 % counts as thermal. Not limiting returns `Throttle::default()` (`can` 0, "can't tell").
- **False "limited by heat" line**: not found in `src`. The text is "Limited by a thermal zone of this PC" (src/sampler.rs:902). The sampler never sets `cpu_hot`; `merge_helper` would, from a fresh status carrying `cpu_why` (src/sampler.rs:1177-1184), which neither Windows status source writes (src/sys/adlx.rs:660; src/nvtask.rs:359). The zone is still filed under the processor (src/history.rs:181).
- **Stress test**: cannot stop a processor test for heat (src/pages/stress.rs:227; README.md:39).
- **Tuning**: power plan only: PERFBOOSTMODE, PROCFREQMAX, PROCFREQMAX1 through `PowerWrite{AC,DC}ValueIndex` and `PowerSetActiveScheme` (src/powerplan.rs:268-269, 308-328), one value for mains and battery (181), 800-6500 MHz (17). The plan's own values go to `power-plan-own.json` before the first change and are written back when a setting leaves the tune or on `--cpu-restore` (159-175, 188-203, 366-374; src/main.rs:95). PL1, PL2, EPP refused in words (105-107); more than two core kinds refused (102).

### Motherboard and fans
- Nothing is read: `fan_headers`, `fan_ctl` empty (W:793-794), "Case fans: Linux only" (W:736), `FAN1..` never written, DIMM temperatures "Not read on Windows" (src/pages/system.rs:58).
- Sensors page: up to 15 rows (usage, effective clock, RAM, 12 graphics), only those finite at the probe or later (W:836, 1056-1081).
- Fan control: graphics only. NVIDIA: the SYSTEM task steps the curve every second from NVML's core temperature, 100 % with no reading (src/nvtask.rs:410-443; src/tune.rs:1352-1355, 1393-1400). AMD: the curve is handed to the driver through ADLX, unelevated (src/sys/adlx.rs:446-470, 598-609).

### Graphics
- **Enumeration** (D3DKMT, any card): ids, bus, VRAM size, driver version (W:248-301); the PCI key hard-codes segment `0000` (W:290).
- **D3DKMT readings** (W:615-627): temperature in tenths of a degree, fan RPM, memory clock Hz to MHz (0 = NaN), node-0 clock Hz to MHz. Used for AMD, Intel and `Basic` only (W:580, 600, 609); an NVIDIA card with NVML never gets them (W:577).
- **PDH** `\GPU Engine(*)\Utilization Percentage` (busiest engine, summed over processes, capped at 100) and `\GPU Adapter Memory(*)\Dedicated Usage` (W:717, 204-223): collected only when the vendor library left usage or VRAM NaN (W:959-973), so always for AMD, Intel, `Basic`; a fallback for NVIDIA.
- **NVIDIA** (NVML, `nvml.dll` from System32 or the known-folder NVSMI path; src/nvml.rs:286-298): core temperature, usage, memory-controller %, clocks, power mW to W, fan % only, VRAM, enforced cap, clock-event reasons (src/sampler.rs:855-869; src/nvml.rs:172-216). No fan RPM, hotspot, memory temperature, voltage.
- **AMD** (ADL, `atiadlxx.dll`, `ADL2_New_QueryPMLogData_Get`; W:424-490): clocks, edge, hotspot, memory temperature, fan RPM and %, memory activity, mV, board-else-chip power, six throttle percentages (W:578-597). ADLX (`amdadlx64.dll`) is tuning and FreeSync only; its power limit is a percentage (src/sys/adlx.rs:339-368, 505-551, 558).
- **Intel** (IGCL, `ControlLib.dll`, `ctlPowerTelemetryGet`): temperature, VRAM temperature, power from an energy delta (first read NaN; card energy else chip), V to mV, clocks, highest fan RPM, limit flags (src/igcl.rs:242-258).
- A library that fails, or safe mode, leaves `Vendor::Basic` plus a "missing" line (W:548-556, 727-734). Vendor DLLs load from System32 only (W:1443-1447; src/nvml.rs:301-309).
- **VRR**: NVAPI `nvapi64.dll`, "not yet run on NVIDIA hardware" (src/nvapi.rs:7, 118-133); AMD FreeSync via ADLX; Intel none (src/sys/windows/display.rs:47-54); displays from `QueryDisplayConfig`, EDID from HKLM (display.rs:63-86, 156-173).

### Memory, drives, network, firmware
- **RAM and swap**: sysinfo; page file = total x PDH `\Paging File(_Total)\% Usage` (W:712, 905-909).
- **DIMMs and ECC**: `GetSystemFirmwareTable('RSMB')` (W:1364-1375; src/smbios.rs:7-79).
- **Drives**: PDH `\PhysicalDisk(*)` rates (W:713-714, 1115), `IOCTL_DISK_PERFORMANCE` bytes (W:1119-1122), zero-access handles (W:1091-1104). Temperature from `StorageDeviceTemperatureProperty` every 10th pass, never for spinning drives (W:924-925, 1194-1201, 1275-1283).
- **Drive health**: NVMe log page or `IOCTL_STORAGE_PREDICT_FAILURE`; access-denied reported as administrator-only (src/sys/windows/health.rs:31-38, 89-110). Memory errors: WHEA event 47 through `wevtutil` (148-160).
- **Network**: `GetIfTable2` byte deltas, MB/s (W:1024-1053). Board, BIOS, OS: HKLM (W:742-785).
- **Total power** is the graphics card's alone (W:981-986).

### FPS and overlay
- ETW real-time session: DXGI event 42, D3D9 event 1, DxgKrnl event 184 (src/fps.rs:113-117, 264-306). Needs an administrator or Performance Log Users, from the next sign-in (fps.rs:5-6). Refused: the error code goes to `STATE` (src/hud.rs:269-272) and frames read NaN.
- The overlay is a layered topmost window; nothing is injected (src/hud.rs:204-216, 295-340).

### Privileged pieces today
- **UAC**: one helper, `run_elevated` = `ShellExecuteExW("runas")` on `current_exe()` (src/nvtask.rs:160-191). Callers: `--nvidia-setup <tune.json>`, `--nvidia-remove` (196-219); `--fps-setup <SID>`, adding the SID to S-1-5-32-559 (src/fps.rs:340-389); the uninstaller's `runas --nvidia-remove`, only when `--nvidia-mine` says the task is this account's (packaging/windows/cinder.iss:98-101). Modes dispatch before any window, beside the unelevated updater mode (src/main.rs:85-92).
- **SYSTEM task** "Cinder NVIDIA tuning": setup ends the task, copies `current_exe()` to `%ProgramFiles%\Cinder\NVIDIA\cinder.exe` (inherited ACL, none set), writes `version.txt`, `schtasks /Create /XML /F`, then `/Run` (274-296). XML: S-1-5-18, any logon and every minute, IgnoreNew, no time limit (15-39). It runs `--nvidia-daemon "<tune.json>"` (346-451), one copy by a Global mutex plus status freshness (349-355).
- **Protocol**: no IPC. The app rewrites the user's `tune.json`; the daemon polls its mtime every 2 s, re-applies after a clock jump (386-389), and writes `status.json` (`at`, `applied_ms`, `errors`, `safe_start`, `tune`) in its folder (357-364). The app waits up to 6 s for `applied_ms` (223-241). Status reaches the UI through `nvtask::merge` (src/sampler.rs:1022-1031).
- **Validation**: path shape (43-52, 247-257); no link at the final component, regular file, 64 KiB cap (src/tune.rs:614-649); opt-in `nvidia_alpha` (1200); card by `nv_pci` and model id (src/nvtask.rs:457-471); values clamped to driver ranges (src/tune.rs:1289-1316, 1352-1355); clock offsets withheld after an unclean shutdown (src/nvtask.rs:476-485).
- **Fan failsafe**: a dead daemon leaves fans at the last speed until the minute trigger restarts it; each start first releases every card's fans (376-378).
- **Removal**: `/End`, `/Delete`, stock limits and fans released on every NVIDIA card, folder deleted, a `held` note kept after a crash (322-339).
- **AMD**: no service; the app re-applies the saved tune on its first tick (src/sampler.rs:1016-1020).
- **Installer**: Inno Setup, `PrivilegesRequired=lowest`, `%LOCALAPPDATA%\Programs\Cinder`, not code-signed (cinder.iss:15, 18; packaging/windows/README.txt:7). Uninstall runs `--cpu-restore`, `--amd-restore`, then the NVIDIA removal (cinder.iss:95-101).
- **Seam for a service**: `Sampler::sample(_read_fans, _helper_cpu_w)` and the cross-platform `merge_helper` (`cpu_why`, `core_mv`) exist; `helper_status()` is Linux-only and Windows substitutes `nvtask::merge` at src/sampler.rs:1024 (1171-1196).

### Not checked
No vendor header is in the repo, so ADL_PMLOG indices, NVAPI function ids and ETW event ids rest on memory (see concerns). PDH counter semantics are also from memory. `gameprocs.rs`, `volumes.rs` and `update.rs` were only outlined; `volumes.rs` holds drive byte counters for the benchmark.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | doc-mismatch | README's table says variable refresh diagnostics work for NVIDIA 'through their drivers', while the NVAPI module's header says it has not run on NVIDIA hardware. | README.md:40; src/nvapi.rs:5-7 | The table states the feature without the untested caveat the code carries. |
| confirmed | minor | FPS counts every DXGI or D3D9 Present-start event per process with no swap-chain or flag filtering, falls back to DxgKrnl event 184, identifies the provider by the first 32 bits of its GUID, and reports a whole-number count over the last second. | src/fps.rs:25-34, 129-145, 158-167 | Several swap chains are over-counted and the kernel fallback is not equivalent. It is an estimate. |
| confirmed | minor | Per-process CPU % is divided by std's available_parallelism, which counts one processor group; the per-core list uses GetActiveProcessorCount for all groups. | src/sys/windows.rs:1403, 1428, 135-139 | With more than 64 logical processors the process percentages are scaled by the wrong count. |
| confirmed | minor | CPU usage is time-based (100 minus % Idle Time), not the '% Processor Utility' figure Task Manager shows. | src/sys/windows.rs:176-178, 711, 901 | It reads lower than Task Manager while the processor boosts; it matches Linux's time-based semantics. |
| confirmed | mislabel | TOTAL_W on Windows is the graphics card's power only, shown as the Power card's main figure with the note 'CPU power not available', and stored in the total_w column. | src/sys/windows.rs:981-986; src/pages/overview.rs:212-231 | A total_w that equals gpu_w is not comparable with Linux recordings. |
| confirmed | mislabel | Graphics power is one metric with varying meaning: AMD board power on newer cards, chip power on older; Intel card energy where measured, else chip; NVIDIA NVML's figure. | src/sys/windows.rs:594-595; src/igcl.rs:244-246; src/nvml.rs:177-179 | The label 'Power' does not say which, so figures are not comparable between cards. |
| confirmed | mislabel | A limiting thermal zone is stored in cpu_thr and filed as a processor event in History, sessions and stress records. `can` flips between 0 and non-zero as the zone starts and stops limiting. | src/sys/windows.rs:954; src/sampler.rs:893-903; src/history.rs:181; src/stress.rs:489, 519-527 | Seconds 'held back' and processor events can count a zone that is not the processor's, and Windows can never report a true 'not throttled'. |
| confirmed | robustness | P/E core kinds are attached to per-core rows by list position. Rows are sorted by the PDH instance's two numbers ('NUMA node or group'); kinds are ordered by (processor group, bit). With no idle counter, sysinfo's order is used. | src/sys/windows.rs:171-173, 184-194, 898; src/powerplan.rs:57-75 | If the two orders differ, usage, clock and kind land on the wrong core. |
| confirmed | robustness | AMD tuning through ADLX picks its own card: the first discrete card offering any manual control. The sampler shows a card chosen separately. The only guard is a name comparison that passes when the saved tune has no amd_id. | src/sys/adlx.rs:397-415, 735-742; src/sys/windows.rs:723-725; src/tune.rs:1231-1233 | With two AMD cards the tune can go on a different card from the one whose readings are shown. |
| confirmed | robustness | Vendor libraries are matched to the Windows adapter by PCI bus number: NVML by bus, ADL by bus plus vendor, IGCL by bus plus vendor. | src/sys/windows.rs:372-374, 565; src/igcl.rs:214 | Two cards on the same bus number in different PCI segments would be confused. |
| confirmed | robustness | Once cpu_limit holds the zone text, the Processor tab prints that text for any reason in cpu_thr.now, and merge_helper ORs a service's own reasons into the same cpu_thr on every platform. | src/pages/cputune.rs:381-386; src/sampler.rs:1031, 1177-1184 | A Windows service supplying real throttle reasons would have them worded as a thermal zone unless the two sources are kept apart. |
| confirmed | unsafe | The binary that runs as SYSTEM is a copy of an unsigned exe from a user-writable per-user install. Elevation is 'runas' on current_exe(), and setup copies that same path into Program Files with no signature or hash check. | src/nvtask.rs:160-191, 274-296; packaging/windows/cinder.iss:15-18, 101; packaging/windows/README.txt:7 | Any process running as the user can replace the exe before a prompt is approved, and it then persists as SYSTEM, started every minute. A driver-backed service must not reuse this install path. |
| confirmed | unsafe | The SYSTEM task reads tune.json from the user's profile. Only the final path component is protected against links; parent folders are not, and Windows has no owner check. The task serves the setting-up account's file at every user's logon. | src/tune.rs:614-649; src/nvtask.rs:22-25, 388, 455-471 | The request channel is a user-writable file opened by SYSTEM. Bounded today because only NVML settings are applied; far riskier in front of a kernel driver. |
| confirmed | wrong-reading | The average clock is '_Total' performance % times '_Total' frequency, a product of two averages, not the mean of the per-core clocks. Linux uses the mean of per-core clocks. | src/sys/windows.rs:902 | cpu_avg_mhz means different things on the two systems, so parity comparisons and recordings disagree, most on hybrid processors. |
| new | doc-mismatch | The power-plan code refuses EPP with 'power limits and the energy preference can't be set from Windows', but Windows has a documented power-plan setting for the energy performance preference (PERFEPP), as I remember it. | src/powerplan.rs:105-107 | EPP parity with Linux may need no kernel driver, only one more power setting beside the three already written. |
| new | minor | An NVIDIA card's fan reading is nvmlDeviceGetFanSpeed alone: a percentage, for the first fan, and by NVML's documentation the intended speed, not a measured one. | src/nvml.rs:196-198; src/sampler.rs:862 | A stalled or blocked fan still reads as spinning, and there is no RPM even though D3DKMT may report one for the same card. |
| new | minor | D3DKMT's core clock is read with a zeroed D3DKMT_NODE_PERFDATA, so it is always node 0's frequency. | src/sys/windows.rs:617, 624-626 | On a card whose 3D engine is not node 0 the 'Core clock' row is another engine's clock. This only reaches the screen for AMD, Intel and Basic cards where the vendor library gives no clock. |
| new | minor | The task's status.json sits in Program Files, readable by every account, and carries the setting-up user's tune.json path. | src/nvtask.rs:144-155, 359 | Other accounts on the PC can read that user's profile path. Small today; a service's status file should not carry per-user paths. |
| new | robustness | If the SYSTEM task dies mid-curve, the NVIDIA fans stay at the last commanded speed until the every-minute trigger starts a new copy, which then releases them. | src/nvtask.rs:13-14, 23, 376-378 | Up to about a minute at a fixed fan speed under rising load, with no watchdog. A driver-backed fan controller for case fans would need a tighter failsafe than this. |
| uncertain | wrong-reading | Per-core and average clock are PDH '% Processor Performance' x PDH 'Processor Frequency' / 100. The code treats the frequency counter as each core's rated clock, but it is a live counter. If it drops when the OS caps frequency, the scaling is applied twice. Cinder itself writes PROCFREQMAX caps. | src/sys/windows.rs:180-194, 709-711, 902 | Shown as 'Effective clock' and fed to stress and session figures. A driver reading APERF/MPERF would be the reference. |
| new | wrong-reading | AMD's six throttle sensors are read from ADL_PMLOG indices 52 to 57 and mapped to chip, memory and regulator temperature, then power, current and voltage. As I remember AMD's header, 52 to 57 are all temperature throttlers (edge, hotspot, hotspot GFX, hotspot SOC, memory, VR GFX), with current and power throttlers at 64 to 70. | src/sys/windows.rs:389-390, 596; src/sampler.rs:877-885 | If my recollection is right, a memory or regulator temperature throttle is shown as 'Limited by current' or 'voltage', and real power or current throttling is never seen. The temperature sanity filter in amd_limit does not cover those bits. |

### Left out by the first read

- D3DKMT readings are skipped for an NVIDIA card with NVML, and the graphics PDH counters are only a fallback for NVIDIA (src/sys/windows.rs:577, 959-973).
- The stress test cannot stop a processor test for heat on Windows (src/pages/stress.rs:227; src/stress.rs:937; README.md:39).
- Power-plan details: the plan's own values are saved to power-plan-own.json before the first change and restored; mains and battery get the same value; range 800-6500 MHz; more than two core kinds refused; a damaged record falls back to Windows defaults (src/powerplan.rs:17, 102, 132-146, 159-203, 366-374).
- The daemon's single-instance guard (Global mutex plus status freshness), its re-apply after sleep or a clock jump, and its exit so the minute trigger starts a fresh process when NVML loses the card (src/nvtask.rs:349-355, 386, 405-407, 439).
- The NVIDIA fan failsafe: fans released at every daemon start, 100 % when the temperature reads nothing, and up to a minute at the last speed if the task dies (src/nvtask.rs:376-378; src/tune.rs:1352-1355).
- The task serves one account's tune: other accounts see OtherAccount, and the uninstaller only removes the task when --nvidia-mine says it is this account's (src/nvtask.rs:63, 72, 151-154, 253; packaging/windows/cinder.iss:98-101).
- DLL loading is hardened: SetDefaultDllDirectories(SYSTEM32) at start, vendor libraries from System32 only, NVSMI path from the known Program Files folder (src/sys/windows.rs:1443-1447; src/main.rs:85; src/nvml.rs:293-309).
- AMD has no privileged piece: the app itself re-applies the saved tune on its first tick after sign-in, with a crash hold based on the registry ShutdownTime (src/sampler.rs:1016-1020; src/sys/adlx.rs:793-801, 852-872). ADLX's power limit is a percentage, not watts (adlx.rs:558).
- The updater's mode is dispatched at the same place as the elevated modes but does not elevate (src/main.rs:90; src/update.rs:753-783, only partly read).
- status.json's fields and the fact that any account can read it (src/nvtask.rs:144-155, 359).
- Per-process graphics readings: PDH GPU Engine by pid and \GPU Process Memory(*)\Dedicated Usage (src/sys/windows.rs:1401-1402, 1415-1420).
- More drive readings: six further PhysicalDisk counters, the NVMe PCIe link from device properties, and the bus type (src/sys/windows.rs:1115, 1203-1212, 1331-1361).
- VRR per vendor: AMD FreeSync through ADLX and nothing for Intel (src/sys/windows/display.rs:47-54), and SUPPORT_MATRIX.md:146-148 marking both Windows VRR drivers as never run on real hardware.
- Network adapter details come from GetAdaptersAddresses and sysinfo, with no Wi-Fi signal on Windows (src/sys/windows.rs:1521-1606).
- Two unelevated routes that would narrow the parity gap without a driver, both from memory rather than the repo: a fixed rated clock per core from CallNtPowerInformation, and EPP through the PERFEPP power setting.

## The layer between platform code and the pages

### Export surface: `src/sys/mod.rs:1` says "same functions"; they are not
**Both:** `Sampler::{new, carry, nv_tune, sample, sensors, refresh_sensors}`, `displays`, `displays_with_vrr`, `drives_changed`, `attach_console`, `local_time`, `local_offset`, `uptime_s`, `notify`, `open`, `end_process`, `autostart_enabled`, `set_autostart`, `curl`, `net_adapters`, `desktop_light`, `forward_to_running`, `listen`, `gameprocs::{Scanner, steam_app, drive_of}`, `health::{drives, memory}`, `volumes::{scan, volume_at, open}`.

**Linux only** (src/sys/linux.rs): `sys()` :38 and `is_drive` :1297 (both `pub(crate)`), `amd_graphics_card` :145, `hypot`/`hypotf` :1122-1127 (glibc link shims), `NO_NOTIFY` :1173, `autostart_path` :1210, `claim` :1859, `volumes::drive_of` (linux/volumes.rs:123).

**Windows only** (src/sys/windows.rs): `wide` :25, `reg_str` :34, `logical_processors` :135, `join_group` :143, `Sampler::reopen_gpu` :862, `Sampler::sensor_count` :993, `physical_drive` :1182, `drive_bus` :1205, `space` :1215, `volume_guid` :1224, `drive_letters` :1246, `ProcSampler` :1389 (Linux's is src/procs.rs:79), `system_dlls_only` :1443, `quiet` :1496, `output_within` :1510, `installed_dir` :1723, `wait_exit` :1728, `adlx` (mod.rs:13), `gameprocs::{program_of, game_now}` (windows/gameprocs.rs:67,89).

**Signatures:** `steam_app(cmdline: &[u8])` (linux/gameprocs.rs:12) vs `steam_app()` (windows/gameprocs.rs:38). Windows ignores `sample(_read_fans, _helper_cpu_w)`, `carry(_old)` and `notify(.., _urgent)` (windows.rs:871,880,1610). Linux ignores `health::drives(_, _ask)` (linux/health.rs:109). No trait enforces parity.

### Shared data (all in src/sampler.rs)
- Types: `m` :40-76, `Core` :79, `Throttle` :112, `Sample` :128, `Disk` :217, `DiskStat` :233, `Dimm` :257, `Sensor` :282, `Info` :319, `Shared` :564.
- Units (`m::NAMES` :70-74): W, °C, %, MHz, RPM, mV, decimal MB/s. "gb" is GiB for RAM/VRAM (linux.rs:388,861; windows.rs:904) but decimal GB in `Disk.size_gb` (linux.rs:708; windows.rs:1192).
- Divisors agree with the ABIs (from memory, not the repo): hwmon m°C, RPM, mV, µW, µJ, Hz, pwm 0-255 (linux.rs:374-439,981); powercap µJ with wrap (:818-830); cpufreq kHz (:680,806); meminfo kB (:861); 512-byte sectors (:1414-1433); D3DKMT tenths of °C and Hz (windows.rs:620-625); PDH status 0/1 (:96); NVML mW (nvml.rs:177-183). ADL sensor numbers (windows.rs:378-390) unverified.
- Never filled on Windows: `v[CPU_W, CPU_TEMP, CPU_HOT, FAN1..]`, `Core.{temp, mv}` (windows.rs:893-899,980-986); `Sample.{gpu_link, dimm_temps, cpu_throttle, cpu_throttle_ms, cpu_locked, cpu_hot, gpu_asleep, asleep_temps}`; `Info.{gpu_dev, vbios, vram_vendor, cpu_max_mhz, cpu_limit_c, fan_headers, fan_ctl}` (:766-794); `Sensor.{div, path, pm}`.
- Windows only: `Sample.cpu_limit` (:164-166), `Info.gpu_models` (:342-344).
- Timestamps: `Sample.t = sampler::clock(Instant::now())` at the start of the pass (linux.rs:795-796, windows.rs:881-882): seconds since the first sample, sleep added from CLOCK_BOOTTIME on Linux (sampler.rs:26-38, bench/engine.rs:28-38). A sample carries no wall time; the CSV row, history, storage and sessions each take their own at push (sampler.rs:560; history.rs:466; storage.rs:693; sessions.rs:709).

### Unavailable vs zero vs error
- NaN is missing in `Sample.v` (:131,189). Read errors are NaN too (`num`, linux.rs:46-48; `Pdh::value`, windows.rs:91-98), and so are deliberate skips (asleep card, linux.rs:368-371; GPU usage after a pause, windows.rs:962-965).
- Zero as "unknown": Linux network counters (linux.rs:945), `Dimm` numbers (:254-255), `Throttle.can` (:109-117), helper `core_mv` (tune.rs:1027), `Core::default()` (:78).
- Other carriers: `Option` (:158,244-245), empty Vec/String, `gpu_asleep` + `asleep_temps` (:136-139), `cpu_locked` (:156, linux.rs:833-836).
- "Platform cannot": free text `Info.missing` (windows.rs:726-737, linux.rs:653-669), `throttle_notes`, `cfg!(windows)` literals in pages.
- **Verdict:** the frontend can tell asleep, locked and throttle capability. Otherwise "platform can't", "machine lacks" and "failed just now" separate only by `cfg!` and by `stats[i]` having ever read (pages/performance.rs:110).

### cfg branches outside src/sys
454 OS-conditional sites: 318 attributes (4 are crate/module `#![cfg_attr]`) plus 136 `cfg!` (114 windows, 20 linux, 1 unix, 1 any). 124 plain `#[cfg(test)]` excluded. Pages plus app.rs hold about 136. Per-file counts are grep lines.

| Works around | Files (count) |
|---|---|
| Tuning back ends: root helper/sysfs vs ADLX, NVIDIA task, power plan | tune.rs 26, app.rs 26, sampler.rs 24 (:1008-1062, :1141-1148, :1195), pages/tuning.rs 24, setup.rs 11, pages/cputune.rs 6, powerplan.rs 4, nvtask.rs 3 |
| Overlay (MangoHud vs own HUD), FPS | pages/overlay.rs 24, overlay.rs 4, hud.rs 2, fps.rs 2, keybinds.rs:53 |
| Games, sessions | games.rs 19, games/* 12, sessions.rs 9, pages/sessions.rs 8, pages/games.rs 7, activity.rs:39 |
| Drives | format.rs 14, health.rs 13, bench 11, drivekey.rs 6, procio.rs 6, pages/storage.rs 6, storage.rs 2, pages/drives.rs 2, pages/bench.rs 2 |
| Stress children | stress/gpu.rs 31, stress/gpu/child.rs 11, stress/cpu.rs 11, pages/stress.rs 5, stress.rs 3 |
| App shell | main.rs 21, update 16, procs.rs 10, pages/prefs.rs 10, settings.rs 9, diag.rs 7, vrr.rs 7, nvml.rs 6, theme.rs 4, pages/display.rs 4, net.rs 3, bin/cinder-helper.rs 3, chrome.rs:8, history.rs:152 |
| Explaining a missing reading | pages/cputune.rs:174,189,436,761; pages/stress.rs:156; pages/system.rs:58; pages/sensors.rs:110; pages/processes.rs:116-117,170,189; pages/overview.rs:154 |

### Sampling loop
- **Threads:** "sampler" (sampler.rs:1198-1212): tick, `request_repaint`, sleep `interval.clamp(250,5000)` minus elapsed; default 1000 ms (settings.rs:279), options 500/1000/2000 (pages/prefs.rs:76). "health": every 600 s, on request, on a drive change (health.rs:19,677-704). Writers "history", "storage", "sessions"; "games"; Windows adds "overlay" (app.rs:337-345; hud.rs:287).
- **Hidden** = no frame for 3 s (sampler.rs:455-457; app.rs:1482).
- **Every pass:** `sys::Sampler::sample`, helper status, `merge_helper`, session detector, procio, `Shared::push` (history 3600 s / 7200 frames) (:1022-1104, :673-699).
- **Gated:** process list: visible, page open, every 2nd pass (:1051). Tune state: every 60th, every 5th with the page open, or on request (:1053-1057). Sensors: Linux every 30th visible, 60th hidden, 2nd with the page open; Windows every pass (:949-951, :1062). Case fans, in passes: every pass while tuning, 1 in 5 visible, 1 in 10 hidden during a CSV recording, stress test or drive benchmark, else 1 in 60; at once on return to visible or rediscover (:935-945, :1028-1029; activity.rs:22-25); held in between (linux.rs:888-895). Drive temperatures and links (and Linux DIMM temperatures): every 10th pass of the sys sampler's own counter (linux.rs:903; windows.rs:924).
- **Seams:** `CINDER_FAKE_ROOT` and thread-local `TEST_ROOT` redirect everything read through `sys::sys()` (linux.rs:22-40; `Fake` :1903-1938), also used by procs.rs:118, procio.rs, format.rs, stress; the variable doubles as a "simulated, don't touch drives" guard (format.rs:344, linux/volumes.rs:198, linux/health.rs:110). Not redirected: tune.rs, the helper status file (sampler.rs:1195), `read_cpu("/")` (:1060). Not found in TESTING.md or README.md. Windows has no fake, only pure functions under `#[cfg(any(windows, test))]` (sampler.rs:506,795,880,892,913). `Feeder::tick` runs without a thread, but `sys::Sampler` is a concrete field (:957-994); one un-ignored test builds it on the host (:1487-1502), as does windows.rs:1986-1991. Page tests write `Shared` directly; shots.rs seeds history over real `Info` (shots.rs:27-34,116). live.rs is `#[ignore]`d Linux end-to-end tests (live.rs:1-6).

### Where a Windows privileged source plugs in
The channel is shared: `helper` JSON → `helper_cpu_w` → `sample(read_fans, helper_cpu_w)` → `merge_helper` → `Shared.helper` (sampler.rs:1022-1031,1077,1171-1191). Linux fills it from `/run/cinder/status.json`, rewritten each second with `at`, `cpu_w`, `core_mv`, `cpu_why_can`, `cpu_why` (helper.rs:35,144-145). Windows already fills it from `adlx::status()` and the elevated NVIDIA task's file (sampler.rs:1024; sys/adlx.rs:654; nvtask.rs:85).
1. Merge the service's status into that value (`nvtask::merge`), not into `helper_status()` (:1195): `or_else` at :1024 would drop the AMD/NVIDIA errors and holds.
2. Publish every second: only `at` within 3 s counts (:1172,1178). `core_mv` and throttle reasons then work unchanged.
3. Power, temperatures and fans must enter inside Windows `sample`, not `merge_helper`: `sample` builds `TOTAL_W`/`power_parts` from the GPU alone and snapshots `self.last`/`add_seen` for the Sensors page before returning (windows.rs:880,981-988), and `SENSORS` has no such rows (:1065-1081). Smallest: pass the helper value where `helper_cpu_w` goes and fill `v[CPU_W, CPU_TEMP, CPU_HOT, FAN1+i]`, `cores[i].{temp, mv}` there.
4. `Info.{fan_headers, fan_ctl, cpu_limit_c, missing}` are fixed in `Sampler::new` (windows.rs:726-737,766,793): set `ctl.rediscover` when the service appears, as app.rs:649 does.
5. Board temperatures have no `m` slot on either system (Linux shows them only as hwmon `Sensor` rows, linux.rs:980-1035). Windows rows are bound by position to metric indexes (windows.rs:993-1009), so service rows need a second list in `sensors`, `refresh_sensors`, `sensor_count`.

### Smallest explicit capability change
- Add a typed table to `Info`: reading → `health::Gap` (`Unsupported`, `Restricted`, `Failed`; health.rs:39-60), filled where each `Sampler::new` pushes `missing` strings and already knows a source is absent (linux.rs:555-620).
- Add `seen: [bool; m::N]` to `Shared`, set in `push` like `fan_turned` (:679-681). NaN with `seen` means "no reading this pass" (asleep, skipped or failed), not proven failure; NaN without it means look up the `Gap`.
- Pages swap `cfg!(windows)` literals and the `starts_with("NVIDIA")` match (pages/tuning.rs:477) for that lookup.

Not checked: nothing was built or run; adlx.rs, igcl.rs, display/volumes/health submodules, most page bodies and the other `CINDER_*` variables were only grepped; cfg sites are classified from grep lines. ABI units are from memory.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | doc-mismatch | The module doc claims "the same functions", but exports differ: 8 Linux-only and about 20 Windows-only pub items, a different `steam_app` signature, `ProcSampler` in sys on Windows but procs.rs on Linux, and Windows-only `Sampler::reopen_gpu` / `sensor_count` called from shared code under `#[cfg(windows)]`. | src/sys/mod.rs:1; src/sys/linux.rs:38,145,1173,1210,1297,1859; src/sys/windows.rs:862,993,1389; src/sys/linux/gameprocs.rs:12 vs src/sys/windows/gameprocs.rs:38; src/sampler.rs:1034-1045 | No trait enforces the contract, so a new Windows source can drift further and shared code needs more cfg branches. |
| confirmed | doc-mismatch | Case-fan cadence is counted in passes: 1 in 60 hidden, 1 in 10 only during a CSV recording, stress test or drive benchmark. "Every 10 s when hidden" is true only in that case at the 1 s rate. The held value is re-published every pass with no age. | src/sampler.rs:935-945,1027-1029; src/sys/linux.rs:887-896 | At the 2 s rate a hidden window's fan speed can be 120 s old, and history, statistics and CSV record it as current. |
| confirmed | minor | `Control.hud` is only ever true on Windows, and where it is read `cfg!(windows) \|\|` has already made the expression true. | src/sampler.rs:403-404,1062; src/app.rs:442-443 | Dead flag that suggests a gating that does not exist. |
| confirmed | minor | `tuned_key` uses `info.gpu_models.is_empty()` as its test for Linux. | src/sampler.rs:1153-1156; src/sys/windows.rs:780; src/sys/linux.rs:692 | Data emptiness stands in for a platform check; a Windows PC with no adapters listed takes the Linux branch. |
| confirmed | minor | The Sensors page shows GPU core voltage in V on Linux (hwmon `in` divided by 1000) and mV on Windows, while `m::GPU_MV` is mV on both. `GPU_W` is board power on newer AMD cards and chip power on older ones under one label. | src/sys/linux.rs:981,389,1086; src/sys/windows.rs:1077,594-595 | Units and meaning differ per OS and per card with nothing in the data saying which. |
| confirmed | minor | Linux network byte counters map a failed read to 0.0. | src/sys/linux.rs:945-947 | An error represented as zero: no traffic for one pass, then a spike of the whole counter. |
| confirmed | mislabel | `total_w` has several meanings under one name: GPU only on Windows; on Linux CPU plus discrete GPU, CPU only, GPU only, an APU's graphics figure relabelled "Processor", or on battery the larger of battery draw and CPU plus GPU. CSV and `stats[TOTAL_W]` store it unmarked. | src/sys/windows.rs:981-986; src/sys/linux.rs:956-974; src/sampler.rs:70,553-560,674-678; src/pages/performance.rs:108-110; src/pages/overview.rs:210-216 | Recorded total power is GPU power on Windows; adding CPU power changes the column's meaning mid-history. |
| confirmed | mislabel | Zero means different things by OS and vendor path: Windows D3D turns 0 into NaN for GPU temperature, fan RPM and memory clock; Windows ADL keeps 0; Linux keeps a 0 RPM fan; Linux Intel turns values <= 0 into NaN for voltage and power cap. | src/sys/windows.rs:619-622 vs 582-592; src/sys/linux.rs:436-437,417-419 | A fan-stopped GPU reads "0 RPM" on some paths and "not reported" on others, where it has no Sensors row until it spins. |
| confirmed | robustness | "This machine lacks it" and "the read failed just now" are both NaN in `Sample.v`. No error or staleness is carried. | src/sampler.rs:131,189; src/sys/linux.rs:46-48; src/sys/windows.rs:91-98 | A driver-backed source that can fail at runtime will look like absent hardware. |
| confirmed | robustness | "Platform cannot do it" is carried three unrelated ways: `Info.missing` text, `Info.throttle_notes`, and `cfg!(windows)` literals in pages, with the kernel-driver sentence hard-coded in several places. | src/sys/windows.rs:3,726,736-737,843; src/pages/cputune.rs:24,174,189,436,452,761; src/pages/stress.rs:156; src/pages/system.rs:58 | Once a driver or service exists, each literal is wrong on every Windows build whether or not the service runs. |
| confirmed | robustness | The NVIDIA tuning tab decides what to show by `starts_with("NVIDIA")` on the free-text `missing` list. | src/pages/tuning.rs:477; strings at src/sys/linux.rs:654-661 | Rewording a user-facing sentence changes which screen is shown. |
| confirmed | robustness | `Throttle.can` is documented as what the PC can report, but on Windows `zone_throttle` returns `Throttle::default()` whenever no zone is limiting, so `can` flips per sample. | src/sampler.rs:109-117,893-903; src/sys/windows.rs:954; src/pages/history.rs:213 | The one typed capability field means different things per OS. |
| confirmed | robustness | `Core` derives `Default`, so temp, mv, usage and mhz default to 0.0, while per-core temperature is tested with `is_finite()` alone. | src/sampler.rs:78-87; src/pages/cputune.rs:432-435; src/sys/linux.rs:803-809; src/sys/windows.rs:893-899 | A new source building `Core { ..Default::default() }` would show 0 °C as real. |
| confirmed | robustness | The metric array is full (`m::N = 32`, `FAN1 = 24` plus 8) and code assumes every index from `FAN1` to the end is a case fan. | src/sampler.rs:66-68,570,679-681; src/stress.rs:498 | No slot for board temperatures or voltage rails; an appended metric would be treated as a fan. |
| confirmed | robustness | `Sensor` rows are refreshed by position and an empty `path` doubles as a type tag: Linux treats empty-path rows as the NVML rows in fixed order; Windows zips against `sensor_idx`; `keep_ranges` treats empty path plus a "Graphics" chip as a GPU row; shared code rebuilds when `sensor_count()` differs. | src/sys/linux.rs:1036-1041,1052-1060; src/sys/windows.rs:993-1009; src/sampler.rs:1042-1045,1129-1136 | Service rows appended on Windows without updating all three functions would rebuild every pass or never update. |
| confirmed | robustness | Windows `Sampler::sample` discards `helper_cpu_w` and builds `power_parts` and `TOTAL_W` from the GPU alone; `merge_helper` runs after `sample`. | src/sys/windows.rs:880,980-986; src/sampler.rs:1030-1031 | CPU power from a service would not reach total power or the Power card without changing the Windows sampler. |
| new | minor | Un-ignored tests build the real `sys::Sampler` on whatever machine runs them. | src/sampler.rs:1487-1502; src/sys/windows.rs:1986-1991 | Results depend on host hardware because `Feeder` has no injectable sampler, and the Windows sampler has no fake at all. |
| new | minor | The "gb" suffix is GiB for RAM and VRAM but decimal GB for drive sizes, and Windows labels GiB values "GB" on the Sensors page. | src/sys/linux.rs:388,708,861; src/sys/windows.rs:904,1068,1080,1192 | Same suffix, two units, about 7% apart. |
| new | mislabel | `cpu_hottest_core_c` on Linux is the maximum of the package temperature, per-core temperatures and AMD per-chiplet temperatures, so it equals the package reading where there are no per-core sensors. | src/sys/linux.rs:816-817; src/sampler.rs:70 | The name promises a core temperature; a Windows source should match this definition or the column changes meaning across systems. |
| new | mislabel | GPU usage has a different definition per source: NVML utilization on both systems, amdgpu `gpu_busy_percent` on Linux, the busiest PDH engine on Windows for AMD/Intel/basic cards, and on Linux Intel only this user's processes from DRM fdinfo. | src/sampler.rs:858; src/sys/linux.rs:184-185,384,409; src/sys/windows.rs:202-218,587-588,964-965 | One column, `gpu_usage_pct`, is not comparable across vendors or systems. |
| new | robustness | On Windows the shared `helper` value is built with `helper_status().or_else(nvtask::merge(...))`. If `helper_status()` ever returns Some on Windows, AMD's and the NVIDIA task's errors and safe-start holds are dropped. The 3-second freshness test also rejects the NVIDIA task's status, which is written about once a minute. | src/sampler.rs:1022-1025,1172,1178; src/nvtask.rs:79-97; src/sys/adlx.rs:650-661 | The obvious place to add a Windows sensor service (a Windows branch in `helper_status`) silently hides tuning errors, and a service must publish every second for its readings to count. |
| new | robustness | Readings merged after `sample` never reach the Windows Sensors page: `sample` stores `self.last = s.v` and runs `add_seen` before `merge_helper` runs, and `refresh_sensors` reads only `self.last`. | src/sys/windows.rs:987-988,1005-1009,1065-1081; src/sampler.rs:1030-1031 | Extending `merge_helper` with temperatures and fans, as the first report proposed, would feed charts but leave the Sensors page and total power without them. |
| new | robustness | Linux case fans come only from the first hwmon chip whose name starts with `nct67`. Boards with other fan controllers get empty `fan_headers` and nothing in `Info.missing`, while the Sensors page still lists their fans. | src/sys/linux.rs:619-620,653-669,715-716,998 | The Linux reference is silent about "this board's fan chip isn't supported", the exact case the capability table should cover; Windows meanwhile says "Case fans: Linux only for now" unconditionally (src/sys/windows.rs:736). |
| new | robustness | `Shared.helper` is raw JSON that pages read by key, and the Windows stand-in is documented only as "same keys as the Linux helper's status file". `helper.is_none()` is used as "the service isn't running". | src/sampler.rs:589,653,718-726; src/pages/overview.rs:156,201; src/pages/cputune.rs:197; src/sys/adlx.rs:650-661 | An untyped cross-process contract; a Windows service adding keys changes page behaviour with no compiler help. |
| uncertain | wrong-reading | Windows per-process CPU share divides by `std::thread::available_parallelism()`, which the same file says counts one processor group only. | src/sys/windows.rs:1403,1428 vs 134-139 | Per-process CPU % would be overstated on PCs with more than 64 logical processors. |

### Left out by the first read

- Windows already has a privileged-process status channel feeding the shared `helper` value (adlx status plus the elevated NVIDIA task's file, src/sampler.rs:1024), and `helper_cpu_w`/`merge_helper` already run on it; the first report described the channel as Linux-only.
- No check of the code's unit math against the kernel ABI or Windows APIs was reported. I found the divisors consistent (hwmon, powercap, cpufreq, meminfo, block stat, D3DKMT, PDH status, NVML), from memory; ADL sensor numbers (src/sys/windows.rs:378-390) could not be verified.
- Wall-clock stamping: a sample carries no wall time, and history, storage and sessions each take their own at push (src/history.rs:466, src/storage.rs:693, src/sessions.rs:709), not just the CSV row.
- Zero used as "unknown" outside `Sample.v`: `Dimm` numbers and `dimm_slots` (src/sampler.rs:254-255,352), helper `core_mv` (src/tune.rs:1027), `since_boot` returning zero (src/bench/engine.rs:26-38), process memory 0 meaning "not allowed to look" (src/pages/processes.rs:114-115).
- Linux case-fan discovery is limited to the first `nct67*` hwmon chip (src/sys/linux.rs:619-620) with no `missing` entry for other boards.
- The Windows sampler takes a probe sample inside `Sampler::new` to decide which Sensors rows exist (src/sys/windows.rs:833-836), so rows depend on what read successfully at that instant, with late arrivals appended by `add_seen`.
- On Linux, an open Sensors page reads every hwmon file every second pass, including the case-fan chip (src/sys/linux.rs:1066), so the Sensors page can show fresher fan speeds than the held `m::FAN1..` values other pages show.
- Threads not listed: "games", "games-save", "games-add", "session-facts", "fps", and on-demand page threads (src/games.rs:637,739,816; src/sessions.rs:795; src/fps.rs:301).
- `CINDER_FAKE_ROOT` is not mentioned in TESTING.md or README.md (not found), and no fake-tree builder exists under tools/ or packaging/ (not found). Other `CINDER_*` test variables (`CINDER_HIDDEN`, `CINDER_READ_FILE`, `CINDER_LIVE_HOME` and others) were not described; I did not read them either.
- Windows reads the "Thermal Zone Information" counters only for throttle reasons and passive limit (src/sys/windows.rs:718); no temperature counter of that object is read (not found), while Linux lists the ACPI thermal zone on its Sensors page (src/sys/linux.rs:999). That such a counter exists is from memory.
- Temperature alerts check `v[CPU_TEMP]` (src/sampler.rs:708-712), which is always NaN on Windows, so a CPU alert can never fire there; whether Settings hides the CPU threshold on Windows was not checked.

## Privileged parts, install, update and diagnostics

### Linux root helper (reference, not assumed correct)
- **Binary**: `cinder-helper` is `src/helper.rs` built with `tune.rs` and `nvml.rs` (src/bin/cinder-helper.rs:3-5; src/helper.rs:7-10). Modes: `daemon CONFIG UID`, `release-fans`, `--version` (helper.rs:46-58).
- **Install**: the Tuning page's "Set up…" banner (src/pages/tuning.rs:341; src/app.rs:1139-1170) makes one `pkexec /bin/sh -c SETUP` call (src/setup.rs:361-374, 421-438). The helper's bytes come from a user-owned file (owner and mode checked, O_NOFOLLOW) on stdin; root checks only their length (setup.rs:344-357, 132-137). The script writes the helper, polkit rule, unit and module autoloads, enables and restarts the service, and only then adds the boot option and SteamOS keep-list (setup.rs:124-227).
- **Unit**: `Type=notify`, `WatchdogSec=10`, `Restart=on-failure`, `ExecStopPost=… release-fans`, sandbox flags (setup.rs:296-305).
- **Version check**: `HELPER_SRC`, an FNV-1a hash of the three source files (src/tune.rs:13), is reported as `src` (helper.rs:141). `setup::needed()` is true on any mismatch, a missing status file, a changed unit or rule, or a due boot option (setup.rs:329-340). It runs once at start, after up to 10 s (app.rs:349-356).
- **IPC**: files only.
  - `tune.json`: path and uid baked into `ExecStart` (setup.rs:297-300), read at start (helper.rs:474).
  - Apply is `systemctl restart cinder.service` through the polkit rule (setup.rs:310-315, 441-447); a refusal falls back to Setup (setup.rs:452-461; app.rs:641-644).
  - `/run/cinder/status.json`: rewritten every second by write-then-rename (helper.rs:73-76, 138-150, 720); live when 3 s old or less (src/sampler.rs:1171-1173).
  - The only socket is sd_notify (helper.rs:79-90).
- **Validation**: regular file, no symlink at the final component, owned by the uid, not group- or world-writable, at most 64 KiB, a JSON object (tune.rs:614-656). GPU values must be integers inside the card's ranges (tune.rs:389-401, 466-543). CPU values are bounded and read back (tune.rs:425-443, 795, 831). Another card's tune is dropped (helper.rs:509-512, 547-552). Three MSRs, read only (tune.rs:924-928, 995-1001).
- **Units**: consistent with the kernel ABI and Intel's manual as I remember them (not in the repo): temperatures in m°C (helper.rs:342), pwm 0-255 (helper.rs:222-224), `pwmN_enable` 0 = full speed (helper.rs:212-214), `power1_cap` in µW (tune.rs:500), `energy_uj` with wrap (helper.rs:386-390), cpufreq in kHz (tune.rs:853), core voltage = bits 47:32 / 8192 V (tune.rs:966-968). PL1/PL2 are constraints 0/1 by index; their name files aren't read (tune.rs:771-772).
- **Crash safety**: a synced boot-id marker; a stale one holds the RISKY keys until the next Apply (helper.rs:458-506; tune.rs:334, 368-370). The guard re-applies AMD and CPU drift every 10 s and pauses after 5 restores in 10 minutes (helper.rs:36-38, 424-428, 686-717); it never re-applies NVIDIA settings (tune.rs:590-592).
- **Stop**: only fans are restored: the saved motherboard mode, or full speed if refused; NVIDIA fans to auto (helper.rs:277-324, 726-728, 51). GPU and CPU settings stay until reboot, also after uninstall (setup.rs:247).
- **Failures**: `errors[]` becomes a toast after Apply (app.rs:627-639); journal lines (helper.rs:153-158); sd_notify STATUS (helper.rs:601, 721-724); Setup errors as plain text, full text to cinder.log (setup.rs:397-419).

### Windows today
- **Installer**: Inno Setup, `PrivilegesRequired=lowest`, `{localappdata}\Programs\Cinder`, cinder.exe and licences only; the HKCU Run value is an optional task (packaging/windows/cinder.iss:15-18, 36, 40-43, 57). An upgrade kills this install's cinder.exe by path (cinder.iss:65-82).
- **Uninstaller**: kills the app, runs `--cpu-restore` and `--amd-restore` (exit codes unread), deletes the Run value, then `runas … --nvidia-remove` (result unread) if the Program Files copy exists and `--nvidia-mine` returns 0; deletes `%LOCALAPPDATA%\Cinder` (cinder.iss:45-47, 88-103; src/main.rs:95-105).
- **Portable zip**: cinder.exe, README, licences; manual removal (packaging/windows/package.ps1:24; packaging/windows/README.txt:10-14).
- **No service**: the app applies AMD and power-plan settings itself (setup.rs:47-66).
- **NVIDIA task**: one UAC prompt on `current_exe()` (src/nvtask.rs:160-191) copies it to `%ProgramFiles%\Cinder\NVIDIA`, writes `version.txt` (result ignored, nvtask.rs:286) and registers a SYSTEM task (logon and every minute, `IgnoreNew`) running `--nvidia-daemon <tune.json>` (nvtask.rs:15-39, 274-296). The path is validated by shape (nvtask.rs:43-52). The daemon checks the mtime every 2 s, uses the shared `tune::nv_*` checks, keeps `applied`/`held`, and writes `status.json` there (nvtask.rs:346-489). States: Missing, Outdated, Stopped, OtherAccount, Running (nvtask.rs:56-82). Removal ends and deletes the task, sets every card to stock with fans on auto, and deletes the folder; `held` stays only after a noted crash (nvtask.rs:305-339).
- **Second elevated mode**: `--fps-setup <SID>` adds the account to Performance Log Users (src/fps.rs:340-389); nothing removes it (TESTING.md:509-511).
- **Hardening**: DLLs from System32 only (src/sys/windows.rs:1443-1447); the link flag is MSVC-only (build.rs:19-22).

### Updater
- **Source**: GitHub's releases API through system curl, HTTPS only, redirects to GitHub hosts only (src/update.rs:22, 204-211, 340-363). Stable `x.y.z`, non-draft, non-prerelease only (update.rs:62-78). Exactly one asset per family: the name must start with "cinder" and carry the family and arch words (update.rs:92-128).
- **Verified**: size and SHA-256 from GitHub's digest and/or SHA256SUMS, which must agree (update.rs:375-409). Tarball and portable programs must print the expected version before install (update.rs:614-618). The Windows setup program gets only an `MZ` check then (update.rs:576-583); the version is checked after it has run (update.rs:797-800). No signature (update.rs:7-8).
- **Replacing files**:
  - Linux installed: the new `cinder --install` (update.rs:691-700; setup.rs:505-559); the root copy is untouched.
  - Unpacked or portable: rename to `.cinder-old` with rollback (update.rs:651-680); the zip yields only `cinder.exe` (update.rs:584-592).
  - Windows installed: `cinder-update.exe`, a copy of the old exe (update.rs:728-730), waits for the PID, re-hashes `setup.exe`, runs it `/SILENT` unelevated, writes `result.json` and relaunches (update.rs:753-801).
- **Outcome** is shown at the next start (update.rs:1027-1045). Blocked only by busy jobs, a stress test or a benchmark (app.rs:513-523).

### CI
- ubuntu-22.04 and windows-2022, floating stable Rust, host target, crt-static for MSVC (.github/workflows/build.yml:26, 37-39, 65, 70-72; .cargo/config.toml:1-3).
- A tag runs SHA256SUMS over all artifacts and drafts a release (build.yml:103-122). Artifacts: tar.gz, Setup exe, portable zip, pdb (build.yml:58-62, 94-101).
- **WDK**: not found: no driver project, `.inf`, signing step or secret. Whether the runner image has a WDK: not verified.

### Diagnostics
- `cinder.log` (512 KiB, one rotation), `crash-*.txt`, a safe-mode marker, `self-test.txt` (src/diag.rs:12-49, 75-100, 146-214).
- Test report: report text, logs, five crash files, seven kept files including tune and `helper-status.json`, plus `nvidia-status.json`, scrubbed (diag.rs:254-264, 282-349, 418-446). No journal lines.

### Docs
- **Signing** (RELEASE_PLAN.md:81-96): checksums only; a release key and Authenticode are planned. Kernel-driver signing: not found.
- **Parity** (RELEASE_PLAN.md:127-139; SUPPORT_MATRIX.md:475-479): CPU temperature and power, fans, power limits, voltage and limit reasons need a kernel driver. The plan names PawnIO, "signed", as an optional admin install (RELEASE_PLAN.md:129-131), not an in-house driver.
- **Real machines**: two.
  - SteamOS PC: i7-12700KF, RX 7900 XTX, ASUS board with nct6798 (SUPPORT_MATRIX.md:14).
  - A tester's Windows 11 PC: Ryzen 5 5600X, RX 7800 XT, Gigabyte B550, beta.11 only (SUPPORT_MATRIX.md:33).
  - Not run on real hardware: the helper's MSR reads (SUPPORT_MATRIX.md:27, 140). The NVIDIA task's setup and removal ran only in a VM without a card (SUPPORT_MATRIX.md:48).
- **TESTING.md**: service 120-136, updates 276-286, uninstall 499-521.

### Reusable for a driver lifecycle
- **Install on consent**: elevated self-invocation with mapped exit codes (nvtask.rs:160-208); an admin-only folder (nvtask.rs:118-136).
- **Version detection**: `version.txt` and the states (nvtask.rs:56-82), or the source fingerprint (tune.rs:13).
- **Status**: `status.json` with `at`, `errors`, `safe_start`, merged into the app's status (nvtask.rs:84-96, 357-364; app.rs:630).
- **Removal**: stock first, then delete (nvtask.rs:322-339); the uninstaller hook (cinder.iss:98-101).
- **Recovery**: crash hold (tune.rs:353-370; src/sys/adlx.rs:829-834), guard give-up (helper.rs:424-428), fan fail-safe (helper.rs:309-316).
- **Never silent**: toasts; `result.json` (update.rs:713-722).
- **Input checks**: `tune::load_config`, `tune::check`.

### Constraints
- The base install is per-user with no admin rights. Privileged parts are optional, UAC-gated and machine-wide, yet serve one account's `tune.json` (nvtask.rs:151-154).
- The updater is unelevated and swaps only cinder.exe. Its finishing step is the previous release's code, so new driver steps must live in the new setup program or the new app's first start.
- One release asset per family name.
- The uninstaller runs as the user with one `runas` hook whose result is ignored; the portable copy has none.
- Nothing is signed.

Not read: README.md, CHANGELOG.md, the bodies of AUDIT.md and BUGS.md, nvml.rs, packaging/linux/install.sh, src/update/tests.rs beyond 100-125, tune.rs after line 1235 except `nv_apply`, and powerplan.rs, adlx.rs, fps.rs and app.rs outside the cited ranges. Nothing was built or run.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | doc-mismatch | Comments say Windows has no privileged reader, but the SYSTEM task reads the user's tune.json with no owner check and only final-component link protection. | src/tune.rs:102-103, 619-625, 645; src/setup.rs:47-48; src/nvtask.rs:456 | A driver design that takes 'no root helper outside Linux' at face value would miss that tune.json is already privileged input on Windows. |
| confirmed | minor | The Setup script enables and restarts the service under set -e before adding the boot option and the SteamOS keep-list. | src/setup.rs:124, 187-227 | A first start that fails aborts the script with the unit enabled but the later steps skipped. |
| confirmed | minor | Linux never reads or writes sclk_min, though the key is in GPU_KEYS, RISKY and the drift table. | src/tune.rs:240-241, 305, 314, 334, 337, 505, 558, 590 | A saved minimum core clock, such as one set on Windows, is ignored on Linux without any error. |
| confirmed | robustness | The uninstaller ignores the exit codes of --cpu-restore and --amd-restore; --cpu-restore has no timeout, --amd-restore has 30 s. | packaging/windows/cinder.iss:47, 95-96; src/main.rs:95-105 | A failed restore is silent; a hung power-plan call blocks the uninstall. A driver-unload step added here would inherit both. |
| confirmed | robustness | The updater never updates the privileged copies: the Linux root helper waits for a new Set up, the Windows Program Files copy is marked Outdated by version string on every release. | src/setup.rs:329-340; src/app.rs:1340; src/nvtask.rs:73; src/pages/tuning.rs:650; src/update.rs:691-700 | Old privileged code keeps running against a tune.json written by the new app until the user consents again. |
| confirmed | robustness | The updater cannot carry extra Windows files: one asset per family, portable path extracts only cinder.exe, installed path runs Inno silently and unelevated, cleanup knows only cinder and cinder-helper. | src/update.rs:106-114, 586-591, 787-793, 1035-1038; packaging/windows/cinder.iss:18 | A second matching asset stops self-update for existing installs; a .sys or service exe would never be replaced; a lowest-privilege silent installer cannot install a driver. |
| confirmed | robustness | The privileged Windows modes leave no log and install no panic hook; the Linux helper's journal is not in the test report. | src/main.rs:88-92, 121-122; src/nvtask.rs:357-364; src/diag.rs:254-264, 319-341; Cargo.toml:82 | A crash in the SYSTEM task leaves only a stale status.json; a tester's report holds no trace of why a service or driver failed. |
| confirmed | robustness | Real-hardware coverage is two machines; no real Windows Intel PC, NVIDIA card or Intel GPU has been run. | SUPPORT_MATRIX.md:14, 33, 35-66 | No in-house Windows machine with real MSRs or a Super I/O chip is recorded for testing a driver; a VM cannot exercise either. |
| confirmed | unsafe | Privileged binaries are taken from a user-writable location with no integrity check (Windows UAC on current_exe() then copy to Program Files; Linux user-owned helper bytes become the root helper, length-checked only). | src/nvtask.rs:165-166, 277-281; packaging/windows/cinder.iss:101; src/setup.rs:132-137, 344-357 | A driver or service installer built on this pattern would hand any same-user process SYSTEM or kernel access at the next prompt. |
| confirmed | unsafe | If UAC is declined during uninstall, the SYSTEM task stays and keeps applying the NVIDIA tune from the tune.json left in %APPDATA%. | packaging/windows/cinder.iss:46-47, 86-87, 98-101; src/nvtask.rs:22-23, 455-467; TESTING.md:505-508 | A driver or service removed through the same hook could stay loaded after the app is gone, with no UI to show it. |
| confirmed | unsafe | Nothing is signed: same-account checksums, no Authenticode, no kernel-driver signing plan. | src/update.rs:7-8; RELEASE_PLAN.md:88-96; packaging/windows/README.txt:7-8 | A driver or service update through this channel would be trusted on same-account checksums alone. |
| confirmed | unsafe | The helper's status file republishes RAPL-derived package power once a second at 0.1 W to all local users. | src/setup.rs:185, 300; src/helper.rs:73-76, 144-145, 377-390 | It partly undoes the kernel's side-channel restriction; a Windows driver exposing MSR or power reads needs a deliberate device ACL and register allowlist. |
| uncertain | minor | The Windows packaging step may install Inno Setup from Chocolatey unpinned; CI has no WDK step. | packaging/windows/package.ps1:11-17; .github/workflows/build.yml:1-2, 37-39, 64-101, 106 | The installer compiler is an unpinned supply-chain input to a release that would carry privileged code. |
| new | minor | --fps-setup makes a lasting machine-wide change (group membership) that the uninstaller never undoes. | src/fps.rs:359-389; packaging/windows/cinder.iss:88-103; TESTING.md:509-511 | It is the existing precedent for an elevated step with no removal path; a driver install must not follow it. |
| new | minor | version.txt is written with its result ignored, so a failed write makes an installed, running task read as Missing. | src/nvtask.rs:69-70, 148-150, 286 | Version detection is the piece a driver lifecycle would reuse; it can disagree with what is installed. |
| new | robustness | The Windows updater runs the downloaded setup program before any version check; only its hash and an MZ header are checked first. | src/update.rs:576-583, 784-800 | A driver or service installer delivered this way would run on the checksum alone, and a wrong-version installer is noticed only after it has changed the system. |
| new | robustness | Linux CPU power limits are written to intel-rapl:0 by constraint index, without reading constraint_N_name, and only to that one zone. | src/tune.rs:741-744, 771-772, 826-838 | If a platform orders constraints differently, or a second RAPL interface holds a lower limit, the limit written is not the one in force; a Windows driver modelled on this would carry the same assumption. |
| new | wrong-reading | The reference implementation's MSR reads (core voltage, limit reasons) have not been run on real hardware. | SUPPORT_MATRIX.md:27, 140, 277; src/tune.rs:924-948, 966-969, 1021-1049 | The Windows driver would copy register numbers, bit tables and model lists from code that has only been checked against made-up files. |

### Left out by the first read

- No units check was made. I checked the helper's math against the kernel ABI and Intel's manual from memory and found it consistent: hwmon temperatures in m°C (src/helper.rs:342; src/tune.rs:220), pwm 0-255 (helper.rs:222-224), pwmN_enable 0 = full speed and 1 = manual (helper.rs:212-214, 306), power1_cap in µW (tune.rs:279, 500), energy_uj in µJ with max_energy_range_uj wrap (helper.rs:379-390), power_limit_uw (tune.rs:831), cpufreq files in kHz (tune.rs:764, 853), no_turbo inverted against boost (tune.rs:747-750), MSR 0x198 bits 47:32 at 1/8192 V (tune.rs:966-968), 0x1B1 and 0x64F bit tables (tune.rs:933, 937-938). No PDH counters are in this area.
- What --fps-setup does (adds the account to Performance Log Users, src/fps.rs:359-389) and that the uninstaller never removes it (TESTING.md:509-511).
- A third Linux privilege path: drive formatting goes through UDisks2 and polkit via busctl, reusing `setup::with_agent` (src/format.rs:657-669). It is separate from the helper.
- The Windows updater's finishing step is a copy of the old cinder.exe (src/update.rs:728-739), so the code that completes an update is always the previous release's. On Linux the new version's own `--install` runs (update.rs:691-692).
- The helper's MSR reads have not been run on the real PC (SUPPORT_MATRIX.md:27, 140), and the NVIDIA task's setup and removal ran only in a VM without an NVIDIA card (SUPPORT_MATRIX.md:48).
- The tune guard never re-applies NVIDIA settings (src/tune.rs:590-592); the helper only runs the NVIDIA fan curve after the first apply (src/helper.rs:654-683).
- Uninstall asymmetry: Linux leaves GPU and CPU settings in force until reboot (src/setup.rs:229-253), while the Windows uninstaller actively restores the power plan, the AMD card and the NVIDIA cards (packaging/windows/cinder.iss:95-101; src/nvtask.rs:326-331).
- The status file also publishes per-core voltage and limit reasons every second (src/helper.rs:145), not only package power.
- The full test-report file list (src/diag.rs:254-264) and that Setup's full error text goes to cinder.log (src/setup.rs:403).
- The elevated and SYSTEM modes can be started by anyone who runs cinder.exe with those arguments; `tune_arg_ok` checks only the path's shape (drive letter, name, no `..`), not that the drive is local or whose file it is (src/nvtask.rs:43-52, 247-257).
- The daemon's single-instance mutex name can be taken by any program; the code falls back to the status file's freshness (src/nvtask.rs:349-355).
- CI details: the Rust toolchain floats on stable (build.yml:37-39, 70-72), the release job runs on ubuntu-latest (build.yml:106), the tag must match Cargo.toml (build.yml:31-36), and Dependabot covers GitHub actions only (.github/dependabot.yml).
- PawnIO is the route the plan names (RELEASE_PLAN.md:129-131); the report did not say that this is a third-party signed driver and not an in-house WDK build, which changes what CI would need.
- Not checked by me either: README.md, CHANGELOG.md, the bodies of AUDIT.md and BUGS.md (headings only), nvml.rs, packaging/linux/install.sh, and whether the windows-2022 runner image carries a WDK or Inno Setup.

## Parity of everything else


### What needs a kernel driver in this area
- **CPU throttle reasons (Thermal history).** Windows has firmware thermal zones only (`src/sys/windows.rs:718,954-955`; `src/sampler.rs:893-903`).
- **CPU-heat stop for stress tests**, plus the CPU part of **Total power** and the overlay's CPU rows (`windows.rs:981-985` is GPU only; `src/overlay.rs:57-63`).
- **DIMM temperatures.** Linux hwmon spd5118/jc42 (`src/sys/linux.rs:634,906`); no Windows reader.

Admin only: SATA SMART thresholds, whole-drive format, the FPS grant (once), NVIDIA writes. The rest is user mode.

### GPU monitoring
- **NVIDIA:** shared `nvidia_sample` (`src/sampler.rs:855-869`). No hotspot, memory temperature, fan RPM or per-process call (`src/nvml.rs:58-87,171`). mW to W is right (`nvml.rs:178-182`).
- **AMD on Linux:** amdgpu sysfs/hwmon (`linux.rs:377-398`, fan 436-439). m°C, Hz, µW, mV, bytes are scaled correctly. Limits are the card's own (`272-275`).
- **AMD on Windows:** D3DKMT first, then ADL PMLOG (`windows.rs:578-596,615-627`); usage and VRAM from PDH (`959-973`); fixed limits (`sampler.rs:796`, `windows.rs:976`). PMLOG ids 52-57 and 73 (`windows.rs:388-390`) have no checker in `tools/`.
- **Windows lacks:** power cap for AMD/Intel (`sampler.rs:864` only; Linux `linux.rs:390,419`), GPU PCIe link (Linux `914-920`; Windows reads only NVMe links, `windows.rs:754,1329-1361`), VBIOS and VRAM vendor (`windows.rs:775,777`; amdgpu files on Linux, `linux.rs:687-689`), asleep state (`linux.rs:368`; README.md:87-90).
- **Intel:** Linux has hwmon plus the user's own fdinfo render engine, no VRAM (`linux.rs:184-185,405-430`). Windows has IGCL readings (`src/igcl.rs:242-257`) plus PDH usage and VRAM: ahead.
- **Fallbacks:** Linux `Kind::Other` (`linux.rs:431-434`), Windows `Basic` D3DKMT (`windows.rs:609`).

### GPU tuning
- **AMD on Linux:** root helper writes sysfs (`src/tune.rs:466-543`): watts, max clocks, voltage offset, profile, Zero RPM, minimum PWM, curve. No minimum core clock (`tune.rs:240-241,305`). A guard re-applies drift every 10 s (`src/helper.rs:685-718`), but clocks and voltage stay at stock after a reset (`tune.rs:586-610`).
- **AMD on Windows:** in-process ADLX, after `ResetToFactory` (`src/sys/adlx.rs:554-614`, 571): power in percent (558), max/min core clock, VRAM clock, voltage, Zero RPM, curve. No profile or minimum PWM.
- **No re-apply on Windows:** applied at the first tick only (`sampler.rs:1017-1020`) and skipped when Cinder restarts in the same boot (`tune.rs:358`, `adlx.rs:870`). Other callers: Apply (`src/setup.rs:59`), uninstall (`src/main.rs:103`). Drift is shown, not fixed (`src/app.rs:148-169,985`).
- **Crash-hold** is shared (`tune.rs:353,368`).
- **NVIDIA:** shared `tune::nv_*` (`tune.rs:1269-1400`). Linux: root helper, once at start, unguarded (`helper.rs:556`, `tune.rs:590-592`). Windows: SYSTEM task that re-applies on file change and wake (`src/nvtask.rs:1-6,346,384-389`).
- **Intel:** none on either OS (`igcl.rs:2`).

### Health, storage, benchmark, format
- **Health:** shared judge and store (`src/health.rs:217,440`).
  - Linux: UDisks2's cache (`src/sys/linux/health.rs:114-156`), NVMe only with UDisks2 2.10+ (151-152), hwmon fallback (233-249), EDAC corrected/uncorrected per module (256-297).
  - Windows: unelevated IOCTLs including the NVMe log (`src/sys/windows/health.rs:91-110`), WHEA event 47 (148-160).
  - Windows gaps: SATA thresholds are admin-only (`health.rs:851`), power-on hours aren't lifted (847-860, a decode choice), no uncorrected or per-module errors (913-923).
- **Drive activity:** shared store (`src/storage.rs:1-5`). Linux `/sys/block/*/stat` (`linux.rs:900,1409-1435`); Windows PDH plus IOCTL_DISK_PERFORMANCE (`windows.rs:910-922`). Windows gaps: no hard-drive byte totals (918-920), drives 0-31 (1151-1153), empty `carry` (866-871).
- **Per-program I/O:** Linux `/proc/<pid>/io`, own programs, disk bytes; Windows all I/O (`src/procio.rs:1-4`).
- **Benchmark:** shared engine (`src/bench/engine.rs:1-2`), Target per OS (`linux/volumes.rs:314`, `windows/volumes.rs:86,122`). Only Windows blocks sleep (`src/bench.rs:744,758`).
- **Format:** Linux erases a whole drive through UDisks2 (`src/format.rs:1-4,17-21`). Windows opens SHFormatDrive for a drive's single letter (`format.rs:1050-1065,1144`).

### Games, sessions, overlay
- **Library:** shared; launcher set per OS (`src/games.rs:140-148`).
- **Sessions:** shared matching (`src/sessions.rs:733`); scanners duplicated (`linux/gameprocs.rs:11-15`, `windows/gameprocs.rs:16-30`).
- **FPS:** Windows ETW (`src/fps.rs:112-117`) after a one-time group grant (`fps.rs:5-6`). Linux records none (`sessions.rs:194`).
- **Overlay:** Linux writes MangoHud config (`src/overlay.rs:1-3`). Windows draws a click-through window that exclusive fullscreen covers (`src/hud.rs:1-7`): needs a hook, not a driver.

### Stress, VRR, network, processes, update, memory
- **Stress:** shared runner. Windows has no pinning (`src/stress/cpu.rs:216-221,240-243`); Linux has no sleep inhibit (`src/stress.rs:682-689`). The GPU load is OpenGL on Linux and Direct3D 12 on Windows; resets come from uevents or the event log (`src/stress/gpu.rs:49-51,201-274`).
- **VRR:** shared `diagnose` (`src/vrr.rs:1-6`). Linux: DRM properties plus KWin (`linux/drm.rs:1-3`). Windows: NVAPI and ADLX, plus Windows' own registry switch for every vendor (`windows/display.rs:29,37,40-56`); Intel's driver is blind.
- **Network:** Windows has no Wi-Fi signal (`src/net.rs:19-20`, `windows.rs:1521-1551`).
- **Processes:** Linux fdinfo for the user's own programs, no NVML (`src/procs.rs:136,160-171`). Windows PDH for all (`windows.rs:1406-1435`). Both divide CPU by `available_parallelism` (`procs.rs:104`, `windows.rs:1403`).
- **Update:** shared. Windows setup is per-user and unelevated (`packaging/windows/cinder.iss:18`, `src/update.rs:787-793`). The only elevated install path is NVIDIA setup (one prompt, `nvtask.rs:273-296`), which goes "Outdated" on every version (`nvtask.rs:73`).
- **Memory:** udev text on Linux (`linux.rs:1263-1292`), raw SMBIOS on Windows (`src/smbios.rs:7`).

### Parity table

| Feature | Linux | Windows | Shared code? | Gap | Kernel driver? |
|---|---|---|---|---|---|
| GPU monitoring: NVIDIA | NVML | NVML | yes | none | no |
| GPU monitoring: AMD | sysfs | D3DKMT + ADL + PDH | limit decode | Windows: power cap, PCIe link, VBIOS, own limits, asleep | no |
| GPU monitoring: Intel | hwmon + fdinfo | IGCL + PDH | no | Linux: VRAM, other users' load; Windows: power cap | no |
| GPU tuning: AMD | root helper + guard | ADLX in-app | checks, hold | Windows: re-apply, profile, minimum PWM; Linux: minimum clock | no |
| GPU tuning: NVIDIA | root helper, once | SYSTEM task, re-applies on wake | yes | Linux: re-apply after sleep | admin only |
| GPU tuning: Intel | none | none | — | both | no |
| Drive health | UDisks2 | IOCTLs | judge | Windows: SATA thresholds; Linux: NVMe on old UDisks2 | admin only |
| Memory errors | EDAC | WHEA 47 | tally | Windows: uncorrected, per module | no |
| Drive activity | `/sys/block` | PDH + IOCTL | store | Windows: hard-drive bytes, `carry` | no |
| Per-program I/O | own, disk bytes | all I/O | yes | definitions differ | no |
| Benchmark | O_DIRECT file | unbuffered file | engine | Linux: sleep inhibit | no |
| Format | whole drive | one lettered volume | no | Windows: whole or blank drive | admin only |
| Game library / detection | Steam, Heroic, Legendary | Steam, Epic, GOG, Xbox | yes | launcher sets differ | no |
| Session FPS | none | ETW | counting | Linux | no (Windows: admin once) |
| Overlay | MangoHud | own window | layout | Windows: exclusive fullscreen, CPU rows | hook; CPU rows yes |
| Stress | full | no CPU heat stop or pinning | runner | Windows: heat stop; Linux: sleep inhibit | yes (heat stop only) |
| VRR | DRM + KWin | NVAPI / ADLX + registry | yes | Windows: Intel; Linux: FPS | no |
| Network | sysfs | IP Helper | speed test | Windows: Wi-Fi signal | no |
| Processes | own-user GPU, no NVIDIA | all | struct only | Linux: NVIDIA, other users | no |
| Thermal history | counters + firmware | zones + GPU libraries | yes | Windows: CPU reasons | yes |
| Update | tarball | setup, unelevated | yes | no elevated update of components | admin only |
| Memory / SMBIOS | udev + DIMM temperatures | raw SMBIOS | no | Windows: DIMM temperatures | yes |

Not read line by line: page UI code (except `pages/tuning.rs:850-930`), `storage.rs`, `bench.rs` and `sessions.rs` internals, `edid.rs`, Wayland and Linux format bodies, the Linux update path. Nothing was built or run.

### Concerns after the second read

| Verdict | Kind | What | Where | Why |
|---|---|---|---|---|
| confirmed | doc-mismatch | SUPPORT_MATRIX says Windows reads the variable refresh setting only with an NVIDIA or AMD card, from its driver; code also reads Windows' own switch from the registry for every vendor. | SUPPORT_MATRIX.md:72 vs src/sys/windows/display.rs:28-29,37; src/vrr.rs:566 | Confirmed. The registry value is read before the vendor match and set on every monitor, Intel included. README.md:40 understates it the same way. |
| confirmed | minor | SUPPORT_MATRIX says Linux has no reliable way to count another program's frames, yet the Linux overlay offers FPS and frame-time rows that MangoHud counts inside the game; Cinder never reads them back. | SUPPORT_MATRIX.md:98 vs src/overlay.rs:27-28,53; src/sessions.rs:194 | Code facts hold: the rows exist and no MangoHud logging option is written anywhere in src. The doc sentence is still defensible, since MangoHud only counts in games started with it. It is a scoping note for parity, not a plain contradiction. |
| confirmed | minor | The per-process GPU % column means different things per OS: Windows takes a program's busiest single engine; Linux sums gfx, compute and render engine time across its clients, capped at 100. | src/sys/windows.rs:202-218,1415,1430 vs src/procs.rs:46,66-71,139 | Confirmed. The card-level usage differs too: Windows AMD/Intel is the busiest engine summed over all processes, Linux AMD is gpu_busy_percent, and Linux Intel is the render engine of the user's own processes only. |
| confirmed | minor | README says "On Windows there is no service", but NVIDIA tuning installs a permanent SYSTEM scheduled task, started at sign-in and every minute. | README.md:364 vs src/nvtask.rs:1-6,22-25,346 | Confirmed as wording: the same paragraph mentions the background task. It matters for the driver project that a privileged long-running component, set up through one prompt, already exists. |
| confirmed | minor | README says "Windows also shows each module's voltage", implying Linux does not; Linux reads it too whenever udev's value has a decimal point. | README.md:187 vs src/sys/linux.rs:1285-1286 | Literally true, but weak. The code's own comment says udev prints whole tenths as one digit (1.2 V becomes "1"), so Linux shows a voltage only for values such as 1.35 V. For most modules the README sentence is right. |
| confirmed | mislabel | The shared tune key `power_w` and `State.power_w` / `power_default` hold watts on Linux and a percentage on Windows. | src/tune.rs:238,303,500 vs src/sys/adlx.rs:509-510,558 | Confirmed. The Tuning page already switches the unit by OS, and the other-card check stops a tune.json moving between systems, but any new shared code that treats the field as watts misreads Windows. |
| confirmed | robustness | The Windows AMD tune is applied only once, at Cinder's first sampler tick; nothing re-applies it after a driver reset or sleep, and Linux has a guard that does. | src/sampler.rs:1017-1020; src/setup.rs:59; src/main.rs:103; src/helper.rs:685-718 | The single apply and the missing guard are confirmed. "Lost silently" is wrong: the shared status shows the tune as not applied. "Until the next start" is also wrong: a restart in the same boot leaves the card alone, so only Apply or the next boot restores it. |
| confirmed | wrong-reading | Windows per-process CPU share divides by `available_parallelism()`, which counts one processor group (64 at most), although `logical_processors()` exists for all groups. | src/sys/windows.rs:134-139,1403,1428 | Confirmed in code; the file's own comment and test state the limit. On a PC with more than 64 threads every program's share is overstated. The standard library's and sysinfo's behaviour are from memory. |
| new | doc-mismatch | README says an AMD tune on Windows "is applied when Cinder starts", but a start in the same boot as the last apply does nothing. | README.md:364 vs src/tune.rs:345-346,358; src/sys/adlx.rs:870 | After a driver reset or sleep dropped the tune, quitting and reopening Cinder does not bring it back, contrary to what the sentence suggests. Sleep counts as the same boot because uptime runs through it. |
| new | mislabel | Two more shared tune keys change meaning: `voltage_offset_mv` is an offset on Linux but the highest absolute voltage on RX 6000/7000 under Windows, and `sclk_max` is a clock on Linux but an offset on RX 9000 under Windows. The page tells them apart only by the sign of the range. | src/pages/tuning.rs:876-881,912-920; src/sys/adlx.rs:515-516,563-564; src/tune.rs:304,307,505 | Same hazard as power_w, and it reaches the crash-hold and drift code, which compare these values as plain integers. A parity layer or driver-side validation must carry the unit with the value. |
| uncertain | robustness | Windows marks AMD graphics as integrated only when the adapter's hybrid-integrated bit is set (or Intel on bus 0); Linux decides from the gpu_metrics format. ADLX tuning will pick integrated AMD graphics if they offer manual control and no discrete card does; Linux never tunes an APU. | src/sys/windows.rs:270,294,304-306; src/sys/adlx.rs:398-415 vs src/tune.rs:131-140,170; src/sys/linux.rs:164-168 | The code is as described, and bit 0x20 is D3DKMT_ADAPTERTYPE.HybridIntegrated (from memory). Whether an AMD APU alone on a PC sets that bit, and whether ADLX offers manual tuning for it, cannot be told from the repo. |
| new | robustness | NVIDIA tuning is re-applied after sleep and on file change on Windows, but applied once at helper start on Linux with no guard. | src/nvtask.rs:384-389 vs src/helper.rs:556,580; src/tune.rs:590-592 | Here the Linux reference is the weaker side. If the driver drops the power limit or offsets on resume, Linux keeps running without them until Apply or a helper restart; only the fan curve keeps stepping. |
| uncertain | robustness | The ADL PMLOG sensor numbers used for AMD throttling and board power on Windows (52-57 and 73) are not checked by anything in the repo. | src/sys/windows.rs:377-390,596; src/sampler.rs:877-884 | tools/ has checkers for the ADLX tables and the IGCL layout only. A wrong index would turn another sensor into throttle reasons or watts. I could not confirm these numbers from memory; the lower ids (1, 2, 8, 9, 14, 15, 20, 21, 23, 27) match what I recall of adl_defines.h. |
| new | wrong-reading | Linux per-process CPU share also divides by `available_parallelism()`, which on Linux follows the process's CPU affinity and cgroup CPU quota rather than the online CPUs. | src/procs.rs:104,139 | Started under taskset, or in a cgroup or container with a CPU quota, Cinder overstates every program's share. The Linux reference has the same class of bug as Windows. Standard-library behaviour is from memory. |

### Left out by the first read

- Per-program disk I/O (src/procio.rs:1-4): Linux reads /proc/<pid>/io for the user's own programs (real disk bytes); Windows uses GetProcessIoCounters (all of a program's I/O). Not mentioned at all.
- NVIDIA tune re-apply: the Windows task re-applies on wake and file change (src/nvtask.rs:384-389); the Linux helper applies once and its guard skips NVIDIA (src/tune.rs:590-592).
- Windows shows drift of the AMD tune through the shared tune_status (src/app.rs:148-169,985), and a same-boot restart does not re-apply it (src/tune.rs:358, src/sys/adlx.rs:870).
- ADLX apply runs ResetToFactory first, wiping anything set in AMD Software (src/sys/adlx.rs:571; README.md:364-365). Linux apply writes 'r' then 'c' to pp_od_clk_voltage instead (src/tune.rs:503-510).
- Linux has no minimum core clock control; Windows does (src/tune.rs:240-241).
- Generic GPU fallbacks: Linux Kind::Other reads hwmon temp1/power1 for nouveau, radeon and virtual cards (src/sys/linux.rs:431-434); Windows Basic reads D3DKMT temperature, fan and clocks for any card whose vendor library didn't load, and in safe mode (src/sys/windows.rs:548-556,609-627).
- Windows already reads PCIe link properties for NVMe drives (src/sys/windows.rs:754,1329-1361), so the missing GPU link needs no new privilege.
- Windows never shows a laptop's discrete card as asleep and keeps reading it, which may keep it powered (README.md:87-90); Linux leaves it asleep (src/sys/linux.rs:368-371).
- Overlay rows missing on Windows: CPU power, total power, graphics API version, Proton version, CPU temperature, game's memory (src/overlay.rs:57-63). The CPU ones need the kernel driver.
- GPU stress differences: OpenGL on Linux vs Direct3D 12 on Windows, reset detection by kernel uevents (Linux 6.14+) vs the event log, and different twin-card rules (src/stress/gpu.rs:49-61,201-274,463-506).
- Drive benchmark: only Windows keeps the PC awake (src/bench.rs:744-745,757-758); Linux follows encryption, LVM and RAID layers to the drive (src/sys/linux/volumes.rs:1-5).
- Linux drive health depends on UDisks2 2.10+ for NVMe and on busctl; Windows reads the NVMe log directly without elevation (src/sys/linux/health.rs:64-69,151-152; src/sys/windows/health.rs:91-98). A Linux-side gap, closable only with root.
- Display page beyond VRR: Windows adds HDR on/off, bits per colour and colour format (src/sys/windows/display.rs:104-114); Linux adds scale and the KWin setting (SUPPORT_MATRIX.md:72). Not compared.
- Network adapter lists differ: Linux lists only interfaces with a device behind them (src/sys/linux.rs:1614-1615); Windows lists every non-loopback adapter with a MAC, virtual ones included (src/sys/windows.rs:1528).
- The SYSTEM task's trust boundary, relevant to a driver design: it reads a user-writable tune.json, validates the path and clamps every value into the card's ranges (src/nvtask.rs:4-6,41-52; src/tune.rs:1289-1310).
- Not covered by either reader: src/edid.rs, the internals of storage.rs, bench.rs and sessions.rs, the Linux update and helper-refresh path, and page UI code.
