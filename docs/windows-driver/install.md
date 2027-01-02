# Hardware sensors on Windows: setting up, updating and removing

For Cinder Beta 0.21.2. This page is for people who use Cinder on Windows.

Windows does not let an ordinary program read the processor's temperature and power, or the speeds of the case fans.
It gives them only to a kernel driver. Since Beta 0.21.0 Cinder can read them through one, if you want it to:

- **Processor**: temperature (the whole processor's, and each core's on Intel), power, and on Intel also the power
  limits the processor holds, what is holding the processor back, and the voltage each core requests.
- **Motherboard** (experimental, switched on separately): fan speeds, temperatures and voltages from the board's
  sensor chip.
- **Case fan control** (in beta, switched on separately): fixed speeds and curves on boards with a Nuvoton chip.

Two things are needed: the **PawnIO** driver and **Cinder's hardware service**. Cinder's setup program installs both
unless you untick **Show processor temperature and power** (since Beta 0.22.0). Or install PawnIO yourself and set up the service
with one click. Without them Cinder works as before, and the pages
say what is missing.

**Please read this first:** on real Windows PCs only the processor readings of one Intel laptop and one Ryzen desktop, and that
desktop's motherboard chip (ITE IT8688E), have run. Everything else was written from public documentation and other programs' source, and tested against simulated hardware only. It
sets case fan speeds only once you turn that on, and never a power limit or voltage. If you try it, a test report is very welcome, whether it worked or not (see
"What to send in a bug report").

## What PawnIO is, and where to get it

PawnIO is a small kernel driver made by someone else (its author goes by namazso), for programs that read hardware
sensors. Other monitoring programs use it too. Its official edition is signed, so that Windows can load it without
any of its protections being switched off.

- Get it from its own site: **https://pawnio.eu/**. In Cinder, **Settings → Hardware sensors → Get PawnIO…** opens
  that page in your browser.
- Cinder needs **PawnIO 2.2.0 or newer**.
- Cinder does not contain PawnIO. Its setup program downloads PawnIO 2.2.0 from its author's releases on GitHub
  unless you untick it, checks the file's SHA-256, and runs PawnIO's own installer without its window. Otherwise you run that
  installer yourself; it asks Windows for administrator permission.
- Only administrators and Windows itself can use PawnIO. That is why Cinder needs a service of its own in between.

## Setting up Cinder's service

With the tick in Cinder's setup program this is done already. Otherwise:

1. Install PawnIO from pawnio.eu.
2. Open Cinder and go to **Settings**, then the **Hardware sensors** card. It now says **Not set up**: "PawnIO … is
   installed. Set up Cinder's service to read the sensors: Windows asks for permission once."
3. Click **Set up…**. Windows asks for permission (see the next section). The button shows "Waiting for permission…"
   meanwhile.
4. Cinder says "The hardware service is set up", and the card says **Running**, followed by what it reads, for
   example "Processor: Intel thermal and energy registers. Motherboard: Motherboard sensors are switched off."

Cinder itself needs no restart for this.

What the set-up does, and nothing more:

- It copies `cinder.exe` into `C:\Program Files\Cinder\Hardware`.
- It registers that copy as a Windows service called **Cinder hardware sensors**. Windows runs it in the background
  with system rights, because PawnIO admits nobody else.
- The service runs only while Cinder is open. Cinder asks Windows to start it when Cinder opens, and it stops by
  itself about 15 seconds after the last Cinder window closed. It does not start with Windows.
- The service reads the sensors once a second and writes what it read into a small file that Cinder shows. It sets
  nothing unless case fan control is on, and takes no commands from other programs.

## What Windows' permission prompts show

Setting up, updating and removing the service each bring up Windows' own permission box (User Account Control).

- The box names **cinder.exe** and says its publisher is **unknown**. That is because Cinder's downloads are not
  code-signed yet. It is the same `cinder.exe` you are already running, asking to run once more with administrator
  rights.
- On an account that is not an administrator's, Windows asks for an administrator's password instead of a yes.
  Whoever types it lets that account's copy of `cinder.exe` run with administrator rights.
- If you say no, nothing is changed. Cinder says "Windows didn't get permission, so the hardware service isn't set
  up." ("…stays as it was." when a service was set up before, "…is still installed." for a removal).

