use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub cdp_port: u16,
    pub chrome_path: String,
    pub profile_dir: String,
    pub output_dir: String,
    pub default_aspect: String,
    pub timeout_secs: u64,
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn base_dir() -> PathBuf {
    home_dir().join(".lovely-gemini")
}

pub fn config_path() -> PathBuf {
    base_dir().join("config.json")
}

pub fn downloads_dir() -> PathBuf {
    base_dir().join("downloads")
}

pub fn log_path() -> PathBuf {
    base_dir().join("lovely-gemini.log")
}

pub fn now_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn log(msg: &str) {
    let _ = fs::create_dir_all(base_dir());
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log_path())
    {
        let _ = writeln!(f, "[{}] {}", now_millis(), msg);
    }
}

/// Progres ke stderr: manusia bisa lihat prosesnya, stdout tetap bersih untuk --json/agent.
pub fn progress(msg: &str) {
    eprintln!("[lovely-gemini] {msg}");
}

impl Default for Config {
    fn default() -> Self {
        let home = home_dir();
        let pictures = home.join("Pictures");
        let output = if pictures.is_dir() {
            pictures.join("lovely-gemini")
        } else {
            home.join("lovely-gemini-output")
        };
        Self {
            // Dedicated port/profile so this CLI never shares a Chrome instance with other tools.
            cdp_port: 9224,
            chrome_path: String::new(),
            profile_dir: base_dir()
                .join("chrome-profile")
                .to_string_lossy()
                .into_owned(),
            output_dir: output.to_string_lossy().into_owned(),
            default_aspect: "1:1".into(),
            timeout_secs: 240,
        }
    }
}

impl Config {
    fn parse(raw: &str) -> Result<Self, String> {
        let cfg: Config = serde_json::from_str(raw)
            .map_err(|e| format!("Config tidak valid ({}): {e}", config_path().display()))?;
        if cfg.cdp_port == 0 {
            return Err(format!(
                "Config tidak valid ({}): cdp_port tidak boleh 0",
                config_path().display()
            ));
        }
        Ok(cfg)
    }

    pub fn load() -> Result<Self, String> {
        match fs::read_to_string(config_path()) {
            Ok(s) => Self::parse(&s),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!(
                "Gagal membaca config {}: {e}",
                config_path().display()
            )),
        }
    }
}

pub fn resolve_chrome(cfg: &Config) -> Result<String, String> {
    if !cfg.chrome_path.trim().is_empty() {
        let p = PathBuf::from(cfg.chrome_path.trim());
        if p.is_file() {
            return Ok(p.to_string_lossy().into_owned());
        }
        return Err(format!("chrome_path tidak ditemukan: {}", p.display()));
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    #[cfg(windows)]
    {
        if let Some(pf) = std::env::var_os("ProgramFiles") {
            let pf = PathBuf::from(pf);
            candidates.push(pf.join("Google/Chrome/Application/chrome.exe"));
            candidates.push(pf.join("Microsoft/Edge/Application/msedge.exe"));
        }
        if let Some(pf86) = std::env::var_os("ProgramFiles(x86)") {
            let pf86 = PathBuf::from(pf86);
            candidates.push(pf86.join("Google/Chrome/Application/chrome.exe"));
            candidates.push(pf86.join("Microsoft/Edge/Application/msedge.exe"));
        }
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            candidates.push(PathBuf::from(local).join("Google/Chrome/Application/chrome.exe"));
        }
    }
    #[cfg(target_os = "macos")]
    {
        candidates.push(PathBuf::from(
            "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        ));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        candidates.push(PathBuf::from("/usr/bin/google-chrome"));
        candidates.push(PathBuf::from("/usr/bin/chromium"));
        candidates.push(PathBuf::from("/usr/bin/chromium-browser"));
    }
    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
        .ok_or_else(|| "Google Chrome tidak ditemukan. Isi chrome_path di config.".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let c = Config::default();
        assert_eq!(c.cdp_port, 9224);
        assert!(c.timeout_secs >= 60);
        assert!(!c.profile_dir.is_empty());
        assert!(!c.output_dir.is_empty());
    }

    #[test]
    fn parse_accepts_partial_json_and_rejects_bad_config() {
        let c = Config::parse(r#"{"cdp_port": 9333}"#).unwrap();
        assert_eq!(c.cdp_port, 9333);
        assert_eq!(c.default_aspect, "1:1");
        assert!(Config::parse("{ bukan json").unwrap_err().contains("tidak valid"));
        assert!(Config::parse(r#"{"cdp_port": 0}"#).unwrap_err().contains("tidak boleh 0"));
        assert!(Config::parse(r#"{"cdp_port": "9224"}"#).is_err());
    }
}
