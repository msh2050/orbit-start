//! Persistent settings, themes, and shareable layouts.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::gfx::Color;

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    TwoPane,
    Compact,
    Dashboard,
    /// Widgets on the left, the full app list always visible on the right.
    Apps,
}

/// How the Windows taskbar is shaped. Applied from outside Explorer by
/// clipping the taskbar window, so it is fully reversible.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum TaskbarStyle {
    Default,
    Rounded,
    Islands,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    BottomCenter,
    BottomLeft,
    BottomRight,
    Center,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Backdrop {
    Acrylic,
    Blur,
    Mica,
    Solid,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Widget {
    Clock,
    Gauges,
    WorldClocks,
    Calendar,
    News,
    Pinned,
    Notes,
    Calculator,
    Recent,
    Workspaces,
    OpenWindows,
    Closed,
    Groups,
    Drives,
    Run,
    Folder,
    /// Every custom and automatic group as its own box.
    Boxes,
    /// Number of devices on the Wi-Fi network.
    Wifi,
    Frequent,
}

impl Widget {
    pub const ALL: [Widget; 19] = [
        Widget::Clock,
        Widget::Gauges,
        Widget::WorldClocks,
        Widget::Calendar,
        Widget::News,
        Widget::Pinned,
        Widget::Notes,
        Widget::Calculator,
        Widget::Recent,
        Widget::Workspaces,
        Widget::OpenWindows,
        Widget::Closed,
        Widget::Groups,
        Widget::Drives,
        Widget::Run,
        Widget::Folder,
        Widget::Boxes,
        Widget::Wifi,
        Widget::Frequent,
    ];
    pub fn label(&self) -> &'static str {
        match self {
            Widget::Clock => "Clock",
            Widget::Gauges => "System stats",
            Widget::WorldClocks => "World clocks",
            Widget::Calendar => "Calendar",
            Widget::News => "News feed",
            Widget::Pinned => "Pinned apps",
            Widget::Notes => "Notes",
            Widget::Calculator => "Calculator",
            Widget::Recent => "Recent files",
            Widget::Workspaces => "Workspaces",
            Widget::OpenWindows => "Open windows",
            Widget::Closed => "Recently closed apps",
            Widget::Groups => "App groups (suggested)",
            Widget::Drives => "Drives",
            Widget::Run => "Run command",
            Widget::Folder => "Downloads folder",
            Widget::Boxes => "My groups (as boxes)",
            Widget::Wifi => "Wi-Fi devices",
            Widget::Frequent => "Frequently used",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Page {
    #[serde(deserialize_with = "known_widgets")]
    pub widgets: Vec<Widget>,
}

/// Skips widgets this version does not know, so that a file from a newer one
/// (or a typing mistake) does not cost the user everything else in it.
fn known_widgets<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Widget>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(all.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect())
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct WorldClock {
    pub label: String,
    /// Windows time zone id, e.g. "GMT Standard Time". Empty means local time.
    pub tz: String,
}

/// A named set of apps (a group). With `publisher` set it is an automatic
/// group: every installed app from that publisher belongs to it, including
/// apps installed later.
#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
pub struct Workspace {
    pub name: String,
    pub apps: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub publisher: String,
}

pub const MAX_CLOCKS: usize = 5;

/// Cities offered when adding a world clock: (city, country, Windows time zone id).
/// An empty id means the PC's own time zone.
pub const CITIES: [(&str, &str, &str); 80] = [
    ("Local", "This PC", ""),
    ("Baghdad", "Iraq", "Arabic Standard Time"),
    ("Erbil", "Iraq", "Arabic Standard Time"),
    ("Basra", "Iraq", "Arabic Standard Time"),
    ("Riyadh", "Saudi Arabia", "Arab Standard Time"),
    ("Mecca", "Saudi Arabia", "Arab Standard Time"),
    ("Kuwait City", "Kuwait", "Arab Standard Time"),
    ("Doha", "Qatar", "Arab Standard Time"),
    ("Manama", "Bahrain", "Arab Standard Time"),
    ("Dubai", "United Arab Emirates", "Arabian Standard Time"),
    ("Abu Dhabi", "United Arab Emirates", "Arabian Standard Time"),
    ("Muscat", "Oman", "Arabian Standard Time"),
    ("Amman", "Jordan", "Jordan Standard Time"),
    ("Damascus", "Syria", "Syria Standard Time"),
    ("Beirut", "Lebanon", "Middle East Standard Time"),
    ("Jerusalem", "", "Israel Standard Time"),
    ("Cairo", "Egypt", "Egypt Standard Time"),
    ("Khartoum", "Sudan", "Sudan Standard Time"),
    ("Tripoli", "Libya", "Libya Standard Time"),
    ("Tunis", "Tunisia", "W. Central Africa Standard Time"),
    ("Algiers", "Algeria", "W. Central Africa Standard Time"),
    ("Casablanca", "Morocco", "Morocco Standard Time"),
    ("Tehran", "Iran", "Iran Standard Time"),
    ("Istanbul", "Turkey", "Turkey Standard Time"),
    ("Ankara", "Turkey", "Turkey Standard Time"),
    ("Toronto", "Canada", "Eastern Standard Time"),
    ("Ottawa", "Canada", "Eastern Standard Time"),
    ("Montreal", "Canada", "Eastern Standard Time"),
    ("Vancouver", "Canada", "Pacific Standard Time"),
    ("Calgary", "Canada", "Mountain Standard Time"),
    ("Edmonton", "Canada", "Mountain Standard Time"),
    ("Winnipeg", "Canada", "Central Standard Time"),
    ("Regina", "Canada", "Canada Central Standard Time"),
    ("Halifax", "Canada", "Atlantic Standard Time"),
    ("St. John's", "Canada", "Newfoundland Standard Time"),
    ("New York", "United States", "Eastern Standard Time"),
    ("Washington", "United States", "Eastern Standard Time"),
    ("Chicago", "United States", "Central Standard Time"),
    ("Houston", "United States", "Central Standard Time"),
    ("Denver", "United States", "Mountain Standard Time"),
    ("Phoenix", "United States", "US Mountain Standard Time"),
    ("Los Angeles", "United States", "Pacific Standard Time"),
    ("San Francisco", "United States", "Pacific Standard Time"),
    ("Anchorage", "United States", "Alaskan Standard Time"),
    ("Honolulu", "United States", "Hawaiian Standard Time"),
    ("Mexico City", "Mexico", "Central Standard Time (Mexico)"),
    ("Bogotá", "Colombia", "SA Pacific Standard Time"),
    ("São Paulo", "Brazil", "E. South America Standard Time"),
    ("Buenos Aires", "Argentina", "Argentina Standard Time"),
    ("London", "United Kingdom", "GMT Standard Time"),
    ("Dublin", "Ireland", "GMT Standard Time"),
    ("Lisbon", "Portugal", "GMT Standard Time"),
    ("Paris", "France", "Romance Standard Time"),
    ("Madrid", "Spain", "Romance Standard Time"),
    ("Brussels", "Belgium", "Romance Standard Time"),
    ("Berlin", "Germany", "W. Europe Standard Time"),
    ("Amsterdam", "Netherlands", "W. Europe Standard Time"),
    ("Rome", "Italy", "W. Europe Standard Time"),
    ("Stockholm", "Sweden", "W. Europe Standard Time"),
    ("Vienna", "Austria", "W. Europe Standard Time"),
    ("Athens", "Greece", "GTB Standard Time"),
    ("Kyiv", "Ukraine", "FLE Standard Time"),
    ("Moscow", "Russia", "Russian Standard Time"),
    ("Lagos", "Nigeria", "W. Central Africa Standard Time"),
    ("Nairobi", "Kenya", "E. Africa Standard Time"),
    ("Johannesburg", "South Africa", "South Africa Standard Time"),
    ("Karachi", "Pakistan", "Pakistan Standard Time"),
    ("Kabul", "Afghanistan", "Afghanistan Standard Time"),
    ("New Delhi", "India", "India Standard Time"),
    ("Mumbai", "India", "India Standard Time"),
    ("Dhaka", "Bangladesh", "Bangladesh Standard Time"),
    ("Bangkok", "Thailand", "SE Asia Standard Time"),
    ("Jakarta", "Indonesia", "SE Asia Standard Time"),
    ("Kuala Lumpur", "Malaysia", "Singapore Standard Time"),
    ("Singapore", "Singapore", "Singapore Standard Time"),
    ("Beijing", "China", "China Standard Time"),
    ("Seoul", "South Korea", "Korea Standard Time"),
    ("Tokyo", "Japan", "Tokyo Standard Time"),
    ("Sydney", "Australia", "AUS Eastern Standard Time"),
    ("Auckland", "New Zealand", "New Zealand Standard Time"),
];

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Config {
    /// Missing in files written by the first release, which reads as 0.
    #[serde(default)]
    pub version: u32,
    pub taskbar_style: TaskbarStyle,
    pub hook_start_button: bool,
    /// Start with Windows. The app registers itself on launch when this is on.
    pub autostart: bool,
    /// Show network speed, CPU, memory and folder buttons in the taskbar's free space.
    pub taskbar_info: bool,
    /// Also show how many devices are on the Wi-Fi network there.
    pub taskbar_wifi: bool,
    /// How the system stats widget looks: "graphs" or "rings".
    pub stats_style: String,
    pub workspaces: Vec<Workspace>,
    /// How many times each app was opened from this menu.
    pub launches: std::collections::BTreeMap<String, u32>,
    pub run_history: Vec<String>,
    pub style: Style,
    pub position: Position,
    pub backdrop: Backdrop,
    pub theme: String,
    pub tint_opacity: f32,
    /// "system" or a hex colour such as "#3b9cff".
    pub accent: String,
    pub scale: f32,
    pub icon_size: f32,
    pub hook_win_key: bool,
    pub show_seconds: bool,
    pub clock_24h: bool,
    /// "software" keeps memory lowest; "gpu" uses the graphics card.
    pub renderer: String,
    pub pages: Vec<Page>,
    pub gauges: Vec<String>,
    pub world_clocks: Vec<WorldClock>,
    pub news_title: String,
    pub news_url: String,
    /// Web search address; `{}` is replaced with the query.
    pub web_search: String,
    pub pinned: Vec<String>,
    pub pinned_initialized: bool,
    pub notes: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            version: 6,
            taskbar_style: TaskbarStyle::Default,
            hook_start_button: true,
            autostart: false,
            taskbar_info: true,
            taskbar_wifi: true,
            stats_style: "graphs".into(),
            workspaces: Vec::new(),
            launches: Default::default(),
            run_history: Vec::new(),
            style: Style::TwoPane,
            position: Position::BottomCenter,
            backdrop: Backdrop::Acrylic,
            theme: "midnight".into(),
            tint_opacity: 0.72,
            accent: "#3b9cff".into(),
            scale: 1.0,
            icon_size: 40.0,
            hook_win_key: true,
            show_seconds: true,
            clock_24h: false,
            renderer: "software".into(),
            pages: vec![
                Page { widgets: vec![Widget::Clock, Widget::Gauges, Widget::Wifi, Widget::Pinned, Widget::Frequent, Widget::Drives, Widget::Run] },
                Page { widgets: vec![Widget::Groups, Widget::Folder, Widget::News] },
                Page { widgets: vec![Widget::WorldClocks, Widget::Calendar, Widget::Notes] },
                Page { widgets: vec![Widget::Calculator, Widget::Recent, Widget::OpenWindows, Widget::Closed] },
            ],
            gauges: vec!["cpu".into(), "gpu".into(), "mem".into(), "vram".into(), "net".into()],
            world_clocks: vec![
                WorldClock { label: "Local".into(), tz: String::new() },
                WorldClock { label: "London".into(), tz: "GMT Standard Time".into() },
                WorldClock { label: "New York".into(), tz: "Eastern Standard Time".into() },
                WorldClock { label: "Tokyo".into(), tz: "Tokyo Standard Time".into() },
            ],
            news_title: "NASA".into(),
            news_url: "https://www.nasa.gov/feed/".into(),
            web_search: "https://www.google.com/search?q={}".into(),
            pinned: Vec::new(),
            pinned_initialized: false,
            notes: String::new(),
        }
    }
}

/// The part of the configuration that describes a layout. This is what gets
/// exported and imported; it deliberately leaves out notes and pinned apps.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct Layout {
    pub orbit_layout: u32,
    pub taskbar_style: TaskbarStyle,
    pub style: Style,
    pub position: Position,
    pub backdrop: Backdrop,
    pub theme: String,
    pub tint_opacity: f32,
    pub accent: String,
    pub scale: f32,
    pub icon_size: f32,
    pub show_seconds: bool,
    pub clock_24h: bool,
    pub pages: Vec<Page>,
    pub gauges: Vec<String>,
    pub world_clocks: Vec<WorldClock>,
    pub news_title: String,
    pub news_url: String,
}

