# Research for Windows hardware access

Gathered 2026-12-28 from public sources; each topic was re-checked by a second researcher who fetched the pages again. `[confirmed: …]` means the page was read that day; `[memory]` means it was not. Nothing here was tested on hardware. Register values were read through a page summarizer: compare them with the source files before writing them into code.

# Signing, installing and distributing a kernel driver

### Bottom line

Every route that loads with Secure Boot on needs a Hardware Developer Program account, which needs an EV certificate. Whether a private individual can get both is **open, not a confirmed "no"**: one accepted CA sells EV code signing to individuals with "no business entity required", but Microsoft's registration is written for organizations and its approval of an individual is unverified. The cheap route (attestation) is being closed for this driver class: on 2026-12-18 Microsoft announced non-PnP software drivers must move to HLK-tested WHCP signing in 2027-2028.

Source keys (all fetched this session):
- DSO = learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings (2026-04-14)
- HDC-Dec = techcommunity.microsoft.com/blog/hardware-dev-center/driver-certification-requirements-are-changing-attestation-signing-for-testing-w/4583417 (2026-12-18)
- XSIGN = techcommunity.microsoft.com/blog/windows-itpro-blog/advancing-windows-driver-security-removing-trust-for-the-cross-signed-driver-pro/4504818 (2026-03-26, upd. 2026-10-22)
- WDP = support.microsoft.com/en-US/Windows/Hardware/Drivers/the-windows-driver-policy
- REG = learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/hardware-program-register (2026-08-13)
- ATT = learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-attestation (2026-04-14)
- CHK = learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/driver-security-checklist (2025-03-26)

### 1. Signing routes with Secure Boot on

- **Baseline.** Since Windows 10 1607, new kernel drivers must be Dev Portal signed. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/install/kernel-mode-code-signing-policy--windows-vista-and-later-] That page (2025-07-18) still lists cross-signing exceptions and is outdated for 24H2+.
- **WHCP (HLK + dashboard).** Vista and later including Server; the only route to retail Windows Update. [confirmed: DSO]
- **Attestation.** Headed "for testing scenarios" / "for testing purposes only". Windows 10 Desktop and later; Server 2016+ does not accept it; no retail Windows Update; "not Windows Certified"; EV certificate required on the account. [confirmed: DSO]
- **Preproduction signing.** Loads with Secure Boot on only on devices provisioned to trust it. [confirmed: DSO]

2026 changes:
- **April 2026: cross-signed trust removed** on Windows 11 24H2/25H2/26H1 and Server 2025. Starts in evaluation mode; enforcement needs 250 hours (raised from 100 in June 2026) and 3 restarts on client (2 on Server) with no violations [confirmed: XSIGN], plus 30 calendar days; events 3076 (audited) and 3077 (blocked); allow list of reputable cross-signed drivers [confirmed: WDP].
  - Both pages describe the trusted set as WHCP-certified drivers plus the allow list and never mention attestation. Read literally that excludes attestation; treat as unresolved.
- **Field reports only:** forum users (Dec 2026) see attestation-signed drivers loading with no 3076/3077, one on a machine reporting enforcement; no Microsoft reply. [confirmed as forum reports: community.osr.com/t/attestation-signed-drivers-under-the-april-2026-windows-driver-policy-still-loading-for-anyone-in-enforcement-mode/60326] Microsoft confirms the attestation EKU OID ends in .5.1 versus .5 for HLK-certified [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-validate]; full OID 1.3.6.1.4.1.311.10.3.5.1 per forum/search snippet.
- **2026-12-18: attestation is testing-only.** [confirmed: HDC-Dec]
  - H2 2027: production drivers need HLK + WHCP (all partners). New accounts get no attestation by default; access requires describing the test scenario and a WHCP migration plan. New partners begin moving non-PnP software drivers (antivirus, minifilters, system utilities).
  - H1 2028: existing partners must finish that move.
  - Applies to new submissions; installed drivers are not revoked.
  - Client behaviour "to be announced"; enforcement will be introduced gradually.
  - Continued retail shipping of attestation drivers can lead to loss of attestation access.
  - Addresses OEMs/IHVs/ISVs only; nothing on individuals, open source, HLK cost or VM testing.
- **November 2025:** WHCP and attestation submissions are checked with `InfVerif /h /rulever 25h2` (post dated 2025-10-14). [confirmed: techcommunity.microsoft.com/t5/hardware-dev-center/driver-isolation-ruleset-changes-for-whcp-and-attestation/ba-p/4461580]

### 2. What a publisher needs

- **Registration:** EV certificate (for registration; submissions may be signed with any certificate registered to the account), Entra ID global admin (tenant can be created free), company details or D-U-N-S ("I don't have D-U-N-S" allows manual entry), a legal contact able to sign for the organization, and a business questionnaire. No fee is mentioned. [confirmed: REG; learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/code-signing-reqs] "No program fee" itself is [memory].
- **Accepted CAs:** Certum, DigiCert, GlobalSign, IdenTrust, Sectigo, SSL.com. [confirmed: code-signing-reqs page above, 2026-08-26]
- **Azure Trusted Signing not accepted** per an external-staff moderator (vendor contractor, not a Microsoft engineer), 2026-04-22. [confirmed: learn.microsoft.com/en-us/answers/questions/5866910/hardware-program-verification-using-azures-trusted]
- **Individual or company? Sources conflict.**
  - REG describes organizations only. [confirmed: REG]
  - SSL.com sells "Sole Proprietor EV Code Signing" for "individuals, sole proprietors, independent developers", "No business entity required", USD 359 for one year, and claims it gives Partner Center access and WHQL submission. Vendor claim; it warns some tokens may not meet Microsoft's requirements. [confirmed: ssl.com/products/software-integrity/code-signing/ev-sole-proprietor/]
  - SSL.com's own guide (2026-08-25) says EV entities must appear in a qualified business listing and that sole proprietors lacking government proof of existence need a notarized identity form as the remedy; it does not address persons with no business. [confirmed: ssl.com/guide/sole-proprietor-ev-application/]
  - Whether Microsoft's questionnaire approves an individual or one-person business: unverified.
- **Costs.** Certum EV: from EUR 359 (not 139); validity max 459 days from 2026-02-27. [confirmed: shop.certum.eu/certum-ev-code-sigining.html] CA/B Forum cap is 460 days from 2026-03-01 [search snippet]. Other CA prices (about USD 240-700/yr) are snippets only. WHCP adds an HLK controller plus test client [memory].
- **Open-source alternatives.** None found that obtains a Microsoft kernel signature for third parties [unverified negative]. Options: depend on an existing signed third-party driver; have a company with a dashboard account publish; ship no driver. One RGB tool's merge request (opened 2025-06-11, still shown as open) replaces WinRing0 with a driver using "signed binary modules" [confirmed: gitlab.com/CalcProgrammer1/OpenRGB/-/merge_requests/2885]; that driver's site calls it a "scriptable universal kernel driver" whose official edition is "digitally signed" but does not state the signing route [confirmed: pawnio.eu]. It faces the same 2027-2028 rule.

### 3. Memory Integrity (HVCI)

[confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/implement-hvci-compatible-code, 2025-03-25]
- NX opt-in; NonPagedPoolNx; no writable+executable sections; no dynamic code; no modifying executable memory; no data files loaded as executable; section alignment a multiple of 0x1000; IAT not in an executable section (`/MERGE` of `.rdata` into `.text`); MDL mappings with `MdlMappingNoExecute`.
- Checks: `verifier.exe /flags 0x02000000 /driver <driver.sys>`; HLK HyperVisor Code Integrity Readiness Test. BinSkim and the "Device Guard - Compliance Test" [confirmed: CHK]. Standalone readiness script [memory].

### 4. Blocklist and Defender

- **Blocklist:** on by default since the Windows 11 2022 update; also enforced with HVCI, Smart App Control or S mode; updated quarterly plus monthly servicing; criteria are kernel EoP vulnerabilities, malware/malware-signing certificates, and non-malicious behaviour that circumvents the security model; anyone can submit a driver. [confirmed: learn.microsoft.com/en-us/windows/security/application-security/application-control/app-control-for-business/design/microsoft-recommended-driver-block-rules, 2026-10-08]
- **WinRing0:** flagged as `VulnerableDriver:WinNT/Winring0`, CVE-2020-14979, "This detection is valid". [confirmed: support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0] The CVE record: any local user, even low integrity, can read/write arbitrary memory and reach SYSTEM by mapping `\Device\PhysicalMemory`. [confirmed: cveawg.mitre.org/api/cve/CVE-2020-14979] MSR/port exposure and the exact ACL defect are [memory].
- **Requirements:**
  - No arbitrary MSR read/write, port I/O, kernel/physical/device memory access or process termination; WHCP requires new submissions to comply; each MSR index and port must be constrained to an expected value or range in the driver. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/driver-security-dev-best-practices]
  - Strict SDDL, further restrict individual IOCTLs (`IoValidateDeviceIoControlAccess`); risk order SY, BA, LS, BU, AC; use `METHOD_BUFFERED` if unsure; copy user data to kernel memory before validating; CodeQL. [confirmed: CHK]
  - Non-WDM named device objects: `IoCreateDeviceSecure` with your own GUID. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/kernel/controlling-device-access]
  - KMDF: default `SDDL_DEVOBJ_SYS_ALL_ADM_ALL` when a name is assigned; always sets `FILE_DEVICE_SECURE_OPEN`; override with `WdfDeviceInitAssignSDDLString`. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/wdf/controlling-device-access-in-kmdf-drivers]
- **Design:** SYSTEM-only ACL, semantic IOCTLs, allowlists compiled into the driver. [inference]

### 5. Install mechanisms

- **Primitive driver** (Windows 10 1903+): complete `[Version]`, DCH-compliant, no `[Manufacturer]`, architecture-decorated `[DefaultInstall.NTamd64]`, no `[DefaultUninstall]` (except `LegacyUninstall=1`), DIRID 13, `DiInstallDriver`/`DiUninstallDriver`; uninstall reverses install; state maintained across OS upgrade. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/develop/creating-a-primitive-driver] HDC-Dec requires this packaging and the HLK "Software Devices" target. [confirmed: HDC-Dec]
- The pnputil reference does not mention primitive drivers; use the Di* APIs. [confirmed absence: learn.microsoft.com/en-us/windows-hardware/drivers/devtest/pnputil-command-syntax]
- **Root-enumerated device:** Microsoft's walkthrough uses `devcon install echo.inf root\ECHO`. [confirmed: ATT]
- **`sc create type= kernel`:** the dashboard appends an embedded Microsoft SHA-2 signature [confirmed: ATT]; loading this way [memory]. No Driver Store tracking.
- **Submission CAB:** `.sys`, INF, `.pdb`, and a `.cat` (listed as required; Microsoft regenerates it). [confirmed: ATT]
- **Updates:** install a higher-version package. [memory]

