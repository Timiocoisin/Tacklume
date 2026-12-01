//! Lightweight `%APPDATA%\Tacklume\tacklume.toml` (or portable next to EXE).

use std::fs;
use std::path::{Path, PathBuf};

/// Bumped when the schema gains keys. Older files keep loading.
pub const CONFIG_VERSION: u32 = 4;

/// One annotation tool's default style.
///
/// `mode` / `extra` / `flag` are interpreted per tool (paint mode, arrow head,
/// dash style, …); see `AttrStore::apply_config` for the exact mapping.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolDefault {
    pub color: u32,
    pub size: f32,
    pub opacity: f32,
    pub mode: u32,
    pub extra: u32,
    pub flag: bool,
}

impl ToolDefault {
    pub const fn new(
        color: u32,
        size: f32,
        opacity: f32,
        mode: u32,
        extra: u32,
        flag: bool,
    ) -> Self {
        Self {
            color,
            size,
            opacity,
            mode,
            extra,
            flag,
        }
    }
}

/// Annotation tools that expose defaults in the settings centre.
pub const TOOLS: [&str; 11] = [
    "rect",
    "ellipse",
    "line",
    "arrow",
    "pen",
    "highlighter",
    "text",
    "mosaic",
    "solid",
    "eraser",
    "serial",
];

pub const RECT: usize = 0;
pub const ELLIPSE: usize = 1;
pub const LINE: usize = 2;
pub const ARROW: usize = 3;
pub const PEN: usize = 4;
pub const HIGHLIGHTER: usize = 5;
pub const TEXT: usize = 6;
pub const MOSAIC: usize = 7;
pub const SOLID: usize = 8;
pub const ERASER: usize = 9;
pub const SERIAL: usize = 10;

pub const DEFAULT_TOOLS: [ToolDefault; TOOLS.len()] = [
    // Rect / ellipse: red, 3 px, opaque, stroke only, solid line.
    ToolDefault::new(0, 3.0, 1.0, 0, 0, false),
    ToolDefault::new(0, 3.0, 1.0, 0, 0, false),
    // Line: red, 3 px, solid.
    ToolDefault::new(0, 3.0, 1.0, 0, 0, false),
    // Arrow: red, 3 px, single head.
    ToolDefault::new(0, 3.0, 1.0, 0, 0, false),
    // Pen: red, 3 px, smoothing on.
    ToolDefault::new(0, 3.0, 1.0, 0, 0, true),
    // Highlighter: yellow, 16 px, 65% opacity, line shape.
    ToolDefault::new(2, 16.0, 0.65, 0, 0, false),
    // Text: blue, 20 px, regular, upright.
    ToolDefault::new(4, 20.0, 1.0, 0, 0, false),
    // Mosaic: 12 px blocks, pixelate.
    ToolDefault::new(0, 12.0, 1.0, 0, 0, false),
    // Solid block: dark preset, opaque.
    ToolDefault::new(6, 0.0, 1.0, 0, 0, false),
    // Eraser: 12 px brush.
    ToolDefault::new(0, 12.0, 1.0, 0, 0, false),
    // Serial: red, 30 px, filled.
    ToolDefault::new(0, 30.0, 1.0, 0, 0, false),
];