You see the box when you click **Set up…**, **Update…** or **Remove**, when you change **Motherboard sensors** (once
the service is set up) or **Case fan control**, and once when you uninstall Cinder. PawnIO's own installer has a prompt of its own, which
names PawnIO.

## The motherboard's sensor chip, and what "experimental" means

Under **Settings → Experimental Features** there is a switch, **Motherboard sensors (beta)**. It is off at first. Under
it Cinder says: "Reads fan speeds, temperatures and voltages from the motherboard's sensor chip. Not yet tried on a real
board. Don't use it together with the board maker's fan software."

- Switch it on **before** you click **Set up…**, or afterwards. Afterwards, the service is set up again with the
  new choice, so Windows asks for permission once more.
- Once the service is set up, the switch shows what the service does. There is one service for the whole PC, so
  the switch is the same for every Windows account, and changing it on one changes it for all.
- With it on, fan speeds show on Overview, Performance and Sensors, and the board's temperatures and voltages on the
  Sensors page under "Motherboard" with the chip's name. Voltages need the service of Beta 0.21.0 itself, not of its pre-releases: click
  **Update…** if you set it up before. +12V, +5V and memory have a name only on boards in Cinder's list; elsewhere they
  are "Voltage N", as measured at the chip's pin. A fan gets its row once it has been seen turning.

"Experimental" here means, in plain words:

- The code for it has **never read a real board**. It was tested against a simulated chip.
- It knows **13 chips**: Nuvoton NCT6791D, NCT6792D, NCT6793D, NCT6795D, NCT6796D, NCT6797D, NCT6798D and NCT6799D,
  and ITE IT8620E, IT8628E, IT8686E, IT8688E and IT8689E. On any other chip it reads nothing and says which chip it
  found.
- This switch alone sets no fan speed and changes no fan setting. But a chip like this can't be read without writing a few bytes
  to it first, to open it and to pick what to read, and on Nuvoton chips Cinder opens the lock on the sensor
  registers when the board's firmware closed it. `support.md` lists every byte.
- After the PC wakes from sleep, the fans can show no reading for a while. On a Nuvoton chip the service then looks
  for the chip again, up to three times, ten seconds apart. If the readings stay away, close Cinder, wait a quarter
  of a minute and open it again, and please send a bug report.
- Laptops usually have no such chip. Their fans can't be read this way.
- Don't run the board maker's fan program (or another fan-control program) at the same time. Two programs talking
  to the chip at once can read wrong values.
- If the fans behave oddly after you switched it on: switch it off again (Windows asks for permission), restart
  the PC, and please send a bug report.

Compare what Cinder shows with the hardware monitor page of your PC's firmware (BIOS), or with another monitoring
program you trust, run one after the other. A difference is exactly what a bug report should say.

## Case fan control

**Settings → Experimental Features → Case fan control (beta)** lets **Tuning → Case fans** set the fans. It is off at
first, and changing it asks for Windows' permission. It turns **Motherboard sensors** on too. The switch is there once
the service is set up, except when the service found no chip it can set. **It has never run on a real board**: it was written
from the Linux kernel's driver for these chips and tested against a simulated one.

- It works with the Nuvoton chips in the list above. ITE chips are only read.
- The fans follow your settings **only while Cinder is open**, minimized included. The service stops about 15 seconds
  after the last Cinder window closes, and gives every fan back to the motherboard as it does.
- One Windows account's settings count: the one that turned it on. Another account can take it over with the switch.
- Fans you control go to 100% when the processor or an NVIDIA graphics card reaches 90 °C, or when a temperature they
  follow can't be read for more than a few seconds. AMD and Intel cards' temperatures can't be followed.
- 20% is the slowest. A fan that stands still for 10 seconds goes back to the motherboard, and the page says so.
- A header whose fan isn't turning, or that the BIOS runs at a fixed speed, is left alone.
- Before the first change, the service notes in the registry (`HKEY_LOCAL_MACHINE\SOFTWARE\CinderHardware`) how the
  motherboard ran each fan. If the service crashes, Windows starts it again and it gives the fans back from that note.
  They then stay with the motherboard until you click Apply again.
