//! Persistent INI configuration for `sync-audio-rattle`.

use std::fmt::Write as _;
use std::io;
use std::path::Path;

/// Routing topology between system audio and the physical output devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoutingMode {
    /// Captures the Windows default playback device (no virtual cable required).
    #[default]
    Loopback,
    /// Captures a virtual playback device (e.g. VB-Cable) and drives all physical
    /// outputs in parallel so their relative offset can reach 0.0 ms.
    DualOutVirtual,
}

impl RoutingMode {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Loopback => "loopback",
            Self::DualOutVirtual => "dual",
        }
    }

    #[must_use]
    pub fn from_config_str(value: &str) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "dual" | "dual_out" | "virtual" => Self::DualOutVirtual,
            _ => Self::Loopback,
        }
    }
}

/// Validation errors returned when loading or saving audio settings.
#[derive(Debug, Clone, PartialEq)]
pub enum ConfigError {
    InvalidOffset(f32),
    InvalidGain(f32),
    InvalidResyncThreshold(f64),
    InvalidMargin(f64),
}

/// Persisted per-device settings.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceConfig {
    pub id: String,
    pub name: String,
    pub selected: bool,
    pub offset_ms: f32,
    pub gain: f32,
    pub invert_phase: bool,
}

impl DeviceConfig {
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            selected: false,
            offset_ms: 0.0,
            gain: 1.0,
            invert_phase: false,
        }
    }

    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.offset_ms.is_finite() || !(0.0..=500.0).contains(&self.offset_ms) {
            return Err(ConfigError::InvalidOffset(self.offset_ms));
        }
        if !self.gain.is_finite() || !(0.0..=4.0).contains(&self.gain) {
            return Err(ConfigError::InvalidGain(self.gain));
        }
        Ok(())
    }
}

/// Complete application configuration stored in `sync-audio.ini`.
#[derive(Debug, Clone, PartialEq)]
pub struct AppConfig {
    pub mode: RoutingMode,
    pub virtual_source_id: Option<String>,
    pub mic_device_id: Option<String>,
    pub resync_threshold_ms: f64,
    pub base_margin_ms: f64,
    pub devices: Vec<DeviceConfig>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            mode: RoutingMode::Loopback,
            virtual_source_id: None,
            mic_device_id: None,
            resync_threshold_ms: 5.0,
            base_margin_ms: 6.0,
            devices: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<(), ConfigError> {
        if !self.resync_threshold_ms.is_finite()
            || !(2.0..=50.0).contains(&self.resync_threshold_ms)
        {
            return Err(ConfigError::InvalidResyncThreshold(
                self.resync_threshold_ms,
            ));
        }
        if !self.base_margin_ms.is_finite() || !(2.0..=35.0).contains(&self.base_margin_ms) {
            return Err(ConfigError::InvalidMargin(self.base_margin_ms));
        }
        for device in &self.devices {
            device.validate()?;
        }
        Ok(())
    }

    /// Finds saved settings for a given endpoint ID.
    #[must_use]
    pub fn find_device(&self, id: &str) -> Option<&DeviceConfig> {
        self.devices.iter().find(|d| d.id == id)
    }

    /// Inserts or updates a device entry by endpoint ID.
    pub fn upsert_device(&mut self, updated: DeviceConfig) {
        if let Some(existing) = self.devices.iter_mut().find(|d| d.id == updated.id) {
            *existing = updated;
        } else {
            self.devices.push(updated);
        }
    }
}

/// Encodes an [`AppConfig`] to INI text.
#[must_use]
pub fn encode(cfg: &AppConfig) -> String {
    let mut out = String::from("version=3\n[app]\n");
    let _ = writeln!(out, "mode={}", cfg.mode.as_str());
    if let Some(ref src) = cfg.virtual_source_id {
        let _ = writeln!(out, "virtual_source_id={}", escape(src));
    }
    if let Some(ref mic) = cfg.mic_device_id {
        let _ = writeln!(out, "mic_device_id={}", escape(mic));
    }
    let _ = writeln!(out, "resync_threshold_ms={:.3}", cfg.resync_threshold_ms);
    let _ = writeln!(out, "base_margin_ms={:.3}", cfg.base_margin_ms);
    out.push('\n');

    for (idx, dev) in cfg.devices.iter().enumerate() {
        let _ = writeln!(out, "[device:{idx}]");
        let _ = writeln!(out, "id={}", escape(&dev.id));
        let _ = writeln!(out, "name={}", escape(&dev.name));
        let _ = writeln!(out, "selected={}", dev.selected);
        let _ = writeln!(out, "offset_ms={:.3}", dev.offset_ms);
        let _ = writeln!(out, "gain={:.4}", dev.gain);
        let _ = writeln!(out, "invert_phase={}", dev.invert_phase);
        out.push('\n');
    }
    out
}