### 6. Test signing

`Bcdedit.exe -set TESTSIGNING ON` needs admin and a restart and shows "Test Mode". If it fails with the Secure Boot policy error, Secure Boot must be disabled. With HVCI the binary must still be test-signed. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/install/the-testsigning-boot-configuration-option] Developer machines only.

### 7. Frameworks, Rust, CI

- **KMDF** control device gives the secure defaults above; WDM needs `IoCreateDeviceSecure` by hand. [inference]
- **Rust:** README says early-stage, "not yet recommended for production use"; tested only with one eWDK and KMDF 1.33; recommends LLVM 17.0.6. [confirmed: github.com/microsoft/windows-drivers-rs] wdk-build 0.6.0 published 2026-10-26. [confirmed: crates.io/api/v1/crates/wdk-build] Microsoft promised WHCP and CodeQL guidance for Rust in Sept 2025; none found. [confirmed: techcommunity.microsoft.com/blog/WindowsDriverDev/towards-rust-in-windows-drivers/4449718]
- **Rust and signing:** attestation signs binaries, so Rust is possible [memory]. WHCP's Static Tools Logo test needs a CodeQL-derived DVL; instructions are `--language=cpp` only. [confirmed: learn.microsoft.com/en-us/windows-hardware/drivers/devtest/static-tools-and-codeql, 2026-06-05] C with KMDF is the safer choice; keep Rust in the service.
- **GitHub Actions:** `windows-2025` image 20261213 lists VS 2022 17.14, the WDK Visual Studio extension/component 10.0.26100.16, LLVM 20.1.8 and Rust; no standalone WDK kit is listed. [confirmed: raw.githubusercontent.com/actions/runner-images/main/images/windows/Windows2025-Readme.md] A CI driver build is plausible but untested.

Not checked: CA prices other than Certum and SSL.com, the HLK test list for software drivers, the third-party driver's signing route, and any free open-source signing programme's driver policy.

### Do not rely on yet

- Whether Microsoft will approve a private individual or one-person sole proprietorship for the Hardware Developer Program. One accepted CA markets EV to individuals with no business entity and claims Partner Center access, but that is a vendor claim and conflicts with the same CA's guide; Microsoft's page describes organizations only.
- Whether retail Windows will block attestation-signed drivers, and when. Microsoft says client behaviour is still being defined.
- Whether the April 2026 Windows Driver Policy in enforcement mode trusts attestation signatures. Microsoft's wording names only WHCP-certified drivers and the allow list; the only contrary evidence is three forum posts.
- That the Hardware Developer Program has no registration fee (no source found either way).
- EV certificate prices other than Certum (EUR 359) and the SSL.com sole-proprietor tier (USD 359 for one year); the 460-day CA/B Forum cap was seen only in search snippets.
- Which HLK tests apply to a primitive driver under 'Software Devices', and whether they can run in virtual machines without a physical lab.
- That an attestation-signed .sys loads when registered with 'sc create type= kernel' (memory only; only the embedded signature is confirmed).
- That pnputil can install or remove a primitive driver; the pnputil reference does not mention primitive drivers. Only DiInstallDriver, DiUninstallDriver and InstallHInfSection are confirmed.
- How a primitive driver is updated in place (higher-version package) and whether a reboot is needed (memory only).
- That WinRing0 exposed MSR and port IOCTLs to non-admin users and the exact device ACL defect; the CVE text confirms only arbitrary memory access via physical memory mapping from low integrity.
- That a Rust-built .sys passes attestation signing (memory) or can pass WHCP's Static Tools Logo test (no Rust guidance published).
- That the GitHub-hosted Windows runner can build a kernel driver as shipped: only the Visual Studio WDK extension/component is listed, not a standalone kit, and its LLVM is newer than the version the Rust driver crates recommend.
- The signing route (attestation or WHCP) of the existing third-party scriptable driver, whether it is HVCI compatible, and whether its maintainer will move to WHCP.
- That no foundation or service signs third-party open-source kernel drivers, and that the free open-source signing programme excludes drivers (negative from two searches only).
- The existence and current name of a standalone HVCI readiness script (memory only).
- The SYSTEM-only SDDL constant name for the device object (not checked this session).
- Which countries the sole-proprietor EV product is sold in, and whether its key-storage options satisfy Microsoft's requirements (the CA itself warns some tokens may not).

### Open questions

- Will Microsoft's business questionnaire approve an individual holding a sole-proprietor EV certificate, with no registered company? This is now the deciding question, since at least one accepted CA says it will issue EV to individuals.
- Will retail Windows clients block attestation-signed drivers, and when? The 2026-12-18 post says client behaviour is still being defined.
- Does the April 2026 Windows Driver Policy in enforcement mode officially trust attestation-signed drivers? Microsoft's pages name only WHCP-certified drivers and the allow list.
- From H2 2027, will a new account be granted attestation access for a free hobbyist utility, given the request must include a plan to move production drivers to WHCP?
- Which HLK tests apply to a primitive driver under 'Software Devices', and can they be run on virtual machines without a dedicated lab? Microsoft says classification guidance will be published before the transition.
- Will Microsoft publish a WHCP path for Rust drivers (CodeQL / Static Tools Logo) before H2 2027? It promised guidance in September 2025 and none was found.
- How is the existing third-party scriptable signed driver signed, and will its maintainer move to WHCP? This decides whether depending on it is a durable alternative to writing a driver.
- Does the hosted Windows runner actually contain the driver kit headers and libraries, or must the workflow install the WDK (or use the WDK NuGet packages) itself?
- What are the current EV prices and key-storage requirements at the CA the developer would actually use, in the developer's country?

# Existing hardware-access drivers and user-mode sources

### 0. Bottom line
Keep a user-mode baseline (EMI, GPU vendor APIs, ACPI zones) and make PawnIO the optional driver tier. An own driver remains the worst option for a hobbyist, but two reasons given earlier were overstated: EV certificates are not strictly organisation-only, and nothing found says attestation-signed drivers stop loading in 2026.