impl Default for Layout {
    fn default() -> Self {
        Config::default().layout()
    }
}

impl Config {
    /// Settings live in the user profile, outside AppData: Windows redirects
    /// AppData writes of sandboxed (packaged) apps into a private copy, which
    /// would give a sandboxed launch and a normal launch different settings.
    pub fn dir() -> PathBuf {
        let base = std::env::var_os("USERPROFILE").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join(".orbit-start")
    }

    /// Where earlier releases kept the settings file.
    fn legacy_path() -> PathBuf {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        base.join("OrbitStart").join("config.json")
    }

    pub fn path() -> PathBuf {
        Self::dir().join("config.json")
    }

    pub fn load() -> Config {
        if !Self::path().exists() && Self::legacy_path().exists() {
            let _ = std::fs::create_dir_all(Self::dir());
            let _ = std::fs::copy(Self::legacy_path(), Self::path());
        }
        KEEP_FILE.store(false, std::sync::atomic::Ordering::Relaxed);
        match Self::read() {
            Ok(c) => {
                // A known-good copy to fall back on.
                let _ = std::fs::copy(Self::path(), Self::last_good());
                c
            }
            Err(Broken::Missing) => Self::upgrade(Config::default()),
            Err(Broken::Content) => {
                // Keep the damaged file for the user; go on with the last good one.
                let _ = std::fs::copy(Self::path(), Self::dir().join("config.json.bad"));
                std::fs::read(Self::last_good()).ok().and_then(|b| Self::parse(&b)).unwrap_or_default()
            }
            Err(Broken::Unreadable) => {
                // The real settings are still there: never write over them.
                KEEP_FILE.store(true, std::sync::atomic::Ordering::Relaxed);
                // Counts as edited, so the next opening of the menu tries again.
                *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = None;
                Config::default()
            }
        }
    }

