# Privacy

Cinder connects to two places by itself, and you can switch each of them off:

- **The update check** asks GitHub (`api.github.com`) for the list of Cinder's releases, each time Cinder starts,
  every 12 hours while it stays open, and when you click **Check for updates** or switch **Download pre-release versions**. If GitHub can't be reached, Cinder tries up to three more
  times in the next few minutes. GitHub sees your public IP address and that the program asking is Cinder;
  nothing about your PC, not even your version, is sent. Turn it off with **Settings → Updates → Check
  automatically**. If your settings file is damaged and Cinder has to start over, the check stays off until you turn it on
  again.
- **Epic Games covers** (Windows only): once each time Cinder starts, after it has read the game library, it fetches
  the cover of each installed Epic Games game whose picture isn't on the PC yet, from Epic's picture server (a host
  under `epicgames.com`; `cdn1.epicgames.com` on the one PC looked at). The addresses come from the Epic Games
  launcher's own files. Cinder only ever asks an `https` address on `epicgames.com` or a host under it, follows no
  redirect, and keeps an answer only if it is a picture of at most 8 MB. Epic's server sees your public IP address,
  which covers are asked for (so which of your Epic games lack one), and that the program asking is Cinder. Nothing
  is sent besides the request, and nothing is fetched on a rescan or for a game installed later until the next
  start. At most 60 covers are fetched per start; if the server can't be reached, Cinder tries twice more in the
  next few minutes. The pictures are kept in `%LOCALAPPDATA%\Cinder\covers`, and uninstalling Cinder deletes
  them. Turn it off with **Settings → Updates → Download Epic Games covers**: the covers already downloaded still
  show, and the other games show their names. A cover the rebuilt Epic Games launcher already keeps on the PC is
  read from there, with no connection. If your settings file is damaged and Cinder has to start over, this stays
  off too until you turn it on again.

The Windows setup program makes one: with **Show processor temperature and power** ticked, as it is at first, it downloads
PawnIO's installer from its author's releases on GitHub (`github.com` and its download servers). It doesn't if you untick
that, if PawnIO is there already, or for an update from inside Cinder.

Three more happen only when you ask for them:

- **Download and install** fetches the update from GitHub (`github.com` and its download servers).
- **Start** on the Network page runs the speed test against Cloudflare's server (`speed.cloudflare.com`), which
  sees your public IP address like any website does.
- **Monitor latency** on the Network page, off until you switch it on, asks each target in its list for an answer every
  few seconds while Cinder is open, also after a restart, until you switch it off. The list starts with your router
  only. A target you add (1.1.1.1 is Cloudflare's, 8.8.8.8 Google's) sees your public IP address.

Anything else that goes to GitHub (a release's page, **Open GitHub issue**) opens in your web browser, where you can
see it.

**Create test report** in Settings and **Save diagnostic report** on the Health page save the same zip to your Desktop,
or to your home folder if there is no Desktop. If it can't be saved there, it goes into Cinder's log folder. The
message shows where. The zip starts with a summary and has this PC's hardware, its driver versions and readings, the
crashes and errors from the system's logs, a line for each battery, the network adapters with their link speeds and
error counts, the last 3 days of the sensor log, Cinder's log, the last five crash reports, your settings without the
names you typed, your saved tune, the status of the background service (on Windows, of NVIDIA tuning's background task
and of the hardware service, with its log), the thermal history, the drive health readings, and the stress test and
benchmark results (more on these below). **Report a bug** saves the same zip with your description of what went wrong.
Removed from every file in it: your user and computer names, your home folder and other accounts' folders, email, MAC
and IP addresses, serial numbers, unique ids, Windows account numbers, Wi-Fi names and host names (a stock name that
identifies nobody, such as "user" or "steamos", is left as it is). A program that crashed is never named; the file it
crashed in is, when it is a driver or a well-known system file. The servers you monitor are left out too. Sending the
zip is up to you. **Copy system info** puts the System page on the clipboard, cleaned the same way. **Open GitHub
issue** fills in an issue in your browser for you to check before you submit it. That needs a GitHub account, and
anyone can read the issue.

Settings are kept in `~/.config/cinder` (Linux) or `%APPDATA%\Cinder` (Windows), with the thermal history and
stress-test results beside them. Test reports include those two files with game names and the profile names you
typed removed. Cinder also keeps a log and crash reports on the PC, cleaned the same way; Settings has a button that
opens the folder.

If `settings.json` is damaged, Cinder says so, keeps it as `settings.bad.json` beside it and starts with its default
settings, but records no drive activity, no game sessions and no sensor log until you turn them on again. That file is
never part of a test report. A `tune.json` that can't be read is kept as `tune.bad.json` when you apply a new tune.

Since Beta 0.20.0 the same folder also holds what the Health, Drives and Games pages keep. Cinder never sends any of it
anywhere: nothing is uploaded, and there is no account to send it to. (On a work PC with a roaming profile, Windows
itself copies `%APPDATA%` to the company's server and to other PCs.)

- `drive-health.json`: one health reading per drive a day (wear and counters) and the memory's error tally.
- `benchmark-results.json`: past benchmark runs: the figures, the set-up, the drive's model and the kind of
  filesystem. No path.
- `storage/storage-YYYY-MM.jsonl`, one file a month: each drive's activity by the minute, its temperature, its
  slow periods and its model, and the names of the busiest programs.
- `games.json`: the games you added, renamed or hid, with their folders. The launchers' games are read again at
  every start, not saved.
- `game-sessions.json`, `game-sessions-open.json` and the `sessions/` folder: each session's summary (the game's
  name and program file among it), the session in progress, and each session's graphs.
- `drive-salt`: a random value made once for this install. Cinder names a drive in these files by a key worked
  out from its model, size and serial number scrambled with that value (a salted hash). The serial number itself
  is never shown, logged or saved, and the key says nothing about it. If this file can't be read, the Health page says
  so and saves nothing until it can be read and Cinder is restarted; drive activity is recorded, but kept apart as if
  from other drives, and its page says so. Deleting it starts the drives' histories over.
- `benchmark-running`: only while a benchmark's temporary file exists, or one was left behind; it names that file.

Since Beta 0.21.0 also:

- `crash-history.json`: at most 500 crashes and errors from the system's logs. It holds the file names of programs that
  crashed and of the files they crashed in, never a folder, a command line, an account or a serial number.
- `sensor-log/trail-YYYY-MM-DD.jsonl`, one file a day for 7 days: the main readings once a minute, about 350 KB for a
  full day. Readings, whether the PC ran on battery, and Cinder's own tests; no names of games or programs.
- `battery-health.json`: each battery's capacity, wear and use by day for up to two years, and its charge over the last
  week. The battery is known by a salted hash like the drives, never by its serial number.
- `network/network-YYYY-MM-DD.jsonl`, only while latency is monitored, for 30 days: each target's figures every five
  minutes and what happened to the connection. A target is saved as a code there; its name is only in
  `settings.json`.

Settings → History and recording switches off the drive activity, the program names, the game sessions, their frame
rates and the sensor log. The daily health reading, the benchmark results, the list of crashes and the battery's
history have no switch. A test report includes `drive-health.json` and `benchmark-results.json` with the drives' keys
blanked, and a few counts (drives read and their verdicts, saved benchmark runs, how many activity files and their
size). It never includes the drive activity, the game library, the game sessions, the battery's or the network's
history, `crash-history.json` itself, `drive-salt` or `benchmark-running`.