/// Decodes INI text into a validated [`AppConfig`].
pub fn decode(text: &str) -> Result<AppConfig, ConfigError> {
    let mut cfg = AppConfig::default();
    let mut in_app = false;
    let mut current: Option<DeviceConfig> = None;

    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line == "[app]" {
            if let Some(dev) = current.take() {
                cfg.devices.push(dev);
            }
            in_app = true;
            continue;
        }
        if let Some(section) = line
            .strip_prefix("[device:")
            .and_then(|s| s.strip_suffix(']'))
        {
            if let Some(dev) = current.take() {
                cfg.devices.push(dev);
            }
            in_app = false;
            current = Some(DeviceConfig::new(section, section));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if in_app {
            match key {
                "mode" => cfg.mode = RoutingMode::from_config_str(value),
                "virtual_source_id" => {
                    let v = unescape(value);
                    cfg.virtual_source_id = if v.is_empty() { None } else { Some(v) };
                }
                "mic_device_id" => {
                    let v = unescape(value);
                    cfg.mic_device_id = if v.is_empty() { None } else { Some(v) };
                }
                "resync_threshold_ms" => {
                    if let Ok(v) = value.parse::<f64>() {
                        cfg.resync_threshold_ms = v;
                    }
                }
                "base_margin_ms" => {
                    if let Ok(v) = value.parse::<f64>() {
                        cfg.base_margin_ms = v;
                    }
                }
                _ => {}
            }
        } else if let Some(dev) = current.as_mut() {
            match key {
                "id" => dev.id = unescape(value),
                "name" => dev.name = unescape(value),
                "selected" => dev.selected = value.eq_ignore_ascii_case("true"),
                "offset_ms" => {
                    if let Ok(v) = value.parse::<f32>() {
                        dev.offset_ms = v;
                    }
                }
                "gain" => {
                    if let Ok(v) = value.parse::<f32>() {
                        dev.gain = v;
                    }
                }
                "invert_phase" => dev.invert_phase = value.eq_ignore_ascii_case("true"),
                _ => {}
            }
        }
    }

    if let Some(dev) = current {
        cfg.devices.push(dev);
    }
    cfg.validate()?;
    Ok(cfg)
}

/// Loads configuration from disk. Returns `AppConfig::default()` when missing.
pub fn load(path: impl AsRef<Path>) -> io::Result<AppConfig> {
    let path = path.as_ref();
    if !path.exists() {
        return Ok(AppConfig::default());
    }
    let text = std::fs::read_to_string(path)?;
    decode(&text).map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("invalid config in {}: {err:?}", path.display()),
        )
    })
}

/// Saves configuration atomically, replacing any existing target file on Windows.
pub fn save(path: impl AsRef<Path>, cfg: &AppConfig) -> io::Result<()> {
    cfg.validate().map_err(|err| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid config: {err:?}"),
        )
    })?;
    let path = path.as_ref();
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, encode(cfg))?;
    if path.exists() {
        let _ = std::fs::remove_file(path);
    }
    std::fs::rename(&tmp, path)
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('=', "\\=")
}

fn unescape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut escaped = false;
    for ch in value.chars() {
        if escaped {
            out.push(if ch == 'n' { '\n' } else { ch });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else {
            out.push(ch);
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_preserves_routing_and_devices() {
        let mut cfg = AppConfig {
            mode: RoutingMode::DualOutVirtual,
            virtual_source_id: Some("{0.0.0.00000000}.{vb-cable}".to_owned()),
            mic_device_id: Some("{0.0.1.00000000}.{mic}".to_owned()),
            resync_threshold_ms: 6.5,
            base_margin_ms: 5.0,
            devices: Vec::new(),
        };
        let mut dev = DeviceConfig::new("usb\\dac", "USB = Headphones");
        dev.selected = true;
        dev.offset_ms = 14.25;
        dev.gain = 0.85;
        dev.invert_phase = true;
        cfg.devices.push(dev);

        let decoded = decode(&encode(&cfg)).expect("round-trip decode should succeed");
        assert_eq!(decoded, cfg);
    }

    #[test]
    fn save_overwrites_existing_file_cleanly() {
        let tmp_dir = std::env::temp_dir().join("sync_audio_rattle_cfg_test");
        let path = tmp_dir.join("sync-audio.ini");
        let mut cfg = AppConfig::default();
        save(&path, &cfg).expect("initial save should succeed");
        cfg.mode = RoutingMode::DualOutVirtual;
        save(&path, &cfg).expect("overwrite save should succeed");
        let loaded = load(&path).expect("reload should succeed");
        assert_eq!(loaded.mode, RoutingMode::DualOutVirtual);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