    fn last_good() -> PathBuf {
        Self::dir().join("config.last-good.json")
    }

    fn read() -> Result<Config, Broken> {
        for attempt in 0..5 {
            match std::fs::read(Self::path()) {
                Ok(b) => {
                    *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Self::modified();
                    return Self::parse(&b).ok_or(Broken::Content);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Err(Broken::Missing),
                // Briefly locked, for example by a backup or virus scanner.
                Err(_) if attempt < 4 => std::thread::sleep(std::time::Duration::from_millis(60)),
                Err(_) => {}
            }
        }
        Err(Broken::Unreadable)
    }

    fn parse(bytes: &[u8]) -> Option<Config> {
        // Some editors put a byte order mark in front.
        let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
        serde_json::from_slice(bytes).ok().map(Self::upgrade)
    }

    fn modified() -> Option<std::time::SystemTime> {
        std::fs::metadata(Self::path()).and_then(|m| m.modified()).ok()
    }

    /// The settings again, if something else changed the file since we last
    /// read or wrote it (the user can edit it by hand).
    pub fn reload_if_edited() -> Option<Config> {
        let now = Self::modified()?;
        if *SEEN.lock().unwrap_or_else(|e| e.into_inner()) == Some(now) {
            return None;
        }
        match Self::read() {
            Ok(c) => {
                KEEP_FILE.store(false, std::sync::atomic::Ordering::Relaxed);
                let _ = std::fs::copy(Self::path(), Self::last_good());
                Some(c)
            }
            Err(Broken::Content) => {
                let _ = std::fs::copy(Self::path(), Self::dir().join("config.json.bad"));
                None
            }
            Err(_) => None,
        }
    }

    /// Brings settings written by an earlier version up to date.
    fn upgrade(mut c: Config) -> Config {
        if c.version < 3 {
            // Settings from an earlier release. If the pages were never edited,
            // move to the current default pages; either way pick up the net gauge.
            use Widget::*;
            let v1 = vec![vec![Clock, Gauges, News, Pinned], vec![WorldClocks, Calendar, Notes], vec![Calculator, Recent]];
            let mut v2 = v1.clone();
            v2.push(vec![Workspaces, OpenWindows, Closed]);
            let current: Vec<Vec<Widget>> = c.pages.iter().map(|p| p.widgets.clone()).collect();
            if current == v1 || current == v2 {
                c.pages = Config::default().pages;
            } else if !current.iter().flatten().any(|w| *w == Groups) && c.pages.len() < 8 {
                // Customized pages: add the new widgets as a second page.
                c.pages.insert(1.min(c.pages.len()), Page { widgets: vec![Groups, Drives, Run, Folder] });
            }
            if c.gauges == ["cpu", "mem", "gpu", "disk"] {
                c.gauges = Config::default().gauges;
            }
            c.version = 3;
        }
        if c.version < 4 {
            // Video memory joined the stats; add it to the stock gauge list.
            if c.gauges == ["cpu", "mem", "gpu", "net"] {
                c.gauges = Config::default().gauges;
            }
            c.version = 4;
        }
        if c.version < 5 {
            c.add_wifi_widget();
            c.version = 5;
        }
        if c.version < 6 {
            c.add_frequent_widget();
            c.version = 6;
        }
        c.sanitize();
        c
    }

    /// Puts the Wi-Fi widget below the stats, or on top of the first page.
    fn add_wifi_widget(&mut self) {
        if self.pages.iter().any(|p| p.widgets.contains(&Widget::Wifi)) {
            return;
        }
        for p in &mut self.pages {
            if let Some(i) = p.widgets.iter().position(|w| *w == Widget::Gauges) {
                p.widgets.insert(i + 1, Widget::Wifi);
                return;
            }
        }
        if let Some(p) = self.pages.first_mut() {
            p.widgets.insert(0, Widget::Wifi);
        }
    }

    /// Puts the frequently used apps below the pinned ones, or on top of the
    /// first page.
    fn add_frequent_widget(&mut self) {
        if self.pages.iter().any(|p| p.widgets.contains(&Widget::Frequent)) {
            return;
        }
        if let Some(p) = self.pages.first_mut() {
            let at = p.widgets.iter().position(|w| *w == Widget::Pinned).map_or(0, |i| i + 1);
            p.widgets.insert(at, Widget::Frequent);
        }
    }

    /// Writes a new file and then swaps it in, so that a crash or power cut
    /// never leaves half a file. False when it could not be written.
    pub fn save(&self) -> bool {
        use std::io::Write;
        if DEMO.load(std::sync::atomic::Ordering::Relaxed) || KEEP_FILE.load(std::sync::atomic::Ordering::Relaxed) {
            return true;
        }
        let _ = std::fs::create_dir_all(Self::dir());
        let tmp = Self::dir().join("config.json.tmp");
        let Ok(s) = serde_json::to_string_pretty(self) else { return false };
        // Edited by hand while the menu had changes of its own: keep that version.
        let on_disk = Self::modified();
        if on_disk.is_some() && on_disk != *SEEN.lock().unwrap_or_else(|e| e.into_inner()) {
            let _ = std::fs::copy(Self::path(), Self::dir().join("config.edited.json"));
        }
        let written = std::fs::File::create(&tmp)
            .and_then(|mut f| f.write_all(s.as_bytes()).and_then(|_| f.sync_all()))
            .and_then(|_| std::fs::rename(&tmp, Self::path()));
        if written.is_ok() {
            *SEEN.lock().unwrap_or_else(|e| e.into_inner()) = Self::modified();
            let _ = std::fs::write(Self::last_good(), s);
        }
        written.is_ok()
    }

    pub fn sanitize(&mut self) {
        self.scale = self.scale.clamp(0.7, 1.6);
        self.tint_opacity = self.tint_opacity.clamp(0.0, 1.0);
        self.icon_size = self.icon_size.clamp(24.0, 64.0);
        if self.pages.is_empty() {
            self.pages = Config::default().pages;
        }
        // Limits for layouts that come from someone else's file.
        self.pages.truncate(8);
        for p in &mut self.pages {
            p.widgets.truncate(MAX_WIDGETS);
        }
        self.gauges.truncate(5);
        self.world_clocks.truncate(MAX_CLOCKS);
    }

    pub fn layout(&self) -> Layout {
        Layout {
            orbit_layout: 1,
            taskbar_style: self.taskbar_style,
            style: self.style,
            position: self.position,
            backdrop: self.backdrop,
            theme: self.theme.clone(),
            tint_opacity: self.tint_opacity,
            accent: self.accent.clone(),
            scale: self.scale,
            icon_size: self.icon_size,
            show_seconds: self.show_seconds,
            clock_24h: self.clock_24h,
            pages: self.pages.clone(),
            gauges: self.gauges.clone(),
            world_clocks: self.world_clocks.clone(),
            news_title: self.news_title.clone(),
            news_url: self.news_url.clone(),
        }
    }

    pub fn apply_layout(&mut self, l: Layout) {
        self.taskbar_style = l.taskbar_style;
        self.style = l.style;
        self.position = l.position;
        self.backdrop = l.backdrop;
        self.theme = l.theme;
        self.tint_opacity = l.tint_opacity;
        self.accent = l.accent;
        self.scale = l.scale;
        self.icon_size = l.icon_size;
        self.show_seconds = l.show_seconds;
        self.clock_24h = l.clock_24h;
        self.pages = l.pages;
        self.gauges = l.gauges;
        self.world_clocks = l.world_clocks;
        self.news_title = l.news_title;
        self.news_url = l.news_url;
        self.sanitize();
    }
}

/// Most widgets a page can have.
pub const MAX_WIDGETS: usize = 24;

enum Broken {
    Missing,
    /// The file exists but cannot be opened right now.
    Unreadable,
    /// The file is not valid settings.
    Content,
}

/// Set when the settings could not be read: saving would destroy them.
static KEEP_FILE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Modification time of the settings file as we last read or wrote it.
static SEEN: std::sync::Mutex<Option<std::time::SystemTime>> = std::sync::Mutex::new(None);

/// Set for `--demo` runs (screenshots): settings are never written.
pub static DEMO: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    pub faint: Color,
    /// Fill used for hover states and cards (drawn with low alpha).
    pub card: Color,
    pub field: Color,
    pub accent: Color,
}

