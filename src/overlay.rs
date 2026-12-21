//! The in-game overlay. SteamOS's Performance Overlay is MangoHud, which takes a user layout for any of
//! Steam's overlay levels from ~/.config/MangoHud/presets.conf; desktop-mode games started with
//! `mangohud %command%` read MangoHud.conf. Both get the layout designed on the Game overlay page.

use crate::settings::{home, save_atomic};
use crate::tune::STATUS_FILE;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

const MARK: &str = "# Written by Cinder";
const OLD_MARK: &str = "# Written by HW Stats"; // files written before the rename

/// MangoHud's anchors on a 3×3 grid; it has no centre position.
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

/// Windows draws the overlay itself (src/hud.rs) from outside the game, so it has no FPS, frame times or game
/// details, and Windows shares no processor power (or temperature, see `part_ok`).
pub fn row_ok(id: &str) -> bool {
    !cfg!(windows) || !["cpu_power", "total_power", "fps", "frame_timing", "engine_version", "wine"].contains(&id)
}

pub fn part_ok(part: &str) -> bool {
    !cfg!(windows) || !["cpu_temp", "procmem", "frametime"].contains(&part)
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

    pub fn shows(&self, id: &str) -> bool {
        self.rows.iter().any(|r| r.id == id && r.on)
    }

    pub fn has(&self, part: &str) -> bool {
        self.parts.contains(part)
    }

    /// The MangoHud options for this layout, one per line, in drawing order.
    /// `gpu_power` is the GPU's hwmon power file (as a glob), for the total.
    pub fn options(&self, fahrenheit: bool, gpu_power: Option<&str>) -> Vec<String> {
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
        let status = format!("awk -F'\"cpu_w\":' 'FNR==NR{{c=$2+0;next}}{{g=$1/1e6}}END{{printf \"%.0f W\",c+g}}' {STATUS_FILE}");
        for r in self.rows.iter().filter(|r| r.on) {
            match (r.id.as_str(), &r.sensor) {
                ("cpu_power", _) => {
                    o.push("custom_text=CPU power".into());
                    o.push(format!("exec={status}"));
                }
                ("total_power", _) => {
                    o.push("custom_text=Total power".into());
                    o.push(format!("exec={status}{}", gpu_power.filter(|p| safe_path(p)).map_or(String::new(), |p| format!(" {p}"))));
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

pub fn presets_path() -> PathBuf {
    home().join(".config/MangoHud/presets.conf")
}

pub fn desktop_path() -> PathBuf {
    home().join(".config/MangoHud/MangoHud.conf")
}

fn ours(path: &Path) -> bool {
    fs::read_to_string(path).is_ok_and(|s| s.starts_with(MARK) || s.starts_with(OLD_MARK))
}

/// A file Cinder didn't write is set aside, not overwritten.
fn keep_foreign(path: &Path) -> std::io::Result<()> {
    if path.exists() && !ours(path) {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        fs::rename(path, path.with_extension(format!("conf.bak-{t}")))?;
    }
    Ok(())
}

/// Whether the overlay files are in place.
pub fn written() -> bool {
    ours(&presets_path())
}

/// Write the layout for Steam's chosen overlay level and for desktop-mode games.
pub fn write(o: &Overlay, fahrenheit: bool, gpu_power: Option<&str>) -> std::io::Result<()> {
    let lines = o.options(fahrenheit, gpu_power).join("\n");
    let level = o.level.clamp(1, 4);
    let head = format!("{MARK}. Change it on Cinder's Game overlay page; edits made here get replaced.\n");
    for (path, body) in [
        (presets_path(), format!("{head}# Steam's Performance Overlay, level {level}. Other levels keep Steam's layouts.\n[preset {level}]\n{lines}\n")),
        (desktop_path(), format!("{head}# Desktop-mode games with the launch option: mangohud %command%\n{lines}\n")),
    ] {
        keep_foreign(&path)?;
        save_atomic(&path, body.as_bytes())?;
    }
    Ok(())
}

/// Put Steam's own layouts back.
pub fn remove() -> std::io::Result<()> {
    for p in [presets_path(), desktop_path()] {
        if ours(&p) {
            fs::remove_file(&p)?;
        }
    }
    Ok(())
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
        let o = Overlay::default().options(false, Some("/sys/devices/pci0000:00/0000:03:00.0/hwmon/hwmon*/power1_average"));
        let has = |l: &str| o.iter().any(|x| x == l);
        assert!(has("legacy_layout=0") && has("position=top-left") && has("background_alpha=0.50") && has("gpu_color=2E9762"));
        // lines in order, each followed by its readings
        let at = |l: &str| o.iter().position(|x| x == l).unwrap();
        assert!(at("gpu_stats") < at("gpu_temp") && at("gpu_power") < at("cpu_stats") && at("cpu_temp") < at("custom_text=CPU power"));
        assert!(at("fps") < at("frametime") && at("frametime") < at("frame_timing"));
        assert!(!has("gpu_mem_temp") && !has("core_load") && !has("gpu_stats=0") && !has("temp_fahrenheit"));
        assert!(o[at("custom_text=CPU power") + 1].starts_with("exec=awk -F'\"cpu_w\":'"));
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
        let o = ov.options(true, Some("/sys/devices/gpu/hwmon/hwmon*/power1_average"));
        for l in ["gpu_stats=0", "cpu_stats=0", "fps=0", "frame_timing=0", "horizontal", "temp_fahrenheit", "time", "custom_text=Liquidexec=rm -rf ~"] {
            assert!(o.contains(&l.to_string()), "missing {l}: {o:?}");
        }
        assert!(o.iter().any(|l| l.ends_with("{printf \"%.0f°F\", $1/1000*1.8+32}' /sys/devices/platform/nct6775.656/hwmon/hwmon*/temp1_input")));
        assert!(o.iter().any(|l| l.ends_with("/run/cinder/status.json /sys/devices/gpu/hwmon/hwmon*/power1_average")));
        assert!(!o.iter().any(|l| l.contains("reboot") || l.contains("Bad")));
        assert!(o.iter().all(|l| !l.contains('\n')));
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
        keep_foreign(&p).unwrap();
        assert!(!p.exists());
        let kept: Vec<_> = fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(kept.len(), 1);
        assert_eq!(fs::read_to_string(kept[0].path()).unwrap(), "fps\n");
        fs::write(&p, format!("{MARK}\nfps\n")).unwrap();
        keep_foreign(&p).unwrap();
        assert!(p.exists());
        fs::write(&p, format!("{OLD_MARK}. Change it on HW Stats' Game overlay page\nfps\n")).unwrap();
        keep_foreign(&p).unwrap();
        assert!(p.exists(), "files written before the rename are still ours");
        fs::remove_dir_all(&dir).unwrap();
    }
}
