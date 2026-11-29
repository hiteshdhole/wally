//! Configuration, saved state and wallpaper discovery.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    env, fs,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;

pub const EXTS: &[&str] = &["jpg", "jpeg", "png", "webp", "gif", "bmp", "tif", "tiff"];

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Transition {
    None,
    Fade,
    Left,
    Right,
    Top,
    Bottom,
    Grow,
    Outer,
    Random,
}

impl Transition {
    pub const ALL: [Transition; 9] = [
        Transition::Random,
        Transition::Fade,
        Transition::Grow,
        Transition::Outer,
        Transition::Left,
        Transition::Right,
        Transition::Top,
        Transition::Bottom,
        Transition::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Fade => "fade",
            Self::Left => "wipe left",
            Self::Right => "wipe right",
            Self::Top => "wipe down",
            Self::Bottom => "wipe up",
            Self::Grow => "grow",
            Self::Outer => "shrink",
            Self::Random => "random",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    Random,
    Sequential,
}

impl Order {
    pub const ALL: [Order; 2] = [Order::Random, Order::Sequential];
    pub fn label(self) -> &'static str {
        match self {
            Self::Random => "random",
            Self::Sequential => "in order",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Config {
    /// Folder with your wallpapers (searched recursively).
    pub dir: String,
    /// Seconds between automatic changes; 0 turns rotation off.
    pub interval: u64,
    pub order: Order,
    pub transition: Transition,
    /// Transition length in milliseconds.
    pub transition_duration: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            dir: "~/Pictures/wallpapers".into(),
            interval: 0,
            order: Order::Random,
            transition: Transition::Grow,
            transition_duration: 800,
        }
    }
}

pub fn home() -> PathBuf {
    env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_tilde(s: &str) -> PathBuf {
    if s == "~" {
        home()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home().join(rest)
    } else {
        PathBuf::from(s)
    }
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match env::var_os(var) {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn cache_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("wally")
}

pub fn state_dir() -> PathBuf {
    xdg("XDG_STATE_HOME", ".local/state").join("wally")
}

impl Config {
    pub fn path() -> PathBuf {
        xdg("XDG_CONFIG_HOME", ".config").join("wally").join("config.toml")
    }

    pub fn load() -> Result<Self> {
        let p = Self::path();
        if !p.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&p).with_context(|| format!("cannot read {}", p.display()))?;
        toml::from_str(&text).with_context(|| format!("invalid config {}", p.display()))
    }

    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&p, toml::to_string_pretty(self)?).with_context(|| format!("cannot write {}", p.display()))
    }

    pub fn dir_path(&self) -> PathBuf {
        expand_tilde(&self.dir)
    }
}

/// Which wallpaper is shown where. Restored when the daemon starts.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct State {
    pub default: Option<PathBuf>,
    pub outputs: HashMap<String, PathBuf>,
}

impl State {
    fn path() -> PathBuf {
        state_dir().join("state.json")
    }

    pub fn load() -> Self {
        fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let p = Self::path();
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(p, serde_json::to_string(self)?)?;
        Ok(())
    }
}

pub fn is_image(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

/// All images below `dir`, sorted. Empty if the folder does not exist.
pub fn list_images(dir: &Path) -> Vec<PathBuf> {
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let mut v: Vec<PathBuf> = WalkDir::new(&dir)
        .follow_links(true)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .map(|e| e.into_path())
        .filter(|p| is_image(p))
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_roundtrip_and_defaults() {
        let c = Config { interval: 120, transition: Transition::Fade, ..Config::default() };
        let text = toml::to_string_pretty(&c).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), c);
        // partial files fall back to defaults
        let partial: Config = toml::from_str("interval = 5").unwrap();
        assert_eq!(partial.interval, 5);
        assert_eq!(partial.transition, Transition::Grow);
    }

    #[test]
    fn tilde_expansion() {
        assert!(expand_tilde("~/x").ends_with("x"));
        assert_eq!(expand_tilde("/abs/p"), PathBuf::from("/abs/p"));
    }

    #[test]
    fn image_detection() {
        assert!(is_image(Path::new("a/b/c.PNG")));
        assert!(is_image(Path::new("c.jpeg")));
        assert!(!is_image(Path::new("notes.txt")));
        assert!(!is_image(Path::new("noext")));
    }

    #[test]
    fn lists_images_recursively_sorted() {
        let d = std::env::temp_dir().join(format!("wally-test-{}", std::process::id()));
        fs::create_dir_all(d.join("sub")).unwrap();
        for f in ["b.png", "a.jpg", "sub/c.webp", "readme.txt"] {
            fs::write(d.join(f), b"x").unwrap();
        }
        let names: Vec<String> = list_images(&d)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a.jpg", "b.png", "c.webp"]);
        let _ = fs::remove_dir_all(&d);
    }
}
