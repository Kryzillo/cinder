# Windows hardware access: signing and distribution

For Cinder Beta 0.21.0 pre-release 1, written 2026-12-28.

## What is signed, and what is not

| Part | Signed? | Who makes and gives it out |
|---|---|---|
| The PawnIO driver | Yes, by its author's account: its site calls the official edition digitally signed. Cinder relies on that; it has not been tried on a PC from here. | Its author, from https://pawnio.eu/. The user installs it, or Cinder's setup program downloads it when its box is ticked. Not part of Cinder's downloads. |
| The three PawnIO modules (IntelMSR, AMDFamily17, LpcIO) | Yes, by PawnIO's author. The official driver checks the signature when a module is loaded and runs no others. | Built into Cinder's Windows `cinder.exe`, unchanged, from PawnIO.Modules release 0.2.12. |
| `cinder.exe`, Cinder's setup program, and the service's copy of `cinder.exe` | **No.** Cinder's downloads are not code-signed. | Cinder's releases page. |
| A kernel driver of Cinder's own | There is none. Cinder ships no driver, signed, test-signed or unsigned. | |

What follows from `cinder.exe` not being signed:

- Windows' permission prompt for **Set up…**, **Update…** and **Remove** shows an unknown publisher (`install.md`).
- Windows may warn about the download itself ("Windows protected your PC"), as before this version.
- [release-signing.md](../release-signing.md) has how the downloads are to be signed. It is prepared, not in use.

Two things about PawnIO's signature are not known (`research.md`, "Do not rely on yet"): which of Microsoft's signing
routes its author has used since PawnIO 2.1.0, and so how long that signature stays accepted under the rules
Microsoft announced for 2027 and 2028; and whether the driver loads with Memory Integrity on everywhere: it did in the one virtual machine it was tried
in (`testing.md`, "Results"), and beyond that there are only users' reports.

## How the modules get into a release build

1. **The script.** `packaging/windows/pawnio-modules.ps1` downloads
   `https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip`. Before anything is
   unpacked the archive must be exactly 83,556 bytes and have the SHA-256
   `09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d`; otherwise the script stops. It then takes
   exactly three files out of it, by name, `IntelMSR.bin`, `AMDFamily17.bin` and `LpcIO.bin`, each of which must be
   there once and not be empty, into `assets/pawnio`.
2. **CI.** The Windows job of `.github/workflows/build.yml` runs that script in its step "PawnIO modules", before
   the tests and the build. The release files come from that job.
3. **The build.** `build.rs` looks for all three files. Only when all three are there does it switch on
   `pawnio_modules`, and `src/hw/pawnio.rs` then builds the files into `cinder.exe` as they are (`BLOBS`).
4. **Not in the repository.** `.gitignore` keeps `assets/pawnio/*.bin` out. Only the license text
   (`assets/pawnio/LGPL-2.1.txt`) is kept there.
5. **A test** (`src/hw/pawnio.rs`, `the_modules_are_fetched_by_release_size_and_hash_before_the_build`) holds the
   script to its address, size, checksum and three file names, to making both checks before anything is unpacked,
   and CI to running the script before it builds; it also checks that the files stay out of the repository.

**A build without them** (the script was not run, or a file is missing) still builds and runs. Its hardware service
writes "This build of Cinder has no PawnIO modules." (`service::NO_MODULES`) and reads nothing; the Settings card
shows that sentence. Linux builds never contain the modules' use: the service is Windows-only code.

What the checksum does and does not give: it pins the one archive that was looked at when the numbers were written
down, so a different file under the same address is refused. It does not show that the signed files in the archive
were built from the source at that tag; that was not compared. PawnIO checks each module's signature itself.

## The modules' license (LGPL-2.1-or-later), and how it is met

The modules are under the GNU Lesser General Public License, version 2.1 or later. Cinder is MIT. What Cinder does
about it:

- **Unchanged.** The three files are built in exactly as their release has them. (They have to be: the driver runs
  only what its author signed.)
- **Notice and license text.** `THIRD-PARTY-LICENSES.txt` has a section for them that names the modules, their
  authors and the version, says they are under the LGPL, and carries the license's full text
  (`assets/pawnio/LGPL-2.1.txt`). `tools/licenses.py` writes that section, and CI fails if the file is not current.
  The file is in the setup program and in the portable zip (`packaging/windows/cinder.iss`,
  `packaging/windows/package.ps1`).
- **Where the source is.** The same section gives the source of exactly that version:
  https://github.com/namazso/PawnIO.Modules/tree/0.2.12 , and the release:
  https://github.com/namazso/PawnIO.Modules/releases/tag/0.2.12 .
- **Not linked.** Cinder's own code is not combined with the modules. The service hands each file to the PawnIO
  driver, which runs it. Cinder's code stays under MIT.