- What is left: if the service crashes and Windows can't start it again, a fan keeps its last speed until Cinder is
  opened or the PC restarts.
- Don't use it for a pump, or while another fan program runs.
- If a fan behaves oddly: turn the switch off, restart the PC, and please send a bug report.

## Updating after a Cinder update

The service is a copy of the Cinder that set it up. After you update Cinder, the card says **Set up by another
version of Cinder**: "The service is from Cinder …, and this is …. Update it: Windows asks for permission once. It
keeps reading until then." (Or "It reads nothing for this version until then.", when the older service writes its
readings in a form this version doesn't take.)

Click **Update…** and say yes to Windows' prompt.

To update **PawnIO** itself, close Cinder first and wait a quarter of a minute, so that Cinder's service has let go
of the driver. Then run the new installer from pawnio.eu.

## Where the log and the status file are

Everything the service keeps is in one folder, `C:\Program Files\Cinder\Hardware`. Anyone on the PC can read it;
only administrators can change it.

| File | What it is |
|---|---|
| `cinder.exe` | The service's copy of Cinder. |
| `config.json` | Two settings: whether to read the motherboard's chip, and whose tune file the case fans follow (none when case fan control is off). |
| `version.txt` | Which Cinder version set the service up. |
| `status.json` | What the service read in the last second, and anything that went wrong. Rewritten every second while the service runs. |
| `service.log`, `service.old.log` | The service's log: when it started and stopped, what it opened, which chip it found, each new problem once, and why a set-up failed. Small (two files of at most 64 kilobytes). |

In Windows' own Services list the service is **Cinder hardware sensors**.

## Removing the service

**Settings → Hardware sensors → Remove.** Windows asks for permission. Cinder then says "The hardware service is
removed". The service is stopped and deleted, and its folder in Program Files with it. PawnIO stays.

With a **portable copy** of Cinder, do this before you delete Cinder's folder. A portable copy has no uninstaller
to do it for you.

## Removing PawnIO

Cinder never removes PawnIO without asking. Uninstalling Cinder asks whether to remove it too. To remove it and keep
Cinder, remove Cinder's service first (above): the
card then has **Remove PawnIO…**, which opens Windows' list of apps (**Settings → Apps → Installed apps**). Choose
**PawnIO → Uninstall** there. If you keep the service, close Cinder first and wait a quarter of a minute. Other monitoring programs
on your PC may use PawnIO too; they lose their readings when it is gone. Restarting the PC afterwards does no harm.

## What happens when you uninstall Cinder

Windows' **Settings → Apps → Installed apps → Cinder → Uninstall** (or **Uninstall…** in Cinder's Settings →
Troubleshooting, since Beta 0.21.1) also removes the hardware service, if it is set up. Because the service lives in Program Files, the uninstaller needs Windows' permission for that, and asks in
a box of its own.

- Say yes, and the service and its folder are removed.
- Say no, and the rest of Cinder is uninstalled but the service stays on the PC. To remove it afterwards,
  right-click the Start button, choose **Terminal (Admin)** (on Windows 10: **Windows PowerShell (Admin)**), say
  yes, then type each of these lines and press Enter:

  ```
  sc.exe stop CinderHardware
  sc.exe delete CinderHardware
  ```

  Then delete the folder `C:\Program Files\Cinder\Hardware` in File Explorer; Windows asks for permission.
- If PawnIO is installed and the service is gone, the uninstaller then asks whether to remove PawnIO too. **No** is the
  default, as other programs may use it. Yes brings up Windows' permission prompt once more. A silent uninstall from a
  script (`/SILENT`) doesn't ask, and leaves PawnIO.
- The service is the whole PC's. If another Windows account on the PC has its own Cinder, that one loses the
  service too, and can set it up again.

## What to send in a bug report

In Cinder: **Settings → Troubleshooting → Report a bug**, describe what you saw, and click **Save bug report**
(**Create test report** saves the same without a description). The zip on your Desktop already holds what is needed
for this feature:

- `report.txt`, with a line "Hardware service: …" that says the same as the Settings card,
- `hardware-status.json`, the service's last status file,
- `hardware-service.log` and `hardware-service.old.log`, its log.