pub const PRESET_COLOR_NAMES: [&str; 8] = [
    "红色", "橙色", "黄色", "绿色", "蓝色", "紫色", "黑色", "白色",
];

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub ocr_visible: bool,
    pub ocr_language: String,
    pub ocr_hotkey: u32,
    // Legacy single-value fields. New writes derive them from `tools` so older
    // builds still read sensible values; the settings centre edits `tools`.
    pub serial_style: u32,
    pub serial_size: u32,
    pub serial_color: u32,
    pub capture_hotkey: u32,
    pub pin_hotkey: u32,
    pub settings_theme: u32,
    pub copy_notice: bool,
    pub save_notice: bool,
    pub capture_detection: u32,
    pub capture_magnifier: bool,
    pub capture_rgb: bool,
    pub region_history: u32,
    pub ball_hide_capture: bool,
    pub ball_hover: bool,
    pub ball_size: u32,
    pub ball_snap: bool,
    pub long_indicator: bool,
    pub long_width: u32,
    pub long_height: u32,
    pub remember_dir: bool,
    pub save_directory: String,
    pub toolbar_hints: bool,
    pub confirm_close_pins: bool,
    pub copy_notice_ms: u32,
    pub ball_remember: bool,
    /// Mirror of the `Run` registry entry, refreshed at settings open.
    pub auto_start: bool,

    pub ball_enabled: bool,
    pub ball_x: i32,
    pub ball_y: i32,
    pub jpeg_quality: f32,
    pub default_save_format: String,
    pub last_save_dir: String,
    pub pin_default_opacity: f32,
    pub pin_scale_step: f32,
    pub pin_default_topmost: bool,
    pub highlighter_alpha: f32,
    pub mosaic_block: u32,
    pub text_font_size: f32,
    pub default_stroke: f32,
    pub geometry_ellipse: bool,
    pub geometry_rect_style: String,
    pub geometry_ellipse_style: String,
    /// Default font for the text tool (Windows family name + menu label).
    pub text_font_family: String,
    pub text_font_label: String,
    /// Per-tool annotation defaults (single source of truth for new captures).
    pub tools: [ToolDefault; TOOLS.len()],
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ocr_visible: true,
            ocr_language: String::new(),
            ocr_hotkey: 0,
            serial_style: 0,
            serial_size: 30,
            serial_color: 0,
            capture_hotkey: crate::platform::hotkeys::DEFAULT_CAPTURE,
            pin_hotkey: crate::platform::hotkeys::DEFAULT_PIN,
            settings_theme: 0,
            copy_notice: true,
            save_notice: true,
            capture_detection: 1,
            capture_magnifier: true,
            capture_rgb: false,
            region_history: 100,
            ball_hide_capture: true,
            ball_hover: true,
            ball_size: 42,
            ball_snap: true,
            long_indicator: true,
            long_width: 210,
            long_height: 16384,
            remember_dir: true,
            save_directory: String::new(),
            toolbar_hints: true,
            confirm_close_pins: false,
            copy_notice_ms: 1400,
            ball_remember: true,
            auto_start: false,

            ball_enabled: true,
            ball_x: i32::MIN,
            ball_y: i32::MIN,
            jpeg_quality: 0.90,
            default_save_format: "png".into(),
            last_save_dir: String::new(),
            pin_default_opacity: 1.0,
            pin_scale_step: 1.12,
            pin_default_topmost: true,
            highlighter_alpha: 0.65,
            mosaic_block: 12,
            text_font_size: 20.0,
            default_stroke: 3.0,
            geometry_ellipse: false,
            geometry_rect_style: String::new(),
            geometry_ellipse_style: String::new(),
            text_font_family: "SimSun".into(),
            text_font_label: "宋体".into(),
            tools: DEFAULT_TOOLS,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_path();
        match fs::read_to_string(&path) {
            Ok(text) => parse_toml(&text).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self) {
        let _ = self.write_to(&config_path());
    }

    pub(crate) fn write_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let body = format!(
            "# Tacklume config — safe to edit\n\
config_version = {CONFIG_VERSION}\n\
ocr_visible = {}\n\
ocr_language = \"{}\"\n\
ocr_hotkey = {}\n\
serial_style = {}\n\
serial_size = {}\n\
serial_color = {}\n\
capture_hotkey = {}\n\
pin_hotkey = {}\n\
settings_theme = {}\n\
copy_notice = {}\n\
save_notice = {}\n\
capture_detection = {}\n\
capture_magnifier = {}\n\
capture_rgb = {}\n\
region_history = {}\n\
ball_hide_capture = {}\n\
ball_hover = {}\n\
ball_size = {}\n\
ball_snap = {}\n\
long_indicator = {}\n\
long_width = {}\n\
long_height = {}\n\
remember_dir = {}\n\
save_directory = \"{}\"\n\
toolbar_hints = {}\n\
confirm_close_pins = {}\n\
copy_notice_ms = {}\n\
ball_remember = {}\n\
auto_start = {}\n\
desktop_ball_enabled = {}\n\
ball_x = {}\n\
ball_y = {}\n\
jpeg_quality = {:.2}\n\
default_save_format = \"{}\"\n\
last_save_dir = \"{}\"\n\
pin_default_opacity = {:.2}\n\
pin_scale_step = {:.3}\n\
pin_default_topmost = {}\n\
highlighter_alpha = {:.2}\n\
mosaic_block = {}\n\
text_font_size = {:.1}\n\
default_stroke = {:.1}\n\
geometry_ellipse = {}\n\
geometry_rect_style = \"{}\"\n\
geometry_ellipse_style = \"{}\"\n\
text_font_family = \"{}\"\n\
text_font_label = \"{}\"\n",
            self.ocr_visible,
            escape(&self.ocr_language),
            self.ocr_hotkey,
            self.tools[SERIAL].mode,
            self.tools[SERIAL].size.round() as u32,
            self.tools[SERIAL].color,
            self.capture_hotkey,
            self.pin_hotkey,
            self.settings_theme,
            self.copy_notice,
            self.save_notice,
            self.capture_detection,
            self.capture_magnifier,
            self.capture_rgb,
            self.region_history,
            self.ball_hide_capture,
            self.ball_hover,
            self.ball_size,
            self.ball_snap,
            self.long_indicator,
            self.long_width,
            self.long_height,
            self.remember_dir,
            escape(&self.save_directory),
            self.toolbar_hints,
            self.confirm_close_pins,
            self.copy_notice_ms,
            self.ball_remember,
            self.auto_start,
            self.ball_enabled,
            self.ball_x,
            self.ball_y,
            self.jpeg_quality,
            escape(&self.default_save_format),
            escape(&self.last_save_dir),
            self.pin_default_opacity,
            self.pin_scale_step,
            self.pin_default_topmost,
            // Derived legacy mirrors of `tools` (see the module comment).
            self.tools[HIGHLIGHTER].opacity,
            self.tools[MOSAIC].size.round() as u32,
            self.tools[TEXT].size,
            self.tools[RECT].size,
            self.geometry_ellipse,
            escape(&self.geometry_rect_style),
            escape(&self.geometry_ellipse_style),
            escape(&self.text_font_family),
            escape(&self.text_font_label),
        );
        let mut body = body;
        for (index, key) in TOOLS.iter().enumerate() {
            body.push_str(&format!(
                "tools_{key} = \"{}\"\n",
                tool_to_string(&self.tools[index])
            ));
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, body)?;
        let result = fs::rename(&tmp, path);
        if result.is_err() {
            let _ = fs::remove_file(tmp);
        }
        result
    }
}