pub const THEMES: [(&str, &str, u32); 6] = [
    ("midnight", "Midnight", 0x15233b),
    ("graphite", "Graphite", 0x1f2125),
    ("wine", "Wine", 0x3b1a28),
    ("forest", "Forest", 0x13291f),
    ("ocean", "Ocean", 0x0e2b3b),
    ("light", "Light", 0xf2f4f8),
];

pub const ACCENTS: [u32; 7] = [0x3b9cff, 0x8b6cff, 0xff5fa2, 0xff8a3d, 0x34c38f, 0x22c1c3, 0xf2c14e];

impl Theme {
    pub fn from(cfg: &Config, system_accent: Color) -> Theme {
        let (id, _, hex) = THEMES.iter().find(|t| t.0 == cfg.theme).copied().unwrap_or(THEMES[0]);
        let light = id == "light";
        let accent = if cfg.accent == "system" {
            system_accent
        } else {
            Color::parse(&cfg.accent).unwrap_or(Color::rgb(ACCENTS[0]))
        };
        if light {
            Theme {
                light,
                bg: Color::rgb(hex),
                fg: Color::rgb(0x14171c),
                dim: Color::rgb(0x14171c).a(0.66),
                faint: Color::rgb(0x14171c).a(0.14),
                card: Color::rgb(0x000000),
                field: Color::rgb(0xffffff).a(0.75),
                accent,
            }
        } else {
            Theme {
                light,
                bg: Color::rgb(hex),
                fg: Color::rgb(0xffffff),
                dim: Color::rgb(0xffffff).a(0.68),
                faint: Color::rgb(0xffffff).a(0.16),
                card: Color::rgb(0xffffff),
                field: Color::rgb(0x000000).a(0.55),
                accent,
            }
        }
    }
}