Your user name and your PC's name are removed, as from every report. Cinder sends nothing anywhere; the report
only leaves your PC if you send it.

Please add in your own words:

- the processor and the motherboard's exact model,
- what Cinder showed and what your firmware's hardware monitor page or another program showed for the same thing
  (temperature, power, each fan's speed),
- whether Memory Integrity (Windows Security → Device security → Core isolation) is on,
- which other monitoring or fan programs were running.

## Troubleshooting, by what the card says

The Hardware sensors card always shows one of these seven states. The versions it knows are added in brackets, for
example "(PawnIO 2.2.0, service from Cinder 0.21.0-pre.1)".

| The card says | And under it | What to do |
|---|---|---|
| **PawnIO isn't installed** | "Get it from pawnio.eu and install it, then come back here to set up Cinder's service." | Click **Get PawnIO…**, install it, come back. |
| **PawnIO … is too old** | "Cinder's service needs PawnIO 2.2.0 or newer. Get the current one from pawnio.eu." | Close Cinder, wait a quarter of a minute, install the current PawnIO, open Cinder again. |
| **Not set up** | "PawnIO … is installed. Set up Cinder's service to read the sensors: Windows asks for permission once." | Click **Set up…**. |
| **Set up by another version of Cinder** | "The service is from Cinder …, and this is …. Update it: Windows asks for permission once. It keeps reading until then." | Click **Update…**. |
| **Set up, not running** | "Cinder starts the service when it opens, and the service stops when Cinder closes. If it stays stopped, remove it and set it up again." | Wait a few seconds after opening Cinder. If it stays, close Cinder and open it again: Cinder only asks Windows to start the service when it opens. If that doesn't help, click **Remove**, then **Set up…**. A portable copy has to be called `cinder.exe`: the service looks for a program of that name and stops when it finds none. In safe mode it says instead: "Cinder doesn't start the service in safe mode, so its readings are off until Cinder runs in normal mode again." |
| **Running, with a problem** | The service's own sentence for what is wrong (see below). One part can have a problem while the other still reads. | Depends on the sentence. |
| **Running** | "Processor: …. Motherboard: …" | Nothing: this is the working state. Each half names where the readings come from, or says why there are none. |

Sentences under **Running, with a problem**:

| Sentence | What it means |
|---|---|
| "PawnIO isn't installed, or Windows hasn't loaded it. It comes from its site (https://pawnio.eu/)." | Windows knows PawnIO as installed, but the driver isn't there to talk to. Restart the PC. If it stays, install PawnIO again. On some PCs Windows may refuse to load the driver; Cinder then reads nothing. Do not switch any Windows protection off for it. |
| "PawnIO … is older than 2.2.0, which Cinder needs. Update it from its site (https://pawnio.eu/)." or "This PawnIO is older than 2.2.0, …" | Update PawnIO (close Cinder first and wait a quarter of a minute). |
| "Windows wouldn't open PawnIO (error …)." | Something else kept the service from the driver. Please send a bug report with the number. |
| "PawnIO didn't say its version (status …)." | The same. |
| "PawnIO didn't take its … module on this PC (status …)." | The driver did not accept one of the three modules Cinder brings, or the module did not accept this PC. Please send a bug report. |
| "Windows wouldn't open the lock that monitoring programs share (…)." | Another program holds that lock's name in a way the service can't use. On an AMD processor this takes all processor readings away. Close other monitoring programs, then close Cinder, wait a quarter of a minute and open it again. If it stays, please send a bug report. |
| "This build of Cinder has no PawnIO modules." | This cinder.exe was built without them. The downloads from Cinder's releases page have them; a copy built from source needs `packaging\windows\pawnio-modules.ps1` run first. |

What the **Running** card can say instead of a source:

| Sentence | What it means |
|---|---|
| "Processor: Cinder doesn't know this Intel processor family yet (family …)." / "…this AMD processor family yet (family …)." / "Cinder reads Intel's and AMD's processors; this one is neither." | The processor is not one the service can read (`support.md`). |
| "Processor: … registers, which give no temperature and no power on this processor." (or only "no temperature", or "no power reading") | The service runs, but the processor's registers for that aren't there. Usual in a virtual machine. |
| "Processor: no readings." / "Motherboard: no readings." | The service has nothing from that part yet and no reason to give. If it stays, please send a bug report. |
| "Motherboard: Motherboard sensors are switched off." | **Motherboard sensors** is off in Settings → Experimental Features. |
| "Motherboard: No sensor chip found." | No chip answered where Cinder looks. Usual on laptops. |
| "Motherboard: A chip Cinder doesn't know (id 0x….)." | The board has a chip that is not on the list. The id in a bug report helps. |
| "Motherboard: An ITE chip that must be left alone (id 0x….)." | A chip that reading could disturb. Cinder stops as soon as it knows the id. |
| "Motherboard: …: its monitoring is switched off by the firmware." | The chip is known, but the board's firmware switched its sensors off. Cinder does not switch them on. |
| "Motherboard: …: it gives an address Cinder can't use (0x….)." | The chip is known, but PawnIO's current module can't reach it on this board. |
| "Motherboard: The sensor chip's ports couldn't be read (…)." | A read failed while looking for the chip. It is looked for again the next time the service starts: close Cinder, wait a quarter of a minute, open it again. |

Messages after clicking a button:

| Message | What it means |
|---|---|
| "Windows didn't get permission, so the hardware service isn't set up." | You said no, or the prompt was closed. Nothing changed. |
| "Couldn't copy Cinder into Program Files, so the hardware service isn't set up." | The copy failed. Try again; if another program is holding the old copy, restart the PC first. |
| "Windows' service manager refused the hardware service." | Windows would not register it. Please send a bug report. |
| "The hardware service is set up but didn't start. Its log is in Program Files\Cinder\Hardware." | Look at `service.log` there, and send a bug report. |
| "Windows refused the rules that let Cinder start the hardware service. Try again." | Please send a bug report. |
| "Windows is still removing an older hardware service. Close the Services window if it's open, or restart the PC, and set it up again." | As it says. |
| "Windows didn't get permission, so the hardware service stays as it was." | You said no to an update or to a change of the motherboard switch. The earlier service was not touched. |
| "Couldn't copy Cinder into Program Files, so the hardware service wasn't updated." | The copy failed during an update. The earlier service is still set up. Try again; restart the PC first if it stays. |
| "Setting up the hardware service didn't finish in 2 minutes and was stopped. Another program may be keeping one of its files in Program Files busy. Try again." (the same for "Removing…") | As it says. The service may be half set up or half removed until you try again. |
| "Setting up the hardware service stopped (code …)." / "Couldn't remove the hardware service (code …)." | Something else went wrong. Please send a bug report with the number. |
| "Windows didn't get permission, so the hardware service is still installed." | You said no to a removal. |
| "Windows' service manager wouldn't remove the hardware service." | Restart the PC and try again. |
| "The hardware service is removed, but its folder in Program Files couldn't be deleted." | Delete `C:\Program Files\Cinder\Hardware` by hand, as administrator. |

If a reading is missing on a page while the card says **Running**, the page says why in its place: this processor
has no such reading, or the read failed. "No reading right now" means that the read of that second didn't answer,
for example because another monitoring program was using the same registers. `support.md` says which processor has
which readings.

---

Checked against: `src/hw/setup.rs` (`State`, `MIN_DRIVER`, `PAWNIO_SITE`, `set_up_error`, `remove_error`,
`SERVICE_SDDL`, the folder and its files), `src/pages/prefs.rs` (`HW_ABOUT`, `HW_BOARD`, `HW_BOARD_WARNING`,
`hw_words`, `hw_action`, `hw_board_shown`, the Remove button), `src/app.rs` (the toasts, `WAITING_PERMISSION`),
`src/hw/service.rs` (`NAME`, `DISPLAY`, `NO_MODULES`, `stop_now`, `window_open`, the log), `src/hw/pawnio.rs` (the
driver's sentences), `src/hw/superio.rs` (the board's sentences, `read_or_find`), `src/diag.rs` (`hw_files`,
`hw_line`) and
`packaging/windows/cinder.iss` (`CurUninstallStepChanged`). The permission box's own wording is Windows', not
Cinder's, and was not looked at on a PC for this version.