pub fn config_path() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        let portable = exe.with_file_name("tacklume.toml");
        if portable.exists() {
            return portable;
        }
    }
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Tacklume").join("tacklume.toml")
}

fn escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// Compact one-line encoding: `color,size,opacity,mode,extra,flag`.
fn tool_to_string(tool: &ToolDefault) -> String {
    format!(
        "{},{:.1},{:.2},{},{},{}",
        tool.color, tool.size, tool.opacity, tool.mode, tool.extra, tool.flag
    )
}

fn parse_tool(value: &str) -> Option<ToolDefault> {
    let fields: Vec<&str> = value.split(',').map(str::trim).collect();
    if fields.len() != 6 {
        return None;
    }
    Some(ToolDefault {
        color: fields[0].parse().ok()?,
        size: fields[1].parse().ok()?,
        opacity: fields[2].parse().ok()?,
        mode: fields[3].parse().ok()?,
        extra: fields[4].parse().ok()?,
        flag: fields[5].parse().ok()?,
    })
}

/// Clamp one tool's defaults into the ranges the toolbar can represent.
fn sanitise_tool(index: usize, tool: &mut ToolDefault) {
    let finite = |value: f32, fallback: f32, min: f32, max: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            fallback
        }
    };
    tool.color = tool.color.min(7);
    let (min, max) = match index {
        MOSAIC => (2.0, 64.0),
        TEXT => (6.0, 144.0),
        SERIAL => (14.0, 100.0),
        SOLID => (0.0, 0.0),
        _ => (1.0, 100.0),
    };
    tool.size = finite(tool.size, DEFAULT_TOOLS[index].size, min, max);
    tool.opacity = finite(tool.opacity, DEFAULT_TOOLS[index].opacity, 0.05, 1.0);
    let modes = match index {
        RECT | ELLIPSE | SERIAL | HIGHLIGHTER => 2,
        ARROW | TEXT | MOSAIC | ERASER => 1,
        _ => 0,
    };
    tool.mode = tool.mode.min(modes);
    let extras = match index {
        RECT | ELLIPSE | LINE => 4,
        ARROW => 3,
        _ => 0,
    };
    tool.extra = tool.extra.min(extras);
}