/// Built-in layout gallery: ready-made looks that can be applied in one click.
pub fn presets() -> Vec<(&'static str, Layout)> {
    use Widget::*;
    let base = Config::default().layout();
    let make = |style: Style, theme: &str, accent: &str, tint: f32, pages: Vec<Vec<Widget>>| Layout {
        style,
        theme: theme.into(),
        accent: accent.into(),
        tint_opacity: tint,
        pages: pages.into_iter().map(|widgets| Page { widgets }).collect(),
        ..base.clone()
    };
    vec![
        ("Classic", base.clone()),
        (
            "Dashboard",
            make(Style::Dashboard, "graphite", "#3b9cff", 0.8, vec![
                vec![Calendar, WorldClocks, Groups, Gauges, Drives, Notes],
                vec![News, Folder, Run, OpenWindows, Closed, Calculator],
            ]),
        ),
        (
            "App list",
            make(Style::Apps, "wine", "#ff8a3d", 0.74, vec![vec![Groups, Folder], vec![Clock, Gauges, Drives, Run]]),
        ),
        ("Minimal", make(Style::Compact, "graphite", "#22c1c3", 0.6, vec![vec![Clock, Pinned], vec![Notes]])),
        (
            "System monitor",
            make(Style::TwoPane, "forest", "#34c38f", 0.75, vec![vec![Gauges, OpenWindows, Closed], vec![Clock, Pinned]]),
        ),
        (
            "Daylight",
            make(Style::Compact, "light", "#8b6cff", 0.8, vec![vec![Clock, Calendar, Notes], vec![News, Pinned]]),
        ),
        (
            "Focus",
            make(Style::TwoPane, "wine", "#ff5fa2", 0.78, vec![vec![WorldClocks, Notes, Calculator], vec![Workspaces, Pinned]]),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole life of the settings file, in a folder of its own.
    #[test]
    fn the_settings_file_is_never_lost() {
        use std::os::windows::fs::OpenOptionsExt;
        let home = std::env::temp_dir().join(format!("orbit-test-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        // The only test that looks at these variables.
        std::env::set_var("USERPROFILE", &home);
        std::env::set_var("APPDATA", &home);
        let text = || std::fs::read_to_string(Config::path()).unwrap();

        // First run, then a change of ours.
        let mut c = Config::load();
        assert_eq!(c.notes, Config::default().notes);
        c.notes = "first".into();
        assert!(c.save());
        assert!(Config::reload_if_edited().is_none(), "our own save is not an outside edit");
        assert_eq!(Config::load().notes, "first");

        // Someone edits the file by hand.
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(Config::path(), text().replace("first", "by hand")).unwrap();
        assert_eq!(Config::reload_if_edited().unwrap().notes, "by hand");
        assert!(Config::reload_if_edited().is_none());

        // The file is locked: go on, but never write over it.
        let lock = std::fs::OpenOptions::new().read(true).share_mode(0).open(Config::path()).unwrap();
        let c = Config::load();
        drop(lock);
        c.save();
        assert!(text().contains("by hand"));
        // Once it can be read again, it is, and saving works again.
        let mut c = Config::reload_if_edited().unwrap();
        assert_eq!(c.notes, "by hand");
        c.notes = "saved later".into();
        assert!(c.save());
        assert_eq!(Config::load().notes, "saved later");

        // Edited outside while we had changes too: both versions survive.
        std::thread::sleep(std::time::Duration::from_millis(30));
        std::fs::write(Config::path(), text().replace("saved later", "outside")).unwrap();
        c.notes = "ours".into();
        assert!(c.save());
        assert!(text().contains("ours"));
        assert!(std::fs::read_to_string(Config::dir().join("config.edited.json")).unwrap().contains("outside"));

        // The file is cut short: the last good settings, and the rest kept.
        let half = text()[..200].to_string();
        std::fs::write(Config::path(), &half).unwrap();
        assert_eq!(Config::load().notes, "ours");
        assert_eq!(std::fs::read_to_string(Config::dir().join("config.json.bad")).unwrap(), half);

        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn unknown_widgets_and_a_byte_order_mark_do_not_lose_settings() {
        let json = "\u{feff}{\"version\":5,\"notes\":\"ملاحظة\",\"pages\":[{\"widgets\":[\"clock\",\"hologram\",\"notes\"]}]}";
        let c = Config::parse(json.as_bytes()).unwrap();
        assert_eq!(c.notes, "ملاحظة");
        assert!(c.pages[0].widgets == [Widget::Frequent, Widget::Clock, Widget::Notes]);
        assert!(Config::parse(b"{\"notes\": \"cut of").is_none());
        assert!(Config::parse(b"").is_none());
    }

    #[test]
    fn wifi_widget_joins_existing_pages_once() {
        let mut c = Config::default();
        c.pages = vec![
            Page { widgets: vec![Widget::Notes] },
            Page { widgets: vec![Widget::Clock, Widget::Gauges, Widget::News] },
        ];
        c.add_wifi_widget();
        c.add_wifi_widget();
        assert!(c.pages[0].widgets == [Widget::Notes]);
        assert!(c.pages[1].widgets == [Widget::Clock, Widget::Gauges, Widget::Wifi, Widget::News]);
    }

    #[test]
    fn frequent_apps_join_the_first_page_once() {
        let mut c = Config::default();
        c.pages = vec![Page { widgets: vec![Widget::Clock, Widget::Pinned, Widget::Run] }, Page { widgets: vec![Widget::Notes] }];
        c.add_frequent_widget();
        c.add_frequent_widget();
        assert!(c.pages[0].widgets == [Widget::Clock, Widget::Pinned, Widget::Frequent, Widget::Run]);
        assert!(c.pages[1].widgets == [Widget::Notes]);
    }

    #[test]
    fn city_zones_exist() {
        // Every zone in the city list must be a real Windows time zone.
        for (city, _, tz) in CITIES {
            if !tz.is_empty() {
                assert!(crate::sysinfo::find_tz(tz).is_some(), "{city}: unknown time zone {tz}");
            }
        }
    }
}