This is the implementer's reading of the license, not legal advice; `research.md` notes that the exact duties for
module files built into an MIT program were not checked. One point to know: Cinder points to the source at its
authors' repository and does not keep a copy. If that repository went away, Cinder would have to offer the source
of version 0.2.12 itself.

## Why PawnIO is not bundled

Cinder's downloads don't contain PawnIO's installer. The user gets it from pawnio.eu, or leaves its box ticked in Cinder's setup
program (since Beta 0.22.0), which downloads version 2.2.0, unchanged, from its author's releases on GitHub.

- The owner's rule is that a driver is never installed silently, and that it is clear why it is needed. So the box
  names PawnIO and says what it is for, and a silent run of the setup program leaves it out. It is ticked at first (the
  owner's choice): most people wouldn't know the name, and would miss the readings it is for.
- The file must have the SHA-256 noted in `src/extras.rs`, which is checked after the download and again before it is run. A
  newer PawnIO means a new Cinder version with its checksum.
- PawnIO's own documentation recommends sending users to pawnio.eu, though its author allows the unchanged
  installer to be passed on (`research.md`).
- PawnIO stays the user's to update and remove; other programs on the PC may use it too.
- PawnIO's official installer comes under its author's own terms, not an open-source license. Cinder's downloads
  stay what `LICENSE` and `THIRD-PARTY-LICENSES.txt` describe.

## Windows' protections

Cinder never switches a Windows protection off, and never asks the user to:

- not Secure Boot,
- not Memory Integrity (core isolation),
- not driver signature enforcement (no test-signing mode),
- not the vulnerable-driver blocklist, Smart App Control or Defender.

Nothing in this work needs any of them off. If Windows refuses to load PawnIO on a PC, the service says so in its
status file, the Settings card shows the sentence, and Cinder reads nothing through the driver. The answer to that
is a bug report, not a switch.

The "unrestricted" edition of PawnIO, which runs unsigned modules, is only test-signed and is for developers. Cinder
does not use it and nobody should install it for Cinder.

## What a driver of Cinder's own would have needed

From `research.md`, gathered 2026-12-28 from the pages it names. Its caveats are kept here; where it says a point is
open, it is open.

- **Every route that loads with Secure Boot on needs a Microsoft Hardware Developer Program account, and that needs
  an EV code-signing certificate.** Whether a private person can get both is open, not a confirmed "no": one
  certificate seller offers EV certificates to individuals (about USD 359 a year, the seller's own claim), but
  Microsoft's registration is written for organizations and its approval of an individual is unverified. Another
  seller's EV certificate starts at EUR 359. Azure Trusted Signing is not accepted for this, by a moderator's
  answer of 2026-04-22.
- **The cheaper route, attestation signing, is being closed.** Microsoft's own page calls it "for testing purposes
  only" (page dated 2026-04-14). On 2026-12-18 Microsoft announced that this kind of driver has to move to
  lab-tested certification (HLK tests, WHCP): new partners from the second half of 2027, existing partners by the
  first half of 2028. It applies to new submissions; drivers already installed are not revoked; how Windows itself
  will behave is "to be announced".
- **Old-style cross-signed drivers lost their trust in April 2026** on current Windows 11, after an evaluation
  period on each PC.
- **Lab certification** needs a set-up of test machines running Microsoft's test kit (this last point is from
  memory in `research.md`, not from a page).
- **Memory Integrity** puts its own requirements on how the driver is built. Microsoft's rules for new drivers
  forbid free access to processor registers, ports or memory: every register and port has to be held to an expected
  value or range inside the driver. A driver that breaks Windows' security model can be put on Windows' blocklist.
- **Test signing** needs Windows' test mode switched on, and Secure Boot off where Windows says so. It is for a
  developer's own PC only. The owner's rules forbid shipping anything that needs it.
- **Writing it in Rust**: Microsoft's own driver crates are marked "not yet recommended for production use".

Why it was not chosen: the owner decided on PawnIO. The research supports that: an own driver needs a certificate
and an account a hobby project may not get, costs money every year, has to pass lab tests from 2027 on, and would be
new kernel code written by people who have no Windows PC with real sensors to try it on. PawnIO exists, is signed,
is used by other monitoring programs, and keeps Cinder's own code out of the kernel entirely.

What that choice costs is in `limits.md`: Cinder depends on someone else's driver, its signature and its future.

---

Checked against: `packaging/windows/pawnio-modules.ps1`, `.github/workflows/build.yml` (step "PawnIO modules"),
`build.rs`, `.gitignore`, `src/hw/pawnio.rs` (`BLOBS` and its test of the pinned values), `src/hw/service.rs`
(`NO_MODULES`), `tools/licenses.py` (`PAWNIO`), `THIRD-PARTY-LICENSES.txt`, `packaging/windows/cinder.iss`,
`packaging/windows/package.ps1`, and `docs/windows-driver/research.md` for everything about Microsoft's rules and
PawnIO's own terms.