fn flag(value: &str, default: bool) -> bool {
    value.parse().unwrap_or(default)
}

fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next @ ('\\' | '"')) => out.push(next),
                Some(next) => {
                    out.push(c);
                    out.push(next);
                }
                None => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub(crate) fn parse_toml(text: &str) -> Option<AppConfig> {
    let mut cfg = AppConfig::default();
    let mut explicit = [false; TOOLS.len()];
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let key = k.trim();
        let val = v.trim().trim_matches('"');
        if let Some(name) = key.strip_prefix("tools_") {
            if let Some(index) = TOOLS.iter().position(|tool| *tool == name) {
                if let Some(tool) = parse_tool(val) {
                    cfg.tools[index] = tool;
                    explicit[index] = true;
                }
            }
            continue;
        }
        match key {
            "ocr_visible" => cfg.ocr_visible = flag(val, true),
            "ocr_language" => cfg.ocr_language = unescape(val),
            "ocr_hotkey" => cfg.ocr_hotkey = val.parse().unwrap_or(0),
            "serial_style" => cfg.serial_style = val.parse::<u32>().unwrap_or(0).min(2),
            "serial_size" => cfg.serial_size = val.parse::<u32>().unwrap_or(30).clamp(14, 100),
            "serial_color" => cfg.serial_color = val.parse::<u32>().unwrap_or(0).min(7),
            "capture_hotkey" => cfg.capture_hotkey = val.parse().unwrap_or(cfg.capture_hotkey),
            "pin_hotkey" => cfg.pin_hotkey = val.parse().unwrap_or(cfg.pin_hotkey),
            "settings_theme" => cfg.settings_theme = val.parse::<u32>().unwrap_or(0).min(2),
            "copy_notice" => cfg.copy_notice = flag(val, true),
            "save_notice" => cfg.save_notice = flag(val, true),
            "capture_detection" => cfg.capture_detection = val.parse::<u32>().unwrap_or(1).min(2),
            "capture_magnifier" => cfg.capture_magnifier = flag(val, true),
            "capture_rgb" => cfg.capture_rgb = flag(val, false),
            "region_history" => cfg.region_history = val.parse::<u32>().unwrap_or(100).min(100),
            "ball_hide_capture" => cfg.ball_hide_capture = flag(val, true),
            "ball_hover" => cfg.ball_hover = flag(val, true),
            "ball_size" => cfg.ball_size = val.parse::<u32>().unwrap_or(42).clamp(34, 60),
            "ball_snap" => cfg.ball_snap = flag(val, true),
            "long_indicator" => cfg.long_indicator = flag(val, true),
            "long_width" => cfg.long_width = val.parse::<u32>().unwrap_or(210).clamp(120, 320),
            "long_height" => {
                cfg.long_height = val.parse::<u32>().unwrap_or(16384).clamp(2048, 16384)
            }
            "remember_dir" => cfg.remember_dir = flag(val, true),
            "save_directory" => cfg.save_directory = unescape(val),
            "toolbar_hints" => cfg.toolbar_hints = flag(val, true),
            "confirm_close_pins" => cfg.confirm_close_pins = flag(val, false),
            "copy_notice_ms" => {
                cfg.copy_notice_ms = val.parse::<u32>().unwrap_or(1400).clamp(600, 5000)
            }
            "ball_remember" => cfg.ball_remember = flag(val, true),
            "auto_start" => cfg.auto_start = flag(val, false),
            "desktop_ball_enabled" => cfg.ball_enabled = val == "true",
            "ball_x" => cfg.ball_x = val.parse().unwrap_or(cfg.ball_x),
            "ball_y" => cfg.ball_y = val.parse().unwrap_or(cfg.ball_y),
            "jpeg_quality" => cfg.jpeg_quality = val.parse().unwrap_or(cfg.jpeg_quality),
            "default_save_format" => cfg.default_save_format = val.to_string(),
            "last_save_dir" => cfg.last_save_dir = unescape(val),
            "pin_default_opacity" => {
                cfg.pin_default_opacity = val.parse().unwrap_or(cfg.pin_default_opacity)
            }
            "pin_scale_step" => cfg.pin_scale_step = val.parse().unwrap_or(cfg.pin_scale_step),
            "pin_default_topmost" => cfg.pin_default_topmost = val == "true",
            "highlighter_alpha" => {
                cfg.highlighter_alpha = val.parse().unwrap_or(cfg.highlighter_alpha)
            }
            "mosaic_block" => cfg.mosaic_block = val.parse().unwrap_or(cfg.mosaic_block),
            "text_font_size" => cfg.text_font_size = val.parse().unwrap_or(cfg.text_font_size),
            "default_stroke" => cfg.default_stroke = val.parse().unwrap_or(cfg.default_stroke),
            "geometry_ellipse" => cfg.geometry_ellipse = val == "true",
            "geometry_rect_style" => cfg.geometry_rect_style = val.to_owned(),
            "geometry_ellipse_style" => cfg.geometry_ellipse_style = val.to_owned(),
            "text_font_family" if !val.is_empty() => cfg.text_font_family = unescape(val),
            "text_font_label" if !val.is_empty() => cfg.text_font_label = unescape(val),
            _ => {}
        }
    }
    let finite = |value: f32, default: f32, min: f32, max: f32| {
        if value.is_finite() {
            value.clamp(min, max)
        } else {
            default
        }
    };
    cfg.jpeg_quality = finite(cfg.jpeg_quality, 0.9, 0.1, 1.0);
    cfg.pin_default_opacity = finite(cfg.pin_default_opacity, 1.0, 0.2, 1.0);
    cfg.pin_scale_step = finite(cfg.pin_scale_step, 1.12, 1.02, 1.5);
    cfg.default_stroke = finite(cfg.default_stroke, 3.0, 1.0, 100.0);
    cfg.highlighter_alpha = finite(cfg.highlighter_alpha, 0.65, 0.05, 1.0);
    cfg.text_font_size = finite(cfg.text_font_size, 20.0, 6.0, 144.0);
    cfg.mosaic_block = cfg.mosaic_block.clamp(2, 64);
    // v2 files only had the shared scalars; seed the per-tool defaults from them
    // unless the file already carried an explicit `tools_*` value.
    if !explicit[RECT] {
        cfg.tools[RECT].size = cfg.default_stroke;
    }
    if !explicit[ELLIPSE] {
        cfg.tools[ELLIPSE].size = cfg.default_stroke;
    }
    if !explicit[LINE] {
        cfg.tools[LINE].size = cfg.default_stroke;
    }
    if !explicit[ARROW] {
        cfg.tools[ARROW].size = cfg.default_stroke;
    }
    if !explicit[PEN] {
        cfg.tools[PEN].size = cfg.default_stroke;
    }
    if !explicit[TEXT] {
        cfg.tools[TEXT].size = cfg.text_font_size;
    }
    if !explicit[HIGHLIGHTER] {
        cfg.tools[HIGHLIGHTER].opacity = cfg.highlighter_alpha;
    }
    if !explicit[MOSAIC] {
        cfg.tools[MOSAIC].size = cfg.mosaic_block as f32;
    }
    if !explicit[SERIAL] {
        cfg.tools[SERIAL].mode = cfg.serial_style;
        cfg.tools[SERIAL].size = cfg.serial_size as f32;
        cfg.tools[SERIAL].color = cfg.serial_color;
    }
    for (index, tool) in cfg.tools.iter_mut().enumerate() {
        sanitise_tool(index, tool);
    }
    // Keep the legacy mirrors coherent for older builds and for diagnostics.
    cfg.default_stroke = cfg.tools[RECT].size;
    cfg.text_font_size = cfg.tools[TEXT].size;
    cfg.highlighter_alpha = cfg.tools[HIGHLIGHTER].opacity;
    cfg.mosaic_block = cfg.tools[MOSAIC].size.round() as u32;
    cfg.serial_style = cfg.tools[SERIAL].mode;
    cfg.serial_size = cfg.tools[SERIAL].size.round() as u32;
    cfg.serial_color = cfg.tools[SERIAL].color;
    if !matches!(cfg.default_save_format.as_str(), "png" | "jpg" | "jpeg") {
        cfg.default_save_format = "png".into();
    }
    if !crate::platform::hotkeys::valid(cfg.capture_hotkey) {
        cfg.capture_hotkey = crate::platform::hotkeys::DEFAULT_CAPTURE;
    }
    if !crate::platform::hotkeys::valid(cfg.pin_hotkey) {
        cfg.pin_hotkey = crate::platform::hotkeys::DEFAULT_PIN;
    }
    if cfg.capture_hotkey != 0 && cfg.capture_hotkey == cfg.pin_hotkey {
        cfg.pin_hotkey = 0;
    }
    if !crate::platform::hotkeys::valid_ocr(cfg.ocr_hotkey)
        || [cfg.capture_hotkey, cfg.pin_hotkey].contains(&cfg.ocr_hotkey)
    {
        cfg.ocr_hotkey = 0;
    }
    Some(cfg)
}

