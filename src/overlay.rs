//! The in-game overlay. SteamOS's Performance Overlay is MangoHud, which takes a user layout for any of
//! Steam's overlay levels from MangoHud/presets.conf in ~/.config (or $XDG_CONFIG_HOME); desktop-mode games started
//! with `LAUNCH_OPTION` read MangoHud.conf there. Both get the layout designed on the Game overlay page.

use crate::settings::{config_dir, save_atomic};
use crate::tune::STATUS_FILE;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

/// What a desktop-mode game needs in Steam's launch options. Steam runs games in a container (pressure-vessel) without
/// the helper's folder, where the power lines could only show a hyphen; the variable adds it, for reading.
pub const LAUNCH_OPTION: &str = "PRESSURE_VESSEL_FILESYSTEMS_RO=/run/cinder mangohud %command%";

const MARK: &str = "# Written by Cinder";
const OLD_MARK: &str = "# Written by HW Stats"; // files written before the rename

/// MangoHud's anchors on a 3×3 grid; it has no center position.
pub const POSITIONS: [&str; 9] = ["top-left", "top-center", "top-right", "middle-left", "", "middle-right", "bottom-left", "bottom-center", "bottom-right"];

/// Every line the overlay can show, top to bottom by default: id and the name the app gives it.
/// Ids are MangoHud elements, except `cpu_power` and `total_power`, which read the root helper's figures
/// (the CPU energy counter is root-only, so MangoHud's own CPU power can't read it).
pub const ROWS: [(&str, &str); 14] = [
    ("gpu_stats", "GPU"),
    ("cpu_stats", "CPU"),
    ("cpu_power", "CPU power"),
    ("total_power", "Total power"),
    ("vram", "VRAM"),
    ("ram", "RAM"),
    ("fps", "FPS"),
    ("frame_timing", "Frame time graph"),
    ("core_load", "Load per CPU thread"),
    ("resolution", "Resolution"),
    ("engine_version", "Graphics API version"),
    ("wine", "Proton version"),
    ("gpu_name", "GPU name"),
    ("time", "Time of day"),
];

/// Readings that join a line: (line, MangoHud option, name), in the order MangoHud draws them.
pub const PARTS: [(&str, &str, &str); 13] = [
    ("gpu_stats", "gpu_temp", "Edge temp"),
    ("gpu_stats", "gpu_junction_temp", "Hotspot"),
    ("gpu_stats", "gpu_mem_temp", "Memory temp"),
    ("gpu_stats", "gpu_fan", "Fan"),
    ("gpu_stats", "gpu_core_clock", "Clock"),
    ("gpu_stats", "gpu_power", "Power"),
    ("gpu_stats", "gpu_voltage", "Voltage"),
    ("cpu_stats", "cpu_temp", "Temperature"),
    ("cpu_stats", "cpu_mhz", "Clock"),
    ("vram", "gpu_mem_clock", "Memory clock"),
    ("ram", "swap", "Swap"),
    ("ram", "procmem", "Game's memory"),
    ("fps", "frametime", "Frame time"),
];

/// The ready-made layouts, from one line to all of them: see [`Overlay::set_amount`].
pub const AMOUNTS: [&str; 4] = ["1 FPS", "2 Basic", "3 Detailed", "4 Everything"];

/// Windows draws the overlay itself (src/hud.rs) from outside the game, so it has no game details (FPS comes from
/// Windows' own records, src/fps.rs). The processor's power and temperature are offered there too: they show once
/// this PC has the reading (the hardware service), and the Game overlay page says why until then.
pub fn row_ok(id: &str) -> bool {
    !cfg!(windows) || !["engine_version", "wine"].contains(&id)
}