### 1. WinRing0
- **What:** released 2007, development ended 2010; gives user mode I/O port, MSR and PCI access. [confirmed: https://gamersnexus.net/features/insecure-code-vs-entire-rgb-industry-winring-0-driver-ft-wendell-level1-techs]
- **CVE-2020-14979** (published 2020-08-11): v1.2.0 lets any local user, including low-integrity processes, read and write arbitrary memory via `\Device\PhysicalMemory`, giving SYSTEM. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2020-14979] Missing device ACL as root cause is [memory].
- **March 2025:** Defender began quarantining it as `HackTool:Win32/Winring0`, hitting Fan Control, OpenRGB, Afterburner, LibreHardwareMonitor. [search snippets: https://it.slashdot.org/story/25/03/14/1351225/windows-defender-now-flags-winring0-driver-as-security-threat-breaking-multiple-pc-monitoring-tools] The GamersNexus article (2025-04-28) gives neither date nor detection name; it says the block then looked paused. [confirmed: GN URL]
- **Now:** Microsoft's undated support page calls `VulnerableDriver:WinNT/Winring0` "valid" and offers only an at-own-risk exclusion; it does not mention the kernel blocklist. [confirmed: https://support.microsoft.com/en-us/windows/security/threat-malware-protection/microsoft-defender-antivirus-alert-vulnerabledriver-winnt-winring0] Fan Control's old WinRing0 copy is flagged `Trojan:Win32/Vigorf.A` since "09/04/2025" (date format ambiguous). [confirmed: https://github.com/Rem0o/FanControl.Releases]
- **Kernel trust policy:** from the April 2026 update, Windows 11 24H2/25H2/26H1 and Server 2025 drop default trust for cross-signed drivers. Enforcement starts after 30 calendar days, 250 hours of use (raised from 100 in June 2026), 3 restarts and no violations; a would-be-blocked driver resets the count. WHCP-signed drivers and an allow list stay trusted; no per-driver exemption exists. [confirmed: https://techcommunity.microsoft.com/blog/windows-itpro-blog/advancing-windows-driver-security-removing-trust-for-the-cross-signed-driver-pro/4504818; https://support.microsoft.com/topic/ecd2a78c-750c-415d-93f2-e37302ce0443] Neither page mentions attestation-signed drivers; a reader question on that (2026-12-07) is unanswered. WinRing0 1.2.0 being cross-signed is [memory].

### 2. PawnIO
- **What:** a scriptable kernel driver running Pawn modules, published by one individual. Editions: Official (signed), Unrestricted, open source, custom-licensed. [confirmed: https://pawnio.eu/]
- **Licences:**
  - Driver source: GPL-2.0-or-later with an exception for programs that talk to it only through the device IOCTL interface. The exception excludes the Pawn interface, so modules must be licence-compatible; LGPL 2.1 recommended. [confirmed: https://github.com/namazso/PawnIO]
  - Official binaries: proprietary; "redistribution of installer is allowed", though the wiki recommends sending users to pawnio.eu. PawnIOLib source is LGPL 2.1. [confirmed: https://github.com/namazso/PawnIO.Modules/wiki/Using-PawnIO-Modules]
  - Modules: LGPL-2.1-or-later. [confirmed: https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/IntelMSR.p]
  - An MIT app using the IOCTL/PawnIOLib route is covered; exact LGPL duties for embedded module blobs were not checked.
- **Use:** read `InstallLocation` under the `PawnIO` uninstall key (fallback `%ProgramFiles%\PawnIO`), load PawnIOLib, then `pawnio_open` → `pawnio_load(blob)` → `pawnio_execute`. [confirmed: same wiki URL]
- **Own modules:** the official driver rejects unsigned modules; the Unrestricted edition is only test-signed and needs test signing mode plus a reboot. [confirmed: https://github.com/namazso/PawnIO.Modules/wiki/Getting-started-with-PawnIO] That this conflicts with Secure Boot is [memory]. The route is a pull request: LGPL 2.1, no vulnerabilities, nothing that defeats security measures, no caller lock-down, best-effort hardware checks, WinRing0-style access only, documented ioctls, datasheets. [confirmed: https://github.com/namazso/PawnIO.Modules/wiki/Contribution-guidelines]
- **Modules:** 28 `.p` files, including IntelMSR, AMDFamily0F/10/17, RyzenSMU, RadeonSMU, LpcIO, LpcACPIEC, LpcCrOSEC, LpcThinkpadEC, IsaBridgeEC, four Smbus modules, IntelMCHBAR, IntelPCHThermal, DellSMM, Nvidia, ARMMSR, ZhaoxinMSR, AMDReset, PcSpeaker. [confirmed: https://github.com/namazso/PawnIO.Modules] Releases run 0.1.0 (2025-05-18) to 0.2.12 (2026-11-17); 0.2.0 dropped any API stability promise. [confirmed: https://api.github.com/repos/namazso/PawnIO.Modules/releases?per_page=30]

| Module | Reads | Writes |
|---|---|---|
| IntelMSR | Allowlist of about 37 MSRs: thermal, RAPL, platform info, turbo ratios | 0x150, 0x601, 0x607, 0x608, 0x610, 0x1A2, 0x1A4, 0x1AD, 0x650, 0x620. Values unvalidated; x64 and Intel vendor check only |
| AMDFamily17 | Families 17h–1Ah; allowlisted MSRs, SMCA banks, SMN | P-state 0–7, HWCR, PMGT_MISC, C-state config, CPPC enable/request/status, perf event/counter, LS/IC/DC config. No SMN write |
| LpcIO | 0x2E/0x4E pairs, discovered 8-port blocks, 0x25C/0x25D | Same ports; 0xCF8–0xCFF denied |
| RyzenSMU | PM table, SMU version, range-checked SMU registers | Any one-byte SMU command ID with six unchecked arguments; range-checked register writes |

  [confirmed: IntelMSR.p URL; https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/AMDFamily17.p; https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/LpcIO.p; https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/RyzenSMU.p]
- **Security model:** admin-only by default (2.2.0 added a "not recommended" non-admin option). [confirmed: https://github.com/namazso/PawnIO.Setup/releases] Modules do not lock; callers should hold `Access_ISABUS.HTP.Method` and `Access_PCI`. [confirmed: module sources] Not every module is narrow: see RyzenSMU.
- **Issues:** no CVE or blocklisting found by search. 2.0.1 fixed an installer DLL hijack. [confirmed: releases URL] FACEIT blocked the driver's signer from September 2025; fixed in 2.1.0 (2026-02-12). The maintainer said an EV certificate needs an LLC or equivalent; the thread does not name the new signing route. [confirmed: https://github.com/namazso/PawnIO.Setup/issues/1]
- **Releases:** 2.0.0 2025-05-24, 2.0.1 2025-06-29 (ARM64 install fix), 2.1.0 2026-02-12, 2.2.0 2026-03-15 (Windows 10 RS5–19H2 BSOD fixes; silent mode returns `ERROR_SUCCESS_REBOOT_REQUIRED`). [confirmed: https://api.github.com/repos/namazso/PawnIO.Setup/releases]
- **HVCI:** no official statement. Users in the modules tracker describe running it with HVCI and Secure Boot on. [confirmed as user reports: https://api.github.com/search/issues?q=HVCI+user:namazso]
- **Adopters:** LibreHardwareMonitor's app includes a PawnIO installer and a driver chooser (PawnIO or "HAWK"). [confirmed: https://github.com/LibreHardwareMonitor/LibreHardwareMonitor] Fan Control V238+ ships a PawnIO build. [confirmed: FanControl URL] OpenRGB's SMBus-via-PawnIO merge request (2025-05-04) is a proof of concept with separate user install; merge status not seen. [confirmed: https://gitlab.com/CalcProgrammer1/OpenRGB/-/merge_requests/2833] HWiNFO: no migration evidence found.
- **Silent install:** `-install -silent` appears only on third-party packaging sites. [search snippet: https://community.chocolatey.org/packages/pawnio]

### 3. Other drivers and lessons
- **RTCore64 (CVE-2019-16098):** any authenticated user gets arbitrary memory, port and MSR read/write. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2019-16098]
- **CPU-Z (CVE-2017-15303):** arbitrary memory write via IOCTL before 1.43. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2017-15303]
- **Ryzen Master (CVE-2020-12928):** fixed in 2.2.0.1543. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2020-12928]
- **HWiNFO (CVE-2018-8061):** unprivileged physical memory read/write, driver ≤ 8.98. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2018-8061]
- **ThrottleStop (CVE-2025-7771):** two IOCTLs give physical memory read/write. [confirmed: https://cveawg.mitre.org/api/cve/CVE-2025-7771] Ransomware use of this and RTCore64 is [memory].
- **Core Temp (CVE-2026-109836, 2026-11-02):** weak IOCTL access control, physical memory read/write before v1.21. [confirmed: https://jvn.jp/en/jp/JVN23328936/]
- **Intel:** Power Gadget is discontinued; Intel points to PCM. [confirmed: https://www.intel.com/content/www/us/en/developer/archive/tools/power-gadget.html] PCM on Windows needs a self-built, test-signed `msr.sys` with testsigning on, or WinRing0. [confirmed: https://raw.githubusercontent.com/intel/pcm/master/doc/WINDOWS_HOWTO.md]
- **Mistakes:** generic primitives instead of fixed operations; device openable by non-admins; no value validation; signed binary usable anywhere.

### 4. User-mode sources
- **EMI:** cumulative picowatt-hours via interface `{45BD8344-7ED6-49cf-A440-C276C933B053}`; Windows 10+, v2 from 1809. [confirmed: https://learn.microsoft.com/en-us/windows-hardware/drivers/powermeter/energy-meter-interface] Windows 11 reports CPU RAPL data; Windows 10 only with hardware meters. [confirmed: https://bugzilla.mozilla.org/show_bug.cgi?id=1774844] AMD coverage, counter names and no-elevation access: unconfirmed.
- **Thermal zones:** Windows thermal zone temperatures are tenths of a kelvin. [confirmed: https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/ioctl-thermal-read-temperature] `MSAcpi_ThermalZoneTemperature` being a firmware zone, often static on desktops and needing elevation is [memory].
- **`Win32_Fan`:** `DesiredSpeed` is the requested speed; actual speed needs `CIM_Tachometer`; `SetSpeed` not implemented. [confirmed: https://learn.microsoft.com/en-us/windows/win32/cimwin32prov/win32-fan]
- **ASUS WMI:** 15 X399/X470/B450 boards; buggy BIOSes can stop fans or freeze readings, worse with polling. [confirmed: https://docs.kernel.org/hwmon/asus_wmi_sensors.html]

### 5. Comparison

| | Own driver | PawnIO | User-mode only |
|---|---|---|---|
| Security | You own every kernel bug | Admin-only, public source; some broad modules; one maintainer | No kernel surface |
| Cost | EV certificate (about $359/yr sole-proprietor offer [confirmed: https://www.ssl.com/products/software-integrity/code-signing/ev-sole-proprietor/]) plus HLK work | Zero | Zero |
| Signing | EV plus Hardware Developer Program registration written for organisations; attestation "for testing purposes only" [confirmed: https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/driver-signing-offerings; https://learn.microsoft.com/en-us/windows-hardware/drivers/dashboard/hardware-program-register] | None; own modules need upstream signature | None |
| Coverage | Anything | MSR, SMU, Super I/O, EC, SMBus, tuning writes | Package power, GPU, ACPI zones |
| Licence vs MIT | Free | IOCTL exception; LGPL blobs | None |
| Maintenance | Policy changes, blocklists, anti-cheat | Track releases; no API stability | Lowest |

Not checked: PawnIO's signing route, the blocklist XML, and whether attestation-signed drivers load under the enforced 2026 policy.

### Do not rely on yet

- Whether attestation-signed kernel drivers still load once the 2026 Windows Driver Policy is enforced. Microsoft's blog and support topic are silent; a reader question from 2026-12-07 is unanswered.
- How the official PawnIO driver has been signed since 2.1.0 (attestation, WHCP, or a partner's account). Its durability under the 2026 policy depends on this.
- PawnIO loading with Memory Integrity (HVCI) on. Only user reports in the issue tracker; no maintainer or Microsoft statement. Test on a real machine before relying on it.
- Whether WinRing0x64.sys is in the kernel vulnerable-driver blocklist, and that PawnIO is not. The blocklist XML was not inspected.
- EMI exposing RAPL package power on AMD CPUs, from which Windows 11 version, under which counter names, and without elevation. Only the Windows 11 Intel case has a (secondary) source.
- MSAcpi_ThermalZoneTemperature semantics beyond the unit: elevation requirement, desktop behaviour, and equivalence with the 'Thermal Zone Information' counter.
- PawnIO installer command-line flags (-install -silent, -uninstall -silent). Documented only by third-party packagers; one third-party FAQ claims the author wants explicit user installs.
- Whether an individual without a company can complete Hardware Developer Program registration using a sole-proprietor EV certificate. The CA page is a vendor claim; Microsoft's page assumes an organisation.
- Whether the 'for testing purposes only' attestation wording is new in 2026 or older. Archive fetch was blocked.
- Exact LGPL obligations for an MIT app that embeds signed PawnIO module blobs. Licence text not checked.
- Fan Control's install prompt and no-driver fallback behaviour; LibreHardwareMonitor's handling of install, uninstall and driver absence. Neither was read from a primary page.
- LibreHardwareMonitor's HAWK / BlackSharp.Driver: signer, licence, exposed surface. Only the README mention exists.
- WinRing0 1.2.0 being cross-signed and lacking a device ACL; real-world ransomware use of RTCore64 and ThrottleStop drivers; CVE-2018-8060. All memory or snippet only.
- Intel Power Gadget's October 2023 end date (search snippet only). HWiNFO, Intel XTU, PresentMon, Gigabyte and MSI WMI were not researched.
- OpenRGB shipping PawnIO support in a release. The merge request read is a proof of concept with unknown merge status.

### Open questions

- Do attestation-signed drivers remain trusted on retail Windows 11 after the Windows Driver Policy moves to enforcement? This decides both PawnIO's durability and any own-driver plan.
- What signing route and certificate does PawnIO use since 2.1.0, and does the driver load with HVCI on across Windows 10 22H2 and Windows 11 24H2/25H2/26H1?
- RyzenSMU accepts arbitrary one-byte SMU command IDs with unchecked arguments. Should the app's service refuse to load that module, or wrap it with its own command allowlist, given the 'no arbitrary access exposed to user mode' requirement?
- PawnIO's device is admin-only and modules cannot restrict callers, so any elevated process can use every loaded module. Is that acceptable, and should the app's service be the only component that opens the device?
- Modules 0.2.0 dropped API stability guarantees. Which module versions should the app pin, and how will it detect an incompatible installed PawnIO version?
- How long does upstream take to review and sign a contributed module, and would one with new write registers be accepted? Several 2026 pull requests for narrower write modules were closed unmerged or remain open.
- Should the app bundle the PawnIO installer (allowed by the wiki) or send users to pawnio.eu (the wiki's recommendation)?
- Does EMI give package power without elevation on the developer's own Intel and AMD test machines (check the 'Energy Meter' counter set and the EMI device interface)?
- Is WinRing0x64.sys in the current blocklist XML, or only detected by Defender?
- What is LibreHardwareMonitor's HAWK driver, and is it a second reusable option or a new risk?

# AMD processors

### Source keys (re-fetched 2026-12-28)
- K10 = https://raw.githubusercontent.com/torvalds/linux/master/drivers/hwmon/k10temp.c
- NODE = .../linux/master/arch/x86/kernel/amd_node.c
- MSRIDX = .../linux/master/arch/x86/include/asm/msr-index.h
- RAPL = .../linux/master/arch/x86/events/rapl.c
- AMDC = .../linux/master/arch/x86/kernel/cpu/amd.c
- CPUPOWER = .../linux/master/tools/power/cpupower/utils/helpers/amd.c
- ENERGY = https://www.kernel.org/doc/Documentation/hwmon/amd_energy.rst (stale: driver removed 2021)
- HSMPDOC = https://docs.kernel.org/arch/x86/amd_hsmp.html (docs version 7.4.0); HSMPH = .../linux/master/arch/x86/include/uapi/asm/amd_hsmp.h
- PSTATE = https://docs.kernel.org/admin-guide/pm/amd-pstate.html
- CB = https://raw.githubusercontent.com/coreboot/coreboot/main/src/ (soc/amd/common/block/cpu/svi2.c, svi3.c; soc/amd/phoenix/include/soc/msr.h; include/cpu/amd/msr.h)
- LHM = https://raw.githubusercontent.com/LibreHardwareMonitor/LibreHardwareMonitor/master/LibreHardwareMonitorLib/Hardware/Cpu/Amd17Cpu.cs (+ Hardware/Mutexes.cs)
- PAWN = https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/AMDFamily17.p
- RSMU = https://raw.githubusercontent.com/amkillam/ryzen_smu/master/smu.c ; RSMUDOC = .../docs/rsmu_commands.md
- ZSC = https://raw.githubusercontent.com/irusanov/ZenStates-Core/master/Hardware/Smu/Settings/Zen4Settings.cs and Zen3Settings.cs (repo is GPL-3.0)
- RADJ = https://raw.githubusercontent.com/FlyGoat/RyzenAdj/master/README.md

Every amd.com page timed out again (SDK page, bulletins, product pages). "snippet" = search-result text only.

### 1. Temperature
- SMN index 0x60 / data 0x64 on the root device; HSMP pair 0xC4/0xC8 [confirmed: NODE].
- 0x00059800: temp = bits 31:21 x 0.125 C; RANGE_SEL bit 19; TJ_SEL 17:16; subtract 49 C if bit 19 set or TJ_SEL == 3 [confirmed: K10, LHM].
- Tctl offsets, family 17h by name: 1600X/1700X/1800X 20 C, 2700X 10 C, Threadripper 19xx/29xx 27 C [confirmed: K10, LHM].
- CCD: 0x59800 + base + 4n; bits 10:0 x 0.125 - 49; valid bit 11 [confirmed: K10]. Bases and counts as the original report listed (0x154, 0x300, 0x308, 0x1F0) all re-confirmed, including 19h M60-7F and 1Ah M40-4F at 0x308 [confirmed: K10; LHM uses 0x59954 / 0x59B08 / 0x599F0].
- 1Ah M20/M50/M60/M70/M80/M90 have PCI IDs but no CCD case; the 1Ah switch has only M00-1F and M40-4F [confirmed: K10].
- Header says CCD data is not from datasheets [confirmed: K10].
- Error handling, corrected: amd_smn_read now turns an all-ones PCI error response into -ENODEV with value 0; the comment says a read can also legitimately return 0. k10temp's Tctl path zeroes the value on error instead of propagating it, and its comment notes all-ones would pass the valid bit [confirmed: NODE, K10]. Driver rule: reject 0 and 0xFFFFFFFF.
- No max/crit shown for Zen [confirmed: K10].
- Linux: one global smn_mutex; exclusive reservation of root config space, init aborts if it fails; debugfs (mode 0600) only with boot parameter amd_smn_debugfs_enable; write taints [confirmed: NODE]. 2018 change to the shared helper because direct access raced with EDAC and read the wrong die [snippet: patchwork.kernel.org/patch/10381565].
- Windows: LHM takes Global\Access_PCI; PawnIO only documents \BaseNamedObjects\Access_PCI and does not take it [confirmed: LHM Mutexes.cs, PAWN]. Firmware/SMM and AMD drivers ignoring it is [memory]. Index re-read after data read is a design inference, untested.

### 2. Power (RAPL)
- 0xC0010299 / 0xC001029A / 0xC001029B [confirmed: MSRIDX]. ESU = bits 12:8 [confirmed: RAPL]; default 16 = 2^-16 J; 32-bit accumulators, ~1 ms update, cleared at reset [confirmed: ENERGY]. Linux masks the package counter to 32 bits [confirmed: RAPL].
- Wrap corrected: 2^32 x 2^-16 J = 65.5 kJ = ~11 min at 100 W, ~4.6 min at 240 W on one package. ENERGY's 547.6 s figure is for a 240 W two-socket system, i.e. 120 W per socket [confirmed: ENERGY]. Sample at least every 60 s.
- Core counter is per physical core [confirmed: ENERGY].
- Availability: Linux matches X86_FEATURE_RAPL, set from CPUID 8000_0007 EDX bit 14 [confirmed: RAPL, AMDC]. Gate the allowlist on that bit.
- ENERGY is stale: the amd_energy driver (EPYC 17h M30 / 19h M01 only) was removed in 2021, commit 9049572fb145, after the CVE-2020-12912 restriction made it unusable [snippet: lore.kernel.org]. The side-channel point stands: do not serve high-rate energy to unprivileged clients.
- Accuracy ("modeled, under-reports"): the arXiv 2108.00808 abstract only promises a discussion of limitations; body not readable [memory].
- SoC power: no MSR; PM table only [memory].

### 3. Voltage and clocks
- 0xC0010063 status, 0xC0010064..6B defs [confirmed: MSRIDX]; 0xC0010061 limit [confirmed: CPUPOWER, CB msr.h; not in MSRIDX]. 17h/19h: FID 7:0, DID 13:8, VID 21:14, IddValue 29:22, IddDiv 31:30, En 63; 200*FID/DID MHz. 1Ah: FID 11:0, VID 21:14, FID*5 MHz [confirmed: CPUPOWER].
- 0xC0010293: FID 7:0 (11:0 on 1Ah), DID 13:8, VID 21:14; CurHwPstate 24:22 is only a comment in LHM [confirmed: LHM; address in PAWN]. Absent from MSRIDX and coreboot msr.h. AMD PPR text not read.
- VID: SVI2 1.55 V - 6.25 mV x VID, >= 0xF8 off (spec #48022, NDA); SVI3 0.245 V + 5 mV x VID, 0 off (spec #56413, NDA); 9th VID bit = PStateDef bit 32 on Phoenix [confirmed: CB]. Bit 32 on 1Ah and a 9th bit in 0xC0010293: unverified.
- LHM applies the SVI2 formula everywhere [confirmed: LHM]; likely wrong on AM5.
- VID is requested, not measured. SVI telemetry at SMN 0x5A000: TFN +0x8; planes +0xC/+0x10 (Zen/Zen+), +0x10/+0xC (models 71h, 21h, 61h, 44h), +0x14/+0x10 (31h); code reads bits 23:16 while its comment says the field is 24:16; forced off on 61h/44h as not working [confirmed: LHM]. Linux removed it in v5.11 (commit 0a4e668b5d52): undocumented, per-CPU, uncalibrated [snippet: lore.kernel.org]. ZenStates-Core reads SVI3 rails from the PM table instead [confirmed: .../Hardware/Svi3Hardware.cs].
- MPERF 0xE7, APERF 0xE8, IRPERF 0xC00000E9 [confirmed: MSRIDX]. Read-only aliases 0xC00000E7/E8 [confirmed: LHM, PAWN; not in MSRIDX].
- HWCR 0xC0010015: CpbDis 25, SmmLock 0, IRPERF_EN 30, CpuidUserDis 35 [confirmed: MSRIDX]. CPB = CPUID 8000_0007 EDX[9] [confirmed: .../arch/x86/kernel/cpu/scattered.c].
- CPPC 0xC00102B0..B5, field layout as reported [confirmed: MSRIDX]; new fields: CAP1 39:32 floor-perf count, REQ2 7:0 floor perf [confirmed: MSRIDX]. MSR CPPC only with X86_FEATURE_CPPC, otherwise shared memory [confirmed: PSTATE].

### 4. SMU mailbox and PM table (reverse-engineered)
- RSMU cmd/rsp/args: 0x3B10524/0x3B10570/0x3B10A40 (Matisse, Vermeer, Raphael, Granite Ridge, Castle Peak, Storm Peak, Milan, Chagall); 0x3B1051C/0x3B10568/0x3B10590 (Zen/Zen+); 0x3B10A20/0x3B10A80/0x3B10A88 (APUs to Strix Point/Halo) [confirmed: RSMU; ZSC agrees for Zen 4]. MP1 v11 0x3B10530/0x3B1057C/0x3B109C4; Strix MP1 differs [confirmed: RSMU].
- PM table (version / base / transfer): Matisse-Vermeer 0x08/0x06/0x05; Raphael, Granite Ridge, Storm Peak 0x05/0x04/0x03; Renoir-and-later APUs 0x06/0x66/0x65 (transfer arg 3, Cezanne 0); Raven/Picasso and Zen/Zen+ use other sequences [confirmed: RSMU].
- Sizes by version; 8 Matisse, 10 Vermeer, 15 Raphael, 2 Granite Ridge (0x620105 = 0x724, 0x620205 = 0x994), plus Strix Point, Strix Halo, Storm Peak; unknown versions rejected; refresh at most once per ms; two mutexes [confirmed: RSMU]. Krackan and Shimada Peak absent [confirmed: RSMU].
- LHM uses PM-table float indices 301/317/333/349 (power/voltage/temp/frequency) for versions 0x620205 and 0x621202 [confirmed: LHM]. Other offsets [memory].
- Tuning IDs, Matisse/Vermeer RSMU: PPT 0x53, TDC 0x54, EDC 0x55, scalar 0x58, OC on/off 0x5A/0x5B, all-core 0x5C, per-core 0x5D, VID 0x61; 0x5A also listed as SetPROCHOTStatus [confirmed: RSMUDOC].
- CORRECTION, Raphael: RSMUDOC only assumes the PPT/TDC/EDC IDs carry over. ZenStates-Core has Zen 4 RSMU fast limit (PPT) 0x56, TDC 0x57, EDC 0x58, scalar 0x5B, Tctl max 0x59, OC 0x5D/0x5E/0x5F/0x60, VID 0x61, boost limit get/set 0x6E/0x70 [confirmed: ZSC]. Sending 0x53-0x55 on Raphael runs something else.
- Curve Optimizer IDs now found: Zen 4 RSMU set core 0x6, set all 0x7, get 0xD5, Curve Shaper 0xA6/0x84; MP1 0x35/0x36 on Zen 3 and Zen 4 [confirmed: ZSC]. Zen 5 file not read. ZSC is GPL-3.0; do not copy code into an MIT project.
- Persistence: README says settings can be overwritten by power management and must be re-applied, suggests a Task Scheduler task, targets mobile [confirmed: RADJ]. "Lost at reboot" is [memory].
- AMD-sanctioned route: Ryzen Master Monitoring SDK 3.0.1.4971, file dated 02/12/2026, GetCPUParameters at most once per second [snippet: amd.com developer page]. Licence unread. Bulletins: SB-9004 (CVE-2024-21945/21946), SB-9020 published 2026-08-11 (CVE-2025-54512 installer DLL hijack, CVE-2026-0465 driver use-after-free); snippets give SDK fixes 3.0.1.4732 and 3.1.1.5478, the latter newer than the SDK the page lists [snippet: amd.com bulletins, conflict unresolved].
- OUTDATED in the original: HSMP is no longer EPYC-only. Kernel docs list Family 1Ah models 80h-8Fh and E0h-E3h client parts using a "Ryzen Master SMC" message set (HSMP_CLIENT_*) and telemetry table version 5, with field units in the AMD public PPR [confirmed: HSMPDOC]. The header lists IDs for metrics table (4-6), per-core/all-core PSM margin (7/8, get 0x1B), PPT limits, TDC 0x0A, EDC 0x0B, Tjmax 0x0C, OC 0x0E-0x12 [confirmed: HSMPH]. It does not cover Zen through Zen 5 desktop (1Ah M40-4F is not listed).

### 5. X3D and thermal limits
- Tjmax 9800X3D 95 C [snippet: AMD product page]; 7800X3D 89 C, 5800X3D 90 C [snippet: wccftech, secondary]. Verify before shipping a table.
- 5800X3D: no core OC; CO appeared per board/BIOS, AGESA attribution is forum-level [snippet]. 9800X3D unlocked, PBO/CO/Curve Shaper available [snippet: reviews, no AMD statement read]. 7000X3D [memory].
- PROCHOT: server HSMP_GET_PROC_HOT = 0x0B [confirmed: HSMPH]; the client message set has no PROCHOT read [confirmed: HSMPH]. No client MSR [memory]. Practical: Tctl against a per-model limit, or the PM-table limit on known versions.

### 6. Allowlist
MSR read-only: 0xC0010299-9B (only if CPUID 8000_0007 EDX[14]); 0xC0010293, 0xC0010063, 0xC0010061, 0xC0010064-6B; 0xC00000E7/E8; 0xC0010015 (return bit 25 only); 0xC00102B0-B5 (only if CPPC flag).

SMN read-only, fixed per family/model in the driver: 0x59800; CCD ranges from section 1 (none on 1Ah M20/50/60/70/80/90); optional AM4-only 0x5A008-0x5A014, labelled uncalibrated.

Do not copy PawnIO's module: SMN read address is unfiltered, family 17h-1Ah with no model check, writes allowed to HWCR, PStateDef, PMGT_MISC, CSTATE_CONFIG, CPPC enable/req/status, LS/IC/DC_CFG, EVNTSEL0/PERFCTR0; it has no SMN write ioctl [confirmed: PAWN].

PM table tier: three per-codename commands, driver maps the address, size from a known-version table. Medium risk.

Tuning writes by rising risk: (1) HWCR[25] masked, all cores, low; (2) EPP via Windows power plans, no driver write; (3) PPT/TDC/EDC with per-codename IDs and bounds, medium-high, IDs differ between Zen 3 and Zen 4; (4) Curve Optimizer, high; (5) PStateDef, OC mode, frequency/VID commands: exclude.


### Do not rely on yet

- AMD PPR/OSRR text for any register: MSR 0xC0010293 field layout (third-party code only), the 0xC00000E7/E8 read-only aliases, HWCR[25], RAPL MSR definitions, SMUTHM 0x59800. No amd.com page could be fetched.
- Whether MSR 0xC0010293 or the family 1Ah PStateDef carries a 9th VID bit on SVI3 parts; bit 32 is shown only for Phoenix in coreboot. Do not display a voltage derived from VID on AM5 until this is settled.
- Per-CCD temperature registers: Linux itself says they are not from datasheets; 1Ah M20/M50/M60/M70/M80/M90 have no mapping.
- SVI telemetry at SMN 0x5A000: undocumented, field width unclear (LHM comment says 24:16, code reads 23:16), not working on AM5.
- That firmware/SMM or AMD's Windows drivers touch the 0x60/0x64 pair, and that re-reading the index after the data read detects interleaving. Untested design inference.
- All SMU command IDs for Granite Ridge (Zen 5) and anything newer; Zen5Settings.cs was not read. Zen 4 IDs rest on one GPL-3.0 project, Zen 2/3 IDs on one community doc that is internally inconsistent.
- PM table field offsets for every version except the four per-core indices LHM uses for 0x620205/0x621202; the 0x60/0x64 offsets in ryzen_smu's smu.h.
- That SMU-applied limits are lost at reboot; the RyzenAdj README only says power management may overwrite them.
- Ryzen Master Monitoring SDK: version, date (02/12/2026 read as US-format 12 February 2026, unconfirmed), supported CPUs, licence and redistribution terms, and whether the listed 3.0.1.4971 build contains the CVE-2026-0465 driver fix that snippets attribute to SDK 3.1.1.5478.
- AMD bulletin details for SB-9004 and SB-9020 (fixed versions, dates) are snippet-level only.
- Tjmax values for 7800X3D (89 C) and 5800X3D (90 C) come from secondary sites; 9800X3D 95 C is a snippet of AMD's page. No per-model Tjmax table should ship from these.
- X3D Curve Optimizer history (5800X3D AGESA version, 7000X3D limits) is forum or press level.
- RAPL accuracy on Zen (modeled, under-reporting): the cited paper's body was not read.
- The HSMP client message set: which codenames 1Ah M80-8F / E0-E3 are, which mailbox they use, whether the PSM margin unit really is mV, and whether Windows can reach it. Read through a summarizer only.
- Every 'confirmed' constant was read through a fetch summarizer that was asked for verbatim lines; none was diffed byte-for-byte against the source file.

### Open questions

- Zen 4 PPT/TDC/EDC RSMU IDs differ between sources: ryzen_smu's doc assumes 0x53-0x55 carry over from Matisse, ZenStates-Core uses 0x56-0x58. Which is right per SMU version, and what do 0x53-0x55 do on Raphael?
- What are the Zen 5 (Granite Ridge, 1Ah M44) RSMU/MP1 IDs for PPT/TDC/EDC, Curve Optimizer and Curve Shaper? Zen5Settings.cs in ZenStates-Core was not read.
- The kernel now documents a 'Ryzen Master SMC' client message set for Family 1Ah models 80h-8Fh and E0h-E3h with telemetry table version 5 described in a public PPR. Which products are these, and does AMD publish an equivalent for 1Ah M40-4F or 19h M61?
- Does the Ryzen Master Monitoring SDK licence allow an MIT project to redistribute it or its driver, and is the SDK build on the developer page patched for CVE-2026-0465?
- Does MSR 0xC0010293 carry a 9th VID bit on SVI3 parts, and where is it on family 1Ah PStateDef?
- Which Windows kernel components and firmware paths use the 0x60/0x64 SMN pair, and is there any kernel-visible way to serialize against them?
- Is there any documented throttle or PROCHOT indicator on client Zen through Zen 5, or only Tctl against a per-model limit and the PM-table limit?
- ZenStates-Core is GPL-3.0 and ryzen_smu is GPL-2.0: is taking command IDs and table sizes as facts acceptable for an MIT project, or does it need independent derivation?
- PM table offsets for PPT/TDC/EDC, thermal limit and SoC power per version remain unchecked; ZenStates-Core's PowerTable.cs is the likely source.

# Intel processors

Web search and fetch were available; every [confirmed] below was read this session.

### Sources (keys)
- S1 coretemp: https://raw.githubusercontent.com/torvalds/linux/master/drivers/hwmon/coretemp.c
- S2 msr-index: https://raw.githubusercontent.com/torvalds/linux/master/arch/x86/include/asm/msr-index.h
- S3 RAPL MSR driver (now holds the bit masks and model table): https://raw.githubusercontent.com/torvalds/linux/master/drivers/powercap/intel_rapl_msr.c
- S4 RAPL common: https://raw.githubusercontent.com/torvalds/linux/master/drivers/powercap/intel_rapl_common.c
- S5 turbostat: https://raw.githubusercontent.com/torvalds/linux/master/tools/power/x86/turbostat/turbostat.c
- S6 intel_tcc: https://raw.githubusercontent.com/torvalds/linux/master/drivers/thermal/intel/intel_tcc.c
- S7 MMIO RAPL: https://raw.githubusercontent.com/torvalds/linux/master/drivers/thermal/intel/int340x_thermal/processor_thermal_rapl.c
- S8 Intel RAPL advisory (published 2026-10-08, updated 2026-11-03): https://www.intel.com/content/www/us/en/developer/articles/technical/software-security-guidance/advisory-guidance/running-average-power-limit-energy-reporting.html
- S9 Microsoft VBS resource protections (2024-09-05): https://learn.microsoft.com/en-us/windows-hardware/design/device-experiences/vbs-resource-protections
- S10 Intel Undervolt Protection (reviewed 2026-04-07): https://www.intel.com/content/www/us/en/support/articles/000094219/intel-nuc.html
- S11-N: OLD SDM edition mirror, page N: https://xem.github.io/minix86/manual/intel-x86-and-64-manual-vol3/o_fe12b1e2a880e0ce-N.html
- S12 CPUID: https://www.felixcloutier.com/x86/cpuid
- S13 Intel doc 795258 (2024-07-29): https://edc.intel.com/content/www/us/en/design/publications/14th-generation-core-processors-cfg-and-mem-registers/package-power-limit-package-rapl-limit-0-0-0-mchbar-pcu-offset-59a0/
- S14 https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-kesetsystemgroupaffinitythread (2025-08-20)
- S15 https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/wdm/nf-wdm-keipigenericcall (2024-02-22)

### 1. Temperature
- **0x19C (per core):** temp = TjMax - readout; valid only if bit 31 = 1; some CPUs clear it when too cold, so return "no data" [confirmed: S1, S6].
- **Readout width:** SDM says 22:16 [confirmed: S11-492]. Linux uses 7 bits for Skylake through Rocket Lake, 8 bits (23:16) for Tiger Lake, Alder Lake, Raptor Lake (incl. -S) and Gracemont, and 8 bits by default for unlisted models (Meteor, Arrow, Lunar, Panther Lake) [confirmed: S6]. coretemp always masks 0xFF, turbostat 0x7F [confirmed: S1, S5]. Copy the S6 table.
- **Status bits:** 0 thermal status (RO), 1 its log (R/WC0), 2 external PROCHOT#/FORCEPR#, 3 its log, 4 critical-temperature status [confirmed: S11-491]. Bit 5 is the critical-temperature LOG (sticky); that is coretemp's crit_alarm. 6/7 and 8/9 threshold status/log, 10 power-limit status, 11 its log (10/11 need CPUID.06H:EAX[4]), 30:27 resolution [confirmed: S11-492, S1, S2]. 12/13 current limit and 14/15 cross-domain limit [snippet only].
- **0x1B1 (package):** needs CPUID.06H:EAX[6]; bits 25/26 are DTT-ack/HFI flags [confirmed: S2, S12].
- **0x1A2:** TjMax = bits 23:16, fall back to 100 C if zero [confirmed: S1, S5]. TCC offset starts at bit 24 and bit 31 is a lock [confirmed: S6]; offset is only meaningful if PLATFORM_INFO (0xCE) bit 30 is set [confirmed: S5]. Width: 6 bits on client Skylake through Raptor Lake; for Meteor/Arrow Lake intel_tcc defaults to 7 bits but turbostat uses 6 — unresolved conflict [confirmed: S5, S6]. Bits 15:8 are undocumented [confirmed: S1].
- **CPUID.06H:** EAX[0] DTS, [1] turbo, [4] PLN, [6] package thermal, [7] HWP; ECX[0] APERF/MPERF [confirmed: S12]. No driver needed.
- **Linux coretemp:** cross-CPU read, 1 s cache, one sensor per physical core, no hybrid special-casing [confirmed: S1].
- **Windows driver:** pin with KeSetSystemGroupAffinityThread (immediate at IRQL <= APC_LEVEL), read, then KeRevertToUserGroupAffinityThread. The call returns nothing and silently leaves affinity unchanged for an invalid group/mask or inactive processor, so confirm the current processor before reading [confirmed: S14]. Do not poll with KeIpiGenericCall: it interrupts every processor at IPI_LEVEL [confirmed: S15]. Poll about 1 Hz; pinning wakes parked cores [memory].

### 2. Power (RAPL)
- **0x606:** power 1/2^bits(3:0) W, energy 1/2^bits(12:8) J, time 1/2^bits(19:16) s [confirmed: S3, S5, S11-498]. Read it; never hardcode. SDM default is 15.3 uJ; recent client parts report 61 uJ [memory].
- **Energy counters:** 32-bit, updated about every 1 ms [confirmed: S11-500, S8]. Wrap = 2^32 x unit / watts [confirmed: S5]; about 17 min at 250 W with 61 uJ, 4 min with 15.3 uJ (the old SDM quotes about 60 s). Sample at least every 30 s with unsigned 32-bit deltas.
- **Domains:** turbostat lists PKG, PP0, PP1, DRAM, PSys for Skylake through Arrow Lake [confirmed: S5]. No CPUID bit; Linux uses a model table [confirmed: S3]; probe with a fault-tolerant read. PSys reads 0 without board/BIOS support [confirmed: S11-1527].
- **Unit quirks:** Silvermont/Airmont use 2^n uJ and a different time-window encoding; Gracemont, Alder, Raptor, Meteor, Arrow Lake use standard decoding. Fixed 15.3 uJ DRAM and 1 J PSys units are server-only [confirmed: S3, S5].
- **Side channel:** CVE-2020-8694, CVE-2020-8695, CVE-2024-23984. Intel says there is no explicit use case for unprivileged RAPL access; Linux commit 949dd0104c49 made energy_uj root-only. Filtering covers 0x611, 0x639 and 0x612, turns on with SGX/TDX in most cases or via MSR 0xBC bit 0 (sticky until reset); filtered deviation is about 2-3% at 1 s, 5-15% at 100 ms [confirmed: S8].
- **Implication (my judgment):** device ACL SYSTEM/Administrators; the service gives unprivileged clients only watts averaged over >= 1 s. Never write 0xBC.

### 3. Limits and status
- **0x610:** PL1 14:0, enable 15, clamp 16, Tau1 23:17; PL2 46:32, enable 47, clamp 48, Tau2 55:49; lock 63 until reset. Tau = 2^Y x (1 + Z/4) x time unit, Y = 21:17, Z = 23:22 [confirmed: S3, S5, S11-499, S11-500].
- **0x614:** TDP 14:0, min 30:16, max 46:32, max window 53:48 [confirmed: S3, S5]. Often zero on client parts [memory].
- **MMIO copy (MCHBAR+0x59A0):** PL1, enable, clamp, Tau1, PL2, PL2 enable and lock 63 match the MSR, but bits 62:48 are reserved (no PL2 clamp or Tau2). The lock is "typically" set by BIOS at boot or Sx resume [confirmed: S13]. Linux offsets: units 0x5938, limit 0x59A0; 0x593C energy and 0x59B0 PL4 by array position [confirmed: S7]. "Lower of MSR and MMIO wins" and "EC/DTT rewrites MMIO": community only, no primary source found.
- **0x601:** Linux treats bits 12:0 as PL4 only on Ice Lake-L, Tiger Lake-L, Alder Lake, Gracemont, Raptor Lake/-P, Meteor Lake, Arrow Lake-H/U, Panther/Wildcat/Nova Lake; not Raptor Lake-S, desktop Arrow Lake or Lunar Lake [confirmed: S3]. Lock is bit 31 [confirmed: S5]. Elsewhere IccMax [memory]. Read-only.
- **Limit reasons:** 0x690 is the Haswell-era register; turbostat decodes it only there [confirmed: S2, S5]. 0x64F is the Skylake register, package scope [confirmed: S2, S11-1527]. Its layout is NOT turbostat's 0x690 naming: 0 PROCHOT, 1 thermal, 4 residency-state regulation, 5 running-average thermal limit, 6 VR thermal alert, 7 VR TDC, 8 "other" (electrical), 10 PL1, 11 PL2, 12 max turbo limit, 13 turbo transition attenuation; logs at +16 [confirmed: S11-1528, S11-1529; old edition, page extraction omitted the register name]. Later generations unverified; best-effort only.
- **0x1AD** turbo ratios, **0x650** secondary ratios (E-core [memory]), **0x1A0 bit 38** turbo disable [confirmed: S2, S12].

### 4. Voltage and clocks
- **0x198 bits 47:32:** value x 2^-13 V, "P-state core voltage", package scope, documented in the Sandy Bridge table of the old SDM (with a 37:32 typo) [confirmed: S11-1427]. Not verified for Skylake or later. "Requested VID, not measured" is interpretation [memory]. Label it "VID (requested)" and treat as best-effort.
- **Effective frequency:** base x delta-APERF / delta-MPERF per thread; CPUID.16H is display-only [confirmed: S12].
- **HWP:** 0x771 highest 7:0, guaranteed 15:8, most-efficient 23:16, lowest 31:24; 0x774 min 7:0, max 15:8, desired 23:16, EPP 31:24, window 41:32, package-control 42 [confirmed: S2, S12].
- **Hybrid:** CPUID.07H:EDX[15]; CPUID.1AH EAX[31:24] = 0x20 Atom, 0x40 Core [confirmed: S12]; query per logical CPU.

### 5. Tuning: first release
- **PL1/PL2/Tau1 via 0x610: yes, lower-only.** Values are volatile; reapply after resume; firmware may override through MMIO [memory].
- **0x601: no.** Model-dependent meaning.
- **0x150 voltage offset: no.** Undocumented [memory]. Undervolt Protection (12th gen+, default on) blocks runtime undervolting; Intel's table shows runtime undervolting possible only with both UVP and the hypervisor (VBS/HVCI) off [confirmed: S10; table alignment inferred]. Under VBS the hypervisor blocks unknown or risky MSRs and logs event 12550; no MSR is named [confirmed: S9].
- **Turbo ratio writes: no** [memory]. **Turbo disable / EPP:** use Windows power settings [memory].
- **TCC offset (0x1A2): later**, after the width conflict is settled.

### 6. Allowlist
Semantic IOCTLs only, never "read MSR x".

**Read, per logical CPU (pinned):** 0x19C, 0xE7, 0xE8, 0x198, 0x771, 0x774.

**Read, package:** 0x1B1, 0x1A2, 0xCE, 0x606, 0x610, 0x614, 0x611, 0x639, 0x641, 0x619, 0x64D, 0x64F, 0x1AD, 0x650, 0x601, 0x770, 0x1A0 (bit 38 only).

**Write: 0x610 only:**
1. Refuse if bit 63 is set; never set it.
2. Read-modify-write only bits 14:0, 23:17, 46:32; preserve everything else.
3. Upper bound = value captured at load; lower bound = POWER_INFO minimum if non-zero, else a fixed floor; PL2 >= PL1.
4. Tau <= POWER_INFO max window if non-zero and <= the boot value.
5. Units from 0x606; verify by read-back; restore on unload.
6. Gate on a tested model list; every access tolerates a fault.

Not checked: the current Intel SDM Vol 4 (only an old mirror); nothing tested on hardware. Risk: MSR-vs-MMIO precedence, 0x64F on post-Skylake parts and 0x198 voltage on modern parts are unproven.

### Do not rely on yet

- MSR (0x610) versus MMIO (MCHBAR+0x59A0) power-limit precedence ('lower wins') and runtime rewriting of the MMIO limit by EC/DTT: community sources only; no Intel or kernel document read states it.
- 0x64F bit layout on anything newer than Skylake (Alder/Raptor/Meteor/Arrow Lake) and whether Arrow Lake implements it at all: only an old SDM edition's Skylake table was read, and the page extraction omitted the register name on the bit-list pages.
- IA32_PERF_STATUS (0x198) bits 47:32 on Skylake and later, on E-cores and on Arrow Lake: SDM text found only in the Sandy Bridge table (package scope); 'requested VID, not measured' is interpretation.
- IA32_THERM_STATUS bits 12-15 (current limit, cross-domain limit): search snippets only.
- TCC offset field width on Meteor Lake / Arrow Lake: intel_tcc says 7 bits, turbostat says 6. Do not write the offset until resolved.
- Digital readout width (7 vs 8 bits) on Meteor/Arrow Lake: intel_tcc default 8, turbostat 7.
- Which allowlisted MSRs the Windows hypervisor blocks or filters under VBS/HVCI (Microsoft names none), including whether 0x610 writes succeed.
- MSR 0x150: that it is undocumented, and its exact lock/mitigation behaviour; Intel's SA-00289 does not name it.
- Typical RAPL energy unit (61 uJ) on recent client parts and whether PKG_POWER_INFO min/max/window fields are zero there: memory only.
- 0x601 meaning (IccMax) on models where Linux does not treat it as PL4: memory only.
- 0x650 as E-core ratio limits, and K-series/lock rules for turbo ratio writes: memory only.
- That PL1/PL2 written via 0x610 are lost on reboot/sleep and may be rewritten by firmware: memory only.
- That pinning a thread wakes parked cores on Windows, and that Windows power settings fully cover turbo-disable/EPP without MSR writes: memory only.
- The exact cell alignment of Intel's Undervolt Protection table (fetched text was flattened).
- Current Intel SDM Vol 3B/Vol 4 text for every SDM-derived fact: only a third-party mirror of an old edition was read.
- Nothing was tested on hardware.

### Open questions

- Which allowlisted MSRs does the Windows hypervisor block or filter with VBS/HVCI on? Needs an on-hardware test watching event 12550 for 0x610 writes, energy-status reads, 0x64F, 0x601 and 0x198.
- MSR vs MMIO power-limit precedence: is an MSR-only, lower-only v1 acceptable without ever mapping MCHBAR? If the MMIO limit must be shown, note its register lacks PL2 clamp and Tau2 fields (Intel doc 795258).
- 0x64F decoding: the Skylake SDM layout differs from turbostat's 0x690 names (bit 8 'other', bit 7 VR TDC, bits 4/5 different). Does it still hold on Alder Lake through Arrow Lake? Check the current SDM Vol 4 (doc 335592).
- TCC offset width (6 vs 7 bits) and readout width (7 vs 8 bits) on Meteor/Arrow Lake: which of intel_tcc or turbostat is right?
- Is 0x198 bits 47:32 populated and correctly scaled on Skylake+, E-cores and Arrow Lake, and is it package- or core-scope there? If package-scope, the per-CPU pinned read is unnecessary.
- Are PKG_POWER_INFO min/max/max-window non-zero on typical client parts? If zero, write bounds must come from the boot snapshot plus a chosen fixed floor.
- Windows Energy Meter Interface exists since Windows 10 (learn.microsoft.com/en-us/windows-hardware/drivers/powermeter/energy-meter-interface, 2025-07-18), but the page names no inbox processor/RAPL provider and no access-control rule. Does any system expose package energy through it, and to whom?
- What averaging interval is safe for giving power to an unprivileged UI? Intel only says 'privileged only'; >= 1 s is judgment, not a sourced threshold.
- Should v1 ever write IA32_THERM_STATUS / PACKAGE_THERM_STATUS to clear sticky log bits (R/WC0)? Recommended no, but then log bits reflect history since boot or since another tool cleared them.
- Model gating must use family+model, not model alone: Linux now lists Nova Lake alongside these parts and it is believed to use a non-6 family number (memory, not verified).

# Motherboard sensor chips and fan control

Tags: [confirmed: KEY] = re-read by the fact-checker this session (legend at end); [memory] = not confirmed; [inference] = deduction. Web fetch worked; nothing below is from memory unless tagged.

### 1. Chip families
- **Nuvoton NCT677x/679x (LPC).** IDs (mask 0xFFF8): 6775 0xB470, 6776 0xC330, 6779 0xC560, 6791 0xC800, 6792 0xC910, 6793 0xD120, 6795 0xD350, 6796 0xD420, 6797 0xD450, 6798 0xD428, 6799 0xD800 [confirmed: K1]. PWM channels: 6779 5; 6791-6795 6; 6796-6799 7 [confirmed: K2].
- **ID trap.** LHM maps 0xD8/rev 0x02 to NCT6799D (NCT6796D-S on two ASRock models) and 0xD8/rev 0x06 to NCT6701D, whose HWM device may be disabled and whose base may sit in 0x64/0x65 [confirmed: L1]. Linux's mask would call 0xD806 an NCT6799 [inference]. Match ID and revision exactly. NCT6701D is absent from the kernel doc [confirmed: D1].
- **NCT6683/6686/6687** 0xC730/0xD440/0xD590, mask 0xFFF0 [confirmed: K5]. NCT6687D and NCT6687D-R share ID 0xD592: LHM splits them by MSI board name (B840/B850/B860/X870/Z890), Linux by customer ID 0x20D [confirmed: L1, K5]. Doc boards: MSI B550...X870E, ASRock X570/X670E/B650/Z590 [confirmed: D3].
- **ITE.** LHM IDs: 8613/8625/8655/8665/8686/8688/8689/8696, IT8792E 0x8733, IT87952E 0x8695 [confirmed: L1]. Mainline now has IT8686E/8689E/87952E, not 8688/8665/8655/8696/8625 [confirmed: K4]. Out-of-tree fork is the superset: MMIO required for fan control on newer Gigabyte (Mar 2026); manual mode on all channels with workarounds, Gigabyte SMI, extra H2RAM fan channels (Aug 2026); MMIO bridge fixes (Nov 2026). Its Sep 2024 note about a separate Gigabyte fan chip that is readable but not settable is still present [confirmed: O1].
- **Fintek.** Doc ends at F71889/F81865; source also lists F81768D/F81866/F81966/F81968 [confirmed: D4, K6]. Rare on 2017+ consumer boards [memory].
- **ASUS.** 175 board names (UID ASUSWMI) plus 220 (UID AsusMbSwInterface) [confirmed: K1]. Some sensors (the doc lists VRM, T_Sensor, water flow, CPU_Opt among others) exist only in the EC [confirmed: D6].
- Vendor prevalence [memory].

### 2. Access protocol
- Config pairs 0x2E/0x2F, 0x4E/0x4F. Nuvoton: enter 0x87,0x87; exit 0xAA then reg 0x02 <- 0x02. Fintek: 0x87,0x87 / 0xAA. ITE: 0x87,0x01,0x55,0x55 (0x2E) or ...,0xAA (0x4E); exit reg 0x02 <- 0x02 [confirmed: K1, K6, K4].
- LDN select 0x07, ID 0x20/0x21, enable 0x30, base 0x60/0x61. HWM LDN: Nuvoton 0x0B, ITE 0x04, Fintek 0x04 (F71858 0x02); Fintek vendor 0x1934 at 0x23 [confirmed: K1, K4, K6].
- Runtime: index base+5, data base+6, base = value & ~7 [confirmed: K1, K4, K6]. Nuvoton reg = bank<<8|index, bank at index 0x4E, cached, invalidated on resume; NCT6791+ config reg 0x28 bit 0x10 must be cleared, again on resume [confirmed: K1, K3].
- ITE: LHM forces bank 0 (reg 0x06 bits 5-6) on IT8655E/8665E/8689E/8696E every update; four banks only on 8689E/8696E; vendor reg 0x58 in {0x90, 0x7F} [confirmed: L3].
- IT8790/8792(8795)/87952 are left in config mode by firmware; entering or exiting can hang the system. On Gigabyte AM4 the 0x4E chip must be in config mode before the first is touched. Linux reads the ID without the key first [confirmed: K4]. LHM does the same on 0x4E and un-hides chips behind an IT8883 eSPI bridge (ID 0x8883, reg 0x22 <- 0x80) [confirmed: L1].
- NCT668x: LDN 0x0B; window (base & ~7)+4: page +0, index +1, data +2; write 0xFF to page, then page, index, data; customer ID at 0x602 [confirmed: K5].
- LHM double-reads the base 1 ms apart, rejects < 0x100 or (base & 0xF007) != 0 [confirmed: L1].

### 3. RPM / temperature / voltage
| Chip | RPM | No signal |
|---|---|---|
| NCT6775F (0x630+2n) | 1350000/(count16 << div) | 0 or 0xFFFF -> 0 |
| NCT6776F | 1350000/count13 | 0x1FFF pattern or 0 -> 0 |
| NCT6779+ (0x4C0...) | register holds RPM (Linux); LHM: 13-bit count, < 0x15 invalid | >= 0x1FFF -> 0 |
| ITE 16-bit | 1350000/(count*2) | 0xFFFF -> 0; 0 invalid (LHM: <= 0x3F) |
| ITE 8-bit | 1350000/(val*div) | 255 -> 0; 0 invalid |
| Fintek | 1500000/count | exactly 366 rpm shown as 0 |
| NCT668x | direct 16-bit at 0x140+2n | 0 |
[confirmed: K2, K4, K6, K5, L2, L3]
- Stalled fan vs empty header: indistinguishable [inference].
- Nuvoton labels: SYSTIN, CPUTIN, AUXTINn, PECI Agent n, PCH_*, SB-TSI; TSIn generated at runtime [confirmed: K2]. Selector width "5 bits" [memory]. On ASUS NCT6776F boards ignore CPUTIN; CPU is PECI 0 / TSI 0 [confirmed: D1]. LHM: ~1285 per-board cases, fallback "Fan #N"/"Temperature #N", unknown voltages hidden [confirmed: L7].
- Voltages: Nuvoton 8 mV LSB, some inputs x2 [confirmed: K2]; ITE 12 mV, 11 mV (IT8625/8792/87952), 10.9 mV (IT8655/8665), 16 mV old [confirmed: L3]. NCT668x input order differs AMD vs Intel [confirmed: O2].

### 4. Fan control
- **Nuvoton**: mode regs 0x102/0x202/0x302/0x802/0x902/0xA02/0xB02, mode in bits 4-6 (0 manual, 1 thermal cruise, 2 speed cruise, 3 SF III on 6775 only, 4 SF IV); duty 0x109...0xB09; "off" = manual + 255; DC/PWM select reg 0x04 bit 0, channel 1 only on 6776+ [confirmed: K2, D1]. Linux keeps bits 0-3 and rewrites bits 4-7; LHM writes 0x00 [confirmed: K2, L2]. Follow Linux.
- **ITE**: 0x13 bits 0-2; control regs bit 7 = automatic; newer chips have 8-bit duty at 0x63,0x6B,0x73,0x7B,0xA3,0xAB, read-only in automatic; older chips 7-bit duty in the control reg [confirmed: K4, L3]. **Sources disagree on the control-register set**: mainline uses {0x15,0x16,0x17,0x1E,0x1F,0x92} for IT8613E/IT8622E and {…,0x7F,0xA7,0xAF} otherwise; LHM uses the alternate set for IT8665E/IT8625E and the default for IT8613E [confirmed: K4, L3]. BIOS polarity misconfiguration makes it87 disable PWM [confirmed: K4, D2]. LHM disables Gigabyte's own controller while writing and restores it [confirmed: L3].
- **NCT668x (changed in 2026 mainline)**: Linux now does manual control for MSI NCT6687D (customer 0x201/0x200/0x207), NCT6687D-R (0x20D), ASRock 0x164A, AMD 0x162B. Sequence: read engine status 0xCF8 (bit 3 phase, bit 4 invalid, bit 5 check done, bit 6 lock); wait idle; OR 0x80 into 0xA01; poll until open; write duty (0xA28+n, or 0x260+(n-10) for D-R system channels 10-15) and the manual bit (0xA00, or 0x80F); OR 0x40 into 0xA01; poll lock + check done; retry up to 3 times. Duty writes are refused outside manual mode. Resume re-applies manual mode because the BIOS may revert it [confirmed: K5]. The doc still says writes are disabled (stale) [confirmed: D3]. LHM's non-DR path is the bare 0x80/0x40 sequence with 50 ms sleeps [confirmed: L2]. Forcing the D-R layout on B650/B660/X670/Z690/Z790 makes system fans read 0 RPM [confirmed: O2].
- **Process death**: chip keeps the last manual duty [inference]. LHM restores every control on graceful Close() and on return to Default; a crash or kill restores nothing [confirmed: L7, L2]. Best precedent: nct6687d saves firmware state, restores on auto, unload, or expiry of a 1-300 s lease paused over suspend [confirmed: O2].
- **Guarantee design** [inference unless tagged]: driver saves mode+duty before first write; restores on release, on file cleanup (sent when the last handle to the file object closes [confirmed: M4, M5]; process kill closes handles [memory]), on lease-timer expiry, before sleep/shutdown. Service: STOP, PRESHUTDOWN, POWEREVENT; SHUTDOWN allows about 20 s, the handler must return within 30 s and must not block [confirmed: M3]. After resume re-detect, re-save, re-apply: nct6775 and it87 rewrite limits but not duty [confirmed: K1, K4]. A bugcheck restores nothing: enforce a duty floor and say so.

### 5. Concurrency
- Linux: request_muxed_region on the config pair; HWM window refused on ACPI resource conflict; overriding risks races and reboots [confirmed: K1, K4, O1].
- ASUS: listed boards go through WMI method WMBD (RSIO/WSIO/RHWM/WHWM), chip at 0x290 [confirmed: K1]. asus-ec-sensors takes the firmware AML mutex or ACPI global lock (800 ms), restores the previous bank, warns on non-zero bank [confirmed: K7]. X470-era ASUS WMI can stop or pin fans under frequent polling [confirmed: D5]. PawnIO notes the ASUS vendor driver holds a kernel mutex that user mode cannot take [confirmed: P1].
- Windows: Global\Access_ISABUS.HTP.Method (LHM; PawnIO comments) [confirmed: L4, P1]. Advisory; does not cover AML/SMM [inference]. LHM waits 10 ms (100 ms at detection), skips on failure, treats abandoned as acquired [confirmed: L1, L2, L4].
- Race outcomes [inference; K4 for ITE hangs].

### 6. LHM / PawnIO and a narrow interface
- PawnIO LpcIO: slot 0x2E/0x4E; find_bars scans LDN 0..0xFE regs 0x60/0x62 (two samples 1 ms apart, >= 0x100, & 0xFFF8, 0xCF8-0xCFF excluded); port I/O allowed for the config pair, 0x25C/0x25D and found 8-port windows; config registers unrestricted; no chip-ID check, no lock [confirmed: P1]. Narrower than WinRing0, not narrow [inference].
- LHM master lists PawnIO and HAWK backends; ILpcPort still has raw ReadPort/WritePort [confirmed: L5, L6]. HAWK's first release is 2026-12-04, after LHM's latest release v0.9.6 (2026-02-14), so HAWK is master-only [confirmed: G1; inference]. HAWK is MPL-2.0, exposes MSR/PCI/physical memory/ports; its README claims a bundled Microsoft-signed build; HVCI not stated [confirmed: H1].
- Microsoft: constrain port I/O to expected ports; strict SDDL (both updated 2025-03-26) [confirmed: M1, M2].
- **Proposed** [inference]: (1) DETECT in-driver with fixed keys, exact ID+revision allowlist, no config-space IOCTL. (2) HWM_READ(chip, reg16) under the driver lock, bank restored. (3) HWM_WRITE via per-chip tables: Nuvoton mode bits 4-7 (low nibble preserved) and duty; ITE 0x13 bits 0-2 plus the per-chip control/duty set. NCT668x: never expose 0xA01; the driver runs the whole handshake. (4) Lease with restore. (5) Service holds the ISA mutex per batch. Admin/SYSTEM SDDL.

### 7. Honest first-release scope
- Claim only the tested boards. Other boards of the same family: read-only, "untested", generic labels, voltages hidden.
- Fan control only on tested chips, opt-in, with floor, lease, restore.
- Read-only or refuse: ASUS boards in the WMI lists, any 0x4E chip, NCT668x, NCT6701D, IT8613E/8622E/8665E/8625E (register-set disagreement), newer Gigabyte (MMIO/SMI path), Fintek, unknown IDs.

Not checked: vendor datasheets; signing/HVCI status of PawnIO and HAWK; whether a kernel driver can take the ISA mutant or an AML mutex.

### Legend
K1-K7 https://raw.githubusercontent.com/torvalds/linux/master/drivers/hwmon/ {nct6775-platform.c, nct6775-core.c, nct6775.h, it87.c, nct6683.c, f71882fg.c, asus-ec-sensors.c}
D1-D6 https://docs.kernel.org/hwmon/ {nct6775, it87, nct6683, f71882fg, asus_wmi_sensors, asus_ec_sensors}.html
O1 https://raw.githubusercontent.com/frankcrawford/it87/master/README
O2 https://raw.githubusercontent.com/Fred78290/nct6687d/main/README.md
L1-L3 https://raw.githubusercontent.com/LibreHardwareMonitor/LibreHardwareMonitor/master/LibreHardwareMonitorLib/Hardware/Motherboard/Lpc/ {LpcIO.cs, Nct677X.cs, IT87XX.cs}
L4 .../LibreHardwareMonitorLib/Hardware/Mutexes.cs; L5 .../KernelDriver/ILpcPort.cs; L7 .../Hardware/Motherboard/SuperIOHardware.cs
L6 https://github.com/LibreHardwareMonitor/LibreHardwareMonitor
G1 https://api.github.com/repos/LibreHardwareMonitor/LibreHardwareMonitor/releases and https://api.github.com/repos/Blacktempel/BlackSharp.Driver/releases
P1 https://raw.githubusercontent.com/namazso/PawnIO.Modules/main/LpcIO.p
H1 https://github.com/Blacktempel/BlackSharp.Driver
M1 https://learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/driver-security-dev-best-practices
M2 https://learn.microsoft.com/en-us/windows-hardware/drivers/driversecurity/driver-security-checklist
M3 https://learn.microsoft.com/en-us/windows/win32/api/winsvc/nc-winsvc-lphandler_function_ex
M4 https://learn.microsoft.com/en-us/windows-hardware/drivers/wdf/framework-file-objects
M5 https://learn.microsoft.com/en-us/windows-hardware/drivers/kernel/irp-mj-cleanup

### Do not rely on yet

- No vendor datasheet (Nuvoton, ITE, Fintek) was read; every register address, bit position and formula comes from Linux or LibreHardwareMonitor source, which are reverse-engineered in places.
- That a Super I/O keeps the last manual duty indefinitely after the controlling process dies (inference only; must be measured on each test board).
- That Windows closes the device handle and delivers file cleanup to the driver when the service process crashes or is killed (general knowledge; the two Microsoft pages fetched only say cleanup follows the last handle close).
- Which ITE PWM control-register set is right for IT8613E: mainline Linux uses 0x15,0x16,0x17,0x1E,0x1F,0x92, LibreHardwareMonitor uses 0x15,0x16,0x17,0x7F,0xA7,0xAF. Do not ship a write allowlist for IT8613E/IT8622E/IT8665E/IT8625E without a board to test.
- NCT6701D handling (ID 0xD806, alternate base register 0x64/0x65, possibly disabled HWM device) is known only from LibreHardwareMonitor; Linux would treat the same ID as NCT6799.
- The NCT6687D-R configuration-phase handshake (status 0xCF8, mode 0x80F, command 0x260-0x265) is known only from recent Linux mainline and LibreHardwareMonitor code, not from vendor documentation; the kernel doc page still says writes are disabled.
- Whether the out-of-tree it87 Aug 2026 changes (Gigabyte SMI, H2RAM channels) fully remove the Sep 2024 'separate fan controller cannot be set' limitation; the README keeps both notes.
- Gigabyte MMIO/SMI fan-control path on newer boards: no register-level description was read, only the README summary.
- Whether writing bit 7 of the Nuvoton fan mode register (as Linux does) or zeroing bits 0-3 (as LibreHardwareMonitor does) has side effects on NCT6798/6799.
- Signing, attestation and HVCI/Memory Integrity status of PawnIO and of HAWK; 'Microsoft-signed' for HAWK is the repository's own statement.
- Whether HAWK's Windows IOCTL surface filters MSR, port, PCI and physical-memory access or is generic.
- The March 2025 date for Defender's WinRing0 detection and the list of tools that migrated to PawnIO (seen only in search summaries).
- All board-vendor prevalence statements.
- The claim that Nuvoton temperature sources are a 5-bit selector (label tables confirmed, field width not checked).
- Whether a Windows kernel driver or service can interoperate with the Global\Access_ISABUS.HTP.Method mutex in practice, and which third-party tools honour it in 2026 (only LibreHardwareMonitor and PawnIO module comments confirmed).
- Any way for a third-party Windows driver to serialise against firmware AML or SMM access to the Super I/O, or to call the ASUS WMBD methods; PawnIO's comment says the ASUS vendor driver holds a kernel mutex user mode cannot acquire.
- Firmware behaviour on the actual test boards across S3, hibernate and Modern Standby (Linux nct6683 notes the BIOS may switch fans back to automatic on resume).

### Open questions

- Can a kernel driver safely open and wait on the named mutant \BaseNamedObjects\Access_ISABUS.HTP.Method, or should only the user-mode service take it around each batch, and which current tools (HWiNFO, AIDA64, vendor utilities) honour it?
- Is there any supported Windows mechanism for a third-party driver to take a firmware AML mutex or the ACPI global lock, or to evaluate the ASUS WMBD RSIO/WSIO/RHWM/WHWM methods, so ASUS boards could be supported without racing the firmware?
- Given that NCT6701D (0xD806) and NCT6799D (0xD802) differ only in the revision byte and NCT6687D and NCT6687D-R share 0xD592, what exact identification rule should the driver use: ID plus revision plus NCT668x customer ID at 0x602, with board-name matching kept out of the kernel?
- For NCT668x, should the driver implement the full Linux configuration-phase handshake (0xCF8 polling, retry up to 3 times) internally and expose only 'set manual duty' and 'return to automatic', and is that in scope for a first release without an MSI test board?
- Which ITE control-register table is correct for IT8613E and IT8622E, Linux's or LibreHardwareMonitor's?
- Do the two physical test boards reset fan mode or duty in firmware on S3 resume, hibernate and Modern Standby, and does their AML or SMM touch the bank register or HWM index port at runtime?
- Does zeroing the low nibble of the Nuvoton fan mode register (LibreHardwareMonitor behaviour) change tolerance behaviour when the original mode is restored, and is bit 7 of that register safe to clear on NCT6798/6799?
- What are the real signing and HVCI properties of PawnIO's official build and of HAWK, and does HAWK constrain its MSR, port, PCI and physical-memory IOCTLs?
- Can a stalled fan be distinguished from an unpopulated header on any supported chip, for example through NCT668x fan status registers 0x17C-0x17F?
- Does the out-of-tree it87 Gigabyte SMI/MMIO path have any Windows-usable equivalent, or must newer Gigabyte boards stay read-only?