#[cfg(test)]
mod floating_ball_config_tests {
    use super::*;

    #[test]
    fn shows_by_default_and_respects_an_explicit_hide() {
        assert!(parse_toml("ball_enabled = false").unwrap().ball_enabled);
        assert!(
            !parse_toml("desktop_ball_enabled = false")
                .unwrap()
                .ball_enabled
        );
    }

    #[test]
    fn roundtrip_and_recover_invalid_fields() {
        let path =
            std::env::temp_dir().join(format!("Tacklume-config-test-{}.toml", std::process::id()));
        let mut config = AppConfig::default();
        config.ball_size = 58;
        config.save_directory = r"D:\我的截图".into();
        config.pin_default_topmost = false;
        config.capture_hotkey = 0;
        config.ocr_visible = false;
        config.ocr_language = "en-US".into();
        config.ocr_hotkey = (2 << 16) | u32::from(b'O');
        config.tools[SERIAL] = ToolDefault::new(4, 42.0, 0.8, 2, 0, false);
        config.text_font_family = "KaiTi".into();
        config.text_font_label = "楷体".into();
        config.pin_scale_step = 1.25;
        config.auto_start = true;
        config.write_to(&path).unwrap();
        let saved = fs::read_to_string(&path).unwrap();
        let loaded = parse_toml(&saved).unwrap();
        assert_eq!(loaded.save_directory, config.save_directory);
        assert_eq!(loaded.ball_size, 58);
        assert_eq!(loaded.capture_hotkey, 0);
        assert!(!loaded.pin_default_topmost);
        assert!(!loaded.ocr_visible);
        assert_eq!(loaded.ocr_language, "en-US");
        assert_eq!(loaded.ocr_hotkey, config.ocr_hotkey);
        assert_eq!(loaded.tools[SERIAL], config.tools[SERIAL]);
        assert_eq!(loaded.text_font_family, "KaiTi");
        assert_eq!(loaded.text_font_label, "楷体");
        assert!(loaded.auto_start);
        assert!(!parse_toml("settings_theme = 1").unwrap().auto_start);
        // Legacy mirrors are derived from the per-tool value on write.
        assert_eq!(loaded.serial_style, 2);
        assert_eq!(loaded.serial_size, 42);
        assert_eq!(loaded.serial_color, 4);
        assert_eq!(loaded.pin_scale_step, 1.25);
        let repaired = parse_toml(
            "jpeg_quality = NaN
ball_size = 5000
",
        )
        .unwrap();
        assert_eq!(repaired.jpeg_quality, 0.90);
        assert_eq!(repaired.ball_size, 60);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn every_tool_default_round_trips_on_one_line() {
        let mut config = AppConfig::default();
        config.tools[TEXT] = ToolDefault::new(4, 48.0, 0.9, 1, 0, true);
        config.tools[LINE] = ToolDefault::new(3, 5.0, 0.7, 0, 3, false);
        let text = format!(
            "tools_text = \"{}\"\ntools_line = \"{}\"\n",
            tool_to_string(&config.tools[TEXT]),
            tool_to_string(&config.tools[LINE])
        );
        let loaded = parse_toml(&text).unwrap();
        assert_eq!(loaded.tools[TEXT], config.tools[TEXT]);
        assert_eq!(loaded.tools[LINE], config.tools[LINE]);
        // Untouched tools stay at their defaults.
        assert_eq!(loaded.tools[RECT], DEFAULT_TOOLS[RECT]);
    }

    #[test]
    fn v2_scalar_keys_seed_the_per_tool_defaults() {
        let loaded = parse_toml(
            "default_stroke = 9.0
text_font_size = 36.0
highlighter_alpha = 0.40
mosaic_block = 20
serial_style = 1
serial_size = 44
serial_color = 5
",
        )
        .unwrap();
        for index in [RECT, ELLIPSE, LINE, ARROW, PEN] {
            assert_eq!(loaded.tools[index].size, 9.0, "tool {index}");
        }
        assert_eq!(loaded.tools[TEXT].size, 36.0);
        assert_eq!(loaded.tools[HIGHLIGHTER].opacity, 0.40);
        assert_eq!(loaded.tools[MOSAIC].size, 20.0);
        assert_eq!(loaded.tools[SERIAL].mode, 1);
        assert_eq!(loaded.tools[SERIAL].size, 44.0);
        assert_eq!(loaded.tools[SERIAL].color, 5);
    }

    #[test]
    fn invalid_tool_values_are_clamped_per_tool() {
        let loaded = parse_toml(
            "tools_rect = \"9,500.0,2.0,9,9,true\"
tools_mosaic = \"0,1.0,0.0,9,0,false\"
tools_text = \"0,1.0,1.0,9,0,false\"
",
        )
        .unwrap();
        assert_eq!(loaded.tools[RECT].color, 7);
        assert_eq!(loaded.tools[RECT].size, 100.0);
        assert_eq!(loaded.tools[RECT].opacity, 1.0);
        assert_eq!(loaded.tools[RECT].mode, 2);
        assert_eq!(loaded.tools[RECT].extra, 4);
        assert_eq!(loaded.tools[MOSAIC].size, 2.0);
        assert_eq!(loaded.tools[MOSAIC].mode, 1);
        assert_eq!(loaded.tools[TEXT].size, 6.0);
    }
}