pub fn part_ok(part: &str) -> bool {
    !cfg!(windows) || part != "procmem"
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub on: bool,
    /// Only for `id == "sensor"`: any hwmon reading from the Sensors page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sensor: Option<SensorRef>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SensorRef {
    /// What the overlay calls it.
    pub label: String,
    /// Which Sensors-page reading it is, for the preview.
    pub chip: String,
    pub name: String,
    /// The hwmon file with its hwmonN folder as a glob: the number can change between boots, the device path doesn't.
    pub path: String,
    pub unit: String,
    pub div: f32,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Colors {
    pub text: [u8; 3],
    pub background: [u8; 3],
    pub gpu: [u8; 3],
    pub cpu: [u8; 3],
    pub vram: [u8; 3],
    pub ram: [u8; 3],
    pub fps: [u8; 3],
    pub frametime: [u8; 3],
}

impl Default for Colors {
    /// MangoHud's own.
    fn default() -> Self {
        Colors {
            text: [0xFF, 0xFF, 0xFF],
            background: [0x02, 0x02, 0x02],
            gpu: [0x2E, 0x97, 0x62],
            cpu: [0x2E, 0x97, 0xCB],
            vram: [0xAD, 0x64, 0xC1],
            ram: [0xC2, 0x66, 0x93],
            fps: [0xEB, 0x5B, 0x5B],
            frametime: [0x00, 0xFF, 0x00],
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlay {
    /// The Steam Performance Overlay level (1–4) that shows this layout in Game Mode.
    pub level: u8,
    pub position: String,
    /// Pixels added to the anchored position (positive = right / down), as MangoHud applies them.
    pub offset: [i64; 2],
    pub horizontal: bool,
    pub font_size: i64,
    /// MangoHud's table_columns: the label column plus readings per line.
    pub columns: i64,
    /// Background opacity, percent.
    pub background: i64,
    pub corners: i64,
    pub outline: bool,
    pub colors: Colors,
    pub rows: Vec<Row>,
    /// Readings switched on within their line (MangoHud option names from [`PARTS`]).
    pub parts: BTreeSet<String>,
}

impl Default for Overlay {
    fn default() -> Self {
        let on = ["gpu_stats", "cpu_stats", "cpu_power", "vram", "ram", "fps", "frame_timing"];
        Overlay {
            level: 1,
            position: "top-left".into(),
            offset: [0, 0],
            horizontal: false,
            font_size: 24,
            columns: 5,
            background: 50,
            corners: 8,
            outline: true,
            colors: Colors::default(),
            rows: ROWS.iter().map(|(id, _)| Row { id: id.to_string(), on: on.contains(id), sensor: None }).collect(),
            parts: ["gpu_temp", "gpu_junction_temp", "gpu_power", "cpu_temp", "frametime"].map(String::from).into(),
        }
    }
}

/// Sensor files go into a shell command, so only plain sysfs paths are allowed.
fn safe_path(p: &str) -> bool {
    p.starts_with("/sys/") && !p.contains("..") && p.chars().all(|c| c.is_ascii_alphanumeric() || "/._:*-+".contains(c))
}

/// One line of config text: no line breaks (they'd start a new option) and no comment marks.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && *c != '#').take(32).collect::<String>().trim().to_string()
}

fn hex(c: [u8; 3]) -> String {
    format!("{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

impl Overlay {
    /// Layouts saved by older versions gain lines added since; unknown lines and unsafe sensors are dropped.
    pub fn normalized(mut self) -> Self {
        let mut seen = BTreeSet::new();
        self.rows.retain(|r| match &r.sensor {
            // Windows' sensors have no file: the overlay finds them by name
            Some(s) => r.id == "sensor" && (safe_path(&s.path) || (cfg!(windows) && s.path.is_empty())) && s.div.is_finite() && s.div > 0.0,
            None => ROWS.iter().any(|c| c.0 == r.id) && seen.insert(r.id.clone()),
        });
        for (id, _) in ROWS {
            if !self.rows.iter().any(|r| r.id == id) {
                self.rows.push(Row { id: id.into(), on: false, sensor: None });
            }
        }
        if !POSITIONS.contains(&self.position.as_str()) || self.position.is_empty() {
            self.position = "top-left".into();
        }
        self.level = self.level.clamp(1, 4);
        self
    }

    /// Show what the ready-made layout `i` of [`AMOUNTS`] shows. The look, the order of the lines and the sensors the
    /// user added stay; only the last one shows those.
    pub fn set_amount(&mut self, i: usize) {
        let start = Overlay::default();
        let (rows, parts): (Vec<&str>, Vec<&str>) = match i {
            0 => (vec!["fps"], vec![]),
            1 => (vec!["fps", "gpu_stats", "cpu_stats"], vec!["gpu_temp", "cpu_temp"]),
            2 => (start.rows.iter().filter(|r| r.on).map(|r| r.id.as_str()).collect(), start.parts.iter().map(String::as_str).collect()),
            _ => (ROWS.iter().map(|r| r.0).filter(|id| row_ok(id)).chain(["sensor"]).collect(), PARTS.iter().map(|p| p.1).filter(|p| part_ok(p)).collect()),
        };
        self.rows.iter_mut().for_each(|r| r.on = rows.contains(&r.id.as_str()));
        self.parts = parts.into_iter().map(String::from).collect();
    }

    /// Which ready-made layout this shows the same as, if any.
    pub fn amount(&self) -> Option<usize> {
        (0..AMOUNTS.len()).find(|&i| {
            let mut o = self.clone();
            o.set_amount(i);
            o == *self
        })
    }

    /// This layout in place of `now`. Steam's level stays: it's where a layout shows, not part of it.
    pub fn in_place_of(&self, now: &Overlay) -> Overlay {
        Overlay { level: now.level, ..self.clone() }
    }

    pub fn shows(&self, id: &str) -> bool {
        self.rows.iter().any(|r| r.id == id && r.on)
    }

    pub fn has(&self, part: &str) -> bool {
        self.parts.contains(part)
    }

    /// The MangoHud options for this layout, one per line, in drawing order.
    /// `gpu_power` is the GPU's hwmon power file (as a glob), for the total; `integrated`: that GPU shares the
    /// processor's chip, so its power isn't added to the processor's.
    pub fn options(&self, fahrenheit: bool, gpu_power: Option<&str>, integrated: bool) -> Vec<String> {
        let c = &self.colors;
        let mut o = vec![
            "legacy_layout=0".to_string(),
            format!("position={}", if POSITIONS.contains(&self.position.as_str()) && !self.position.is_empty() { &self.position } else { "top-left" }),
            format!("offset_x={}", self.offset[0].clamp(-4000, 4000)),
            format!("offset_y={}", self.offset[1].clamp(-4000, 4000)),
            format!("font_size={}", self.font_size.clamp(8, 96)),
            format!("table_columns={}", self.columns.clamp(2, 10)),
            format!("background_alpha={:.2}", self.background.clamp(0, 100) as f32 / 100.0),
            format!("background_color={}", hex(c.background)),
            format!("round_corners={}", self.corners.clamp(0, 30)),
            format!("text_color={}", hex(c.text)),
            format!("gpu_color={}", hex(c.gpu)),
            format!("cpu_color={}", hex(c.cpu)),
            format!("vram_color={}", hex(c.vram)),
            format!("ram_color={}", hex(c.ram)),
            format!("engine_color={}", hex(c.fps)),
            format!("wine_color={}", hex(c.fps)),
            format!("frametime_color={}", hex(c.frametime)),
            format!("text_outline={}", self.outline as u8),
        ];
        if self.horizontal {
            o.push("horizontal".into());
        }
        if fahrenheit {
            o.push("temp_fahrenheit".into());
        }
        // MangoHud shows these four unless told not to
        for id in ["gpu_stats", "cpu_stats", "fps", "frame_timing"] {
            if !self.shows(id) {
                o.push(format!("{id}=0"));
            }
        }
        // `k` and `h`: the processor's and the GPU's power could be read. A hyphen when they couldn't: MangoHud's font has
        // no dash. The GPU's file goes first, as the helper's status doesn't end in a line break
        let power = |gpu: &str, when: &str, watts: &str| {
            format!("exec=cat {gpu}{STATUS_FILE} 2>/dev/null | awk -F'\"cpu_w\":' '{{if($2~/^[0-9]/){{k=1;c=$2}}else if($1~/^[0-9]/){{h=1;g=$1/1e6}}}}END{{if({when})printf \"%.0f W\",{watts};else printf \"-\"}}'")
        };
        let gpu = gpu_power.filter(|p| safe_path(p)).map(|p| format!("{p} "));
        for r in self.rows.iter().filter(|r| r.on) {
            match (r.id.as_str(), &r.sensor) {
                ("cpu_power", _) => {
                    o.push("custom_text=CPU power".into());
                    o.push(power("", "k", "c"));
                }
                // without the card's power it would be the processor's alone: the page says why the line is missing
                ("total_power", _) if gpu.is_none() && !integrated => {}
                ("total_power", _) => {
                    let (when, watts) = if integrated { ("k||h", "(k?c:g)") } else { ("k&&h", "c+g") };
                    o.push("custom_text=Total power".into());
                    o.push(power(gpu.as_deref().unwrap_or(""), when, watts));
                }
                ("sensor", Some(s)) if safe_path(&s.path) && s.div.is_finite() && s.div > 0.0 => {
                    let (fmt, conv) = match s.unit.as_str() {
                        "°C" if fahrenheit => ("%.0f°F".to_string(), "*1.8+32"),
                        "°C" => ("%.0f°C".into(), ""),
                        "V" => ("%.2f V".into(), ""),
                        "A" => ("%.1f A".into(), ""),
                        "%" => ("%.0f%%".into(), ""),
                        // letters only: it lands inside a single-quoted shell argument and an awk format string
                        u => (format!("%.0f {}", u.chars().filter(|c| c.is_alphanumeric()).take(8).collect::<String>()), ""),
                    };
                    o.push(format!("custom_text={}", clean(&s.label)));
                    o.push(format!("exec=awk '{{printf \"{fmt}\", $1/{}{conv}}}' {}", s.div, s.path));
                }
                ("sensor", _) => {}
                (id, _) => {
                    o.push(id.to_string());
                    o.extend(PARTS.iter().filter(|p| p.0 == id && self.has(p.1)).map(|p| p.1.to_string()));
                }
            }
        }
        o
    }
}

/// MangoHud's folder. It follows $XDG_CONFIG_HOME, as Cinder's own settings do.
fn folder() -> PathBuf {
    config_dir().with_file_name("MangoHud")
}

/// In MangoHud's folder: the layouts for Steam's overlay levels, and the one for desktop-mode games.
fn paths(folder: &Path) -> [PathBuf; 2] {
    ["presets.conf", "MangoHud.conf"].map(|name| folder.join(name))
}

fn ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|s| s.starts_with(MARK) || s.starts_with(OLD_MARK))
}

/// A file Cinder didn't write is set aside, not overwritten. True when there was one.
fn keep_foreign(path: &Path) -> std::io::Result<bool> {
    let foreign = path.exists() && !ours(path);
    if foreign {
        let t = crate::tune::unix_now();
        fs::rename(path, path.with_extension(format!("conf.bak-{t}")))?;
    }
    Ok(foreign)
}

/// Whether the overlay files are in place.
pub fn written() -> bool {
    ours(&paths(&folder())[0])
}

/// Whether Cinder's files are from before 1.0, whose power lines read "0 W" when there was no reading.
pub fn outdated() -> bool {
    paths(&folder()).iter().any(|p| ours(p) && fs::read_to_string(p).is_ok_and(|s| s.contains("'FNR==NR{c=$2+0;next}")))
}

/// Both files' text: the layout for Steam's chosen overlay level, and for desktop-mode games.
fn bodies(o: &Overlay, fahrenheit: bool, gpu_power: Option<&str>, integrated: bool) -> [String; 2] {
    let lines = o.options(fahrenheit, gpu_power, integrated).join("\n");
    let level = o.level.clamp(1, 4);
    let head = format!("{MARK}. Change it on Cinder's Game overlay page; edits made here get replaced.\n");
    [
        format!("{head}# Steam's Performance Overlay, level {level}. Other levels keep Steam's layouts.\n[preset {level}]\n{lines}\n"),
        format!("{head}# Desktop-mode games with the launch option: {LAUNCH_OPTION}\n{lines}\n"),
    ]
}

/// Write the layout. True when a MangoHud file of the user's own was set aside for it; `remove` puts that back.
pub fn write(o: &Overlay, fahrenheit: bool, gpu_power: Option<&str>, integrated: bool) -> std::io::Result<bool> {
    let mut aside = false;
    for (path, body) in paths(&folder()).iter().zip(bodies(o, fahrenheit, gpu_power, integrated)) {
        aside |= keep_foreign(path)?;
        save_atomic(path, body.as_bytes())?;
    }
    Ok(aside)
}

/// Bring the files in place up to date with a setting they depend on. One that isn't Cinder's (any more) stays as it is.
pub fn refresh(o: &Overlay, fahrenheit: bool, gpu_power: Option<&str>, integrated: bool) -> std::io::Result<()> {
    for (path, body) in paths(&folder()).iter().zip(bodies(o, fahrenheit, gpu_power, integrated)) {
        if ours(path) {
            save_atomic(path, body.as_bytes())?;
        }
    }
    Ok(())
}

/// Put Steam's own layouts back, and the MangoHud files that were set aside.
pub fn remove() -> std::io::Result<()> {
    paths(&folder()).iter().try_for_each(|p| remove_at(p))
}

fn remove_at(path: &Path) -> std::io::Result<()> {
    if !ours(path) {
        return Ok(());
    }
    // the newest of the copies `keep_foreign` made
    let name = format!("{}.bak-", path.file_name().unwrap_or_default().to_string_lossy());
    let set_aside = |e: fs::DirEntry| Some((e.file_name().to_str()?.strip_prefix(&name)?.parse::<u64>().ok()?, e.path()));
    match path.parent().and_then(|d| fs::read_dir(d).ok()).into_iter().flatten().flatten().filter_map(set_aside).max() {
        Some((_, kept)) => fs::rename(kept, path),
        None => fs::remove_file(path),
    }
}

/// The GPU's board power file as a boot-proof glob, e.g. /sys/devices/…/0000:03:00.0/hwmon/hwmon*/power1_average.
pub fn gpu_power_file(dev: &Path) -> Option<String> {
    let dev = dev.canonicalize().ok()?;
    let hw = fs::read_dir(dev.join("hwmon")).ok()?.flatten().next()?.path();
    let file = ["power1_input", "power1_average"].into_iter().find(|f| hw.join(f).exists())?;
    Some(format!("{}/hwmon/hwmon*/{file}", dev.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sensor(path: &str, label: &str) -> Row {
        let s = SensorRef { label: label.into(), chip: "c".into(), name: "n".into(), path: path.into(), unit: "°C".into(), div: 1000.0 };
        Row { id: "sensor".into(), on: true, sensor: Some(s) }
    }

    #[test]
    fn default_layout_options() {
        let o = Overlay::default().options(false, Some("/sys/devices/pci0000:00/0000:03:00.0/hwmon/hwmon*/power1_average"), false);
        let has = |l: &str| o.iter().any(|x| x == l);
        assert!(has("legacy_layout=0") && has("position=top-left") && has("background_alpha=0.50") && has("gpu_color=2E9762"));
        // lines in order, each followed by its readings
        let at = |l: &str| o.iter().position(|x| x == l).unwrap();
        assert!(at("gpu_stats") < at("gpu_temp") && at("gpu_power") < at("cpu_stats") && at("cpu_temp") < at("custom_text=CPU power"));
        assert!(at("fps") < at("frametime") && at("frametime") < at("frame_timing"));
        assert!(!has("gpu_mem_temp") && !has("core_load") && !has("gpu_stats=0") && !has("temp_fahrenheit"));
        assert!(o[at("custom_text=CPU power") + 1].starts_with("exec=cat /run/cinder/status.json 2>/dev/null | awk -F'\"cpu_w\":'"));
    }

    #[test]
    fn ready_made_layouts_keep_the_look_and_the_users_lines() {
        let mut o = Overlay { level: 3, font_size: 40, position: "bottom-right".into(), ..Default::default() };
        assert_eq!(o.amount(), Some(2), "a new layout is the detailed one");
        o.rows.insert(0, sensor("/sys/x/temp1_input", "AIO"));
        o.rows.swap(1, 2);
        let order: Vec<String> = o.rows.iter().map(|r| r.id.clone()).collect();
        let mut shown = vec![];
        for i in 0..AMOUNTS.len() {
            o.set_amount(i);
            assert_eq!(o.amount(), Some(i));
            assert_eq!((o.level, o.font_size, o.position.as_str()), (3, 40, "bottom-right"));
            assert!(o.rows.iter().map(|r| &r.id).eq(&order) && o.rows[0].sensor.is_some());
            assert_eq!(o.rows[0].on, i == 3);
            shown.push(o.rows.iter().filter(|r| r.on).count() + o.parts.len());
        }
        assert!(shown[0] == 1 && shown.is_sorted_by(|a, b| a < b), "{shown:?}");
        o.parts.remove("gpu_fan");
        assert_eq!(o.amount(), None, "changed by hand");
        assert_eq!(o.in_place_of(&Overlay::default()).level, 1);
    }

    #[test]
    fn the_launch_option_shares_the_helpers_folder() {
        let dir = Path::new(STATUS_FILE).parent().unwrap().display();
        assert_eq!(LAUNCH_OPTION, format!("PRESSURE_VESSEL_FILESYSTEMS_RO={dir} mangohud %command%"));
    }

    #[test]
    fn hidden_defaults_and_extras() {
        let mut ov = Overlay::default();
        for r in &mut ov.rows {
            r.on = matches!(r.id.as_str(), "total_power" | "time");
        }
        ov.rows.push(sensor("/sys/devices/platform/nct6775.656/hwmon/hwmon*/temp1_input", "Liquid\n#exec=rm -rf ~"));
        ov.rows.push(sensor("/sys/x/$(reboot)/temp1_input", "Bad"));
        ov.horizontal = true;
        let o = ov.options(true, Some("/sys/devices/gpu/hwmon/hwmon*/power1_average"), false);
        for l in ["gpu_stats=0", "cpu_stats=0", "fps=0", "frame_timing=0", "horizontal", "temp_fahrenheit", "time", "custom_text=Liquidexec=rm -rf ~"] {
            assert!(o.contains(&l.to_string()), "missing {l}: {o:?}");
        }
        assert!(o.iter().any(|l| l.ends_with("{printf \"%.0f°F\", $1/1000*1.8+32}' /sys/devices/platform/nct6775.656/hwmon/hwmon*/temp1_input")));
        assert!(o.iter().any(|l| l.starts_with("exec=cat /sys/devices/gpu/hwmon/hwmon*/power1_average /run/cinder/status.json ")));
        assert!(!o.iter().any(|l| l.contains("reboot") || l.contains("Bad")));
        assert!(o.iter().all(|l| !l.contains('\n')));
    }

    /// The power lines, run as MangoHud runs them, on what the helper and the graphics driver can leave in their files.
    #[cfg(unix)]
    #[test]
    fn power_lines_show_a_reading_or_a_hyphen() {
        let dir = crate::tune::TestDir::new("overlay-power");
        let (status, gpu) = (dir.join("status.json"), dir.join("power1_average"));
        let mut ov = Overlay::default();
        ov.rows.iter_mut().for_each(|r| r.on = matches!(r.id.as_str(), "cpu_power" | "total_power"));
        let file = "/sys/devices/gpu/power1_average";
        // the text the line `label` shows; None when the layout leaves it out
        let shown = |label: &str, gpu_power: Option<&str>, integrated: bool| {
            let o = ov.options(false, gpu_power, integrated);
            let at = o.iter().position(|l| *l == format!("custom_text={label}"))?;
            let line = o[at + 1].strip_prefix("exec=").unwrap().replace(STATUS_FILE, status.to_str().unwrap()).replace(file, gpu.to_str().unwrap());
            let out = std::process::Command::new("sh").args(["-c", &line]).output().unwrap();
            assert!(out.stderr.is_empty(), "{line}: {}", String::from_utf8_lossy(&out.stderr));
            Some(String::from_utf8(out.stdout).unwrap())
        };
        // (the service's figure, the GPU's): the processor's line, a card's total, integrated graphics' total
        for (cpu_w, gpu_uw, want) in [
            (Some("45.4"), Some("200000000\n"), ["45 W", "245 W", "45 W"]),
            (Some("null"), Some("15000000\n"), ["-", "-", "15 W"]),
            (Some("45.4"), None, ["45 W", "-", "45 W"]),
            (Some("null"), None, ["-", "-", "-"]),
            (None, Some("15000000\n"), ["-", "-", "15 W"]),
            (None, None, ["-", "-", "-"]),
        ] {
            let _ = (fs::remove_file(&status), fs::remove_file(&gpu));
            if let Some(w) = cpu_w {
                fs::write(&status, format!("{{\"boost\":7,\"cpu_w\":{w},\"fans\":[1200]}}")).unwrap();
            }
            if let Some(uw) = gpu_uw {
                fs::write(&gpu, uw).unwrap();
            }
            let got = [shown("CPU power", None, false), shown("Total power", Some(file), false), shown("Total power", Some(file), true)];
            assert_eq!(got.map(Option::unwrap), want, "{cpu_w:?} {gpu_uw:?}");
        }
        // a card whose power has no file: the processor's alone is no total. Integrated graphics are in it already
        fs::write(&status, "{\"cpu_w\":45.4}").unwrap();
        assert_eq!((shown("Total power", None, false), shown("Total power", None, true).as_deref()), (None, Some("45 W")));
    }

    #[test]
    fn the_files_follow_the_unit_and_sit_in_mangohuds_folder() {
        let body = |f: bool| bodies(&Overlay::default(), f, None, false);
        assert!(body(true).iter().all(|b| b.contains("\ntemp_fahrenheit\n")) && body(false).iter().all(|b| !b.contains("temp_fahrenheit")));
        assert!(body(true)[0].contains("\n[preset 1]\n"));
        // beside Cinder's own folder, which is in $XDG_CONFIG_HOME when that is set
        assert_eq!(folder().parent(), config_dir().parent());
        assert_eq!(paths(Path::new("/x/MangoHud")), [Path::new("/x/MangoHud/presets.conf"), Path::new("/x/MangoHud/MangoHud.conf")]);
    }

    #[test]
    fn normalizing_old_or_edited_layouts() {
        let mut ov = Overlay { position: "middle-center".into(), level: 9, ..Default::default() };
        ov.rows.retain(|r| r.id != "time");
        ov.rows.push(Row { id: "gpu_stats".into(), on: false, sensor: None });
        ov.rows.push(Row { id: "no_display".into(), on: true, sensor: None });
        ov.rows.push(sensor("/etc/passwd", "x"));
        let n = ov.normalized();
        assert_eq!(n.rows.len(), ROWS.len());
        assert!(n.rows.iter().filter(|r| r.id == "gpu_stats").count() == 1 && n.shows("gpu_stats"));
        assert!(n.rows.last().is_some_and(|r| r.id == "time" && !r.on));
        assert_eq!((n.position.as_str(), n.level), ("top-left", 4));
    }

    #[test]
    fn foreign_files_are_kept() {
        let dir = std::env::temp_dir().join(format!("cinder-ov-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let p = dir.join("MangoHud.conf");
        fs::write(&p, "fps\n").unwrap();
        assert!(keep_foreign(&p).unwrap());
        assert!(!p.exists());
        let kept: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].path()).unwrap(), "fps\n");
        fs::write(&p, format!("{MARK}\nfps\n")).unwrap();
        assert!(!keep_foreign(&p).unwrap());
        assert!(p.exists());
        fs::write(&p, format!("{OLD_MARK}. Change it on HW Stats' Game overlay page\nfps\n")).unwrap();
        keep_foreign(&p).unwrap();
        assert!(p.exists(), "files written before the rename are still ours");
        // Remove puts the newest set-aside copy back, and only in place of a file of Cinder's
        fs::write(dir.join("MangoHud.conf.bak-99"), "older\n").unwrap();
        fs::write(dir.join("MangoHud.conf.bak-copy"), "not Cinder's\n").unwrap();
        remove_at(&p).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "fps\n");
        remove_at(&p).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "fps\n", "the user's own file stays");
        fs::write(&p, format!("{MARK}\n")).unwrap();
        remove_at(&p).unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "older\n");
        fs::write(&p, format!("{MARK}\n")).unwrap();
        remove_at(&p).unwrap();
        assert!(!p.exists(), "no other copy of Cinder's making is left");
        fs::remove_dir_all(&dir).unwrap();
    }
}
