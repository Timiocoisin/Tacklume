//! Tacklume design language — the single source of truth for every UI surface.
//!
//! The main toolbar, the per-tool property bars, popovers, the colour panel, the
//! settings centre, tooltips and confirmation dialogs all read their colour,
//! corner radius, spacing and type size from here. A module must not invent its
//! own palette; pick the nearest semantic role below instead.
//!
//! Colours are packed as GDI `COLORREF` (0x00BBGGRR), same convention as
//! `icons.rs`, so they can be handed straight to `CreateSolidBrush`.

use windows::Win32::Foundation::COLORREF;
use windows::Win32::Graphics::Gdi::{CreateFontW, HFONT};

/// BGR pack for GDI (same convention as `icons.rs`).
pub const fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (b as u32) << 16 | (g as u32) << 8 | r as u32
}

/// Neutral, cool-tinted ramp. Never pure #fff / #000 (craft floor).
pub struct Palette {
    /// Window background behind cards (settings).
    pub bg: u32,
    /// Navigation rail (settings).
    pub nav: u32,
    /// Floating bar face (main toolbar, property bars).
    pub surface: u32,
    /// Raised card face (popovers, settings rows).
    pub surface_raised: u32,
    /// Recessed well / track / segmented control.
    pub surface_sunken: u32,
    pub hover: u32,
    pub pressed: u32,
    pub selected: u32,
    pub outline: u32,
    pub divider: u32,
    pub ink: u32,
    pub ink_muted: u32,
    pub ink_faint: u32,
    pub accent: u32,
    pub accent_pressed: u32,
    /// Quiet accent for 1 px hairlines (canvas frame, selection edges).
    pub accent_line: u32,
    /// Tinted accent wash for selected navigation / buttons.
    pub accent_soft: u32,
    /// Ink on top of `accent`.
    pub on_accent: u32,
    pub danger: u32,
    pub danger_soft: u32,
    /// Inverse surface (opaque cover for a failed composition).
    pub inverse: u32,
}

impl Palette {
    pub const LIGHT: Self = Self {
        bg: rgb(241, 244, 249),
        nav: rgb(247, 249, 252),
        surface: rgb(252, 253, 255),
        surface_raised: rgb(255, 255, 255),
        surface_sunken: rgb(238, 242, 247),
        hover: rgb(240, 244, 250),
        pressed: rgb(220, 232, 250),
        selected: rgb(230, 239, 255),
        outline: rgb(214, 222, 232),
        divider: rgb(227, 233, 241),
        ink: rgb(42, 50, 62),
        ink_muted: rgb(106, 116, 132),
        ink_faint: rgb(147, 159, 174),
        accent: rgb(59, 130, 246),
        accent_pressed: rgb(37, 99, 235),
        accent_line: rgb(148, 168, 236),
        accent_soft: rgb(230, 239, 255),
        on_accent: rgb(255, 255, 255),
        danger: rgb(192, 56, 76),
        danger_soft: rgb(255, 235, 240),
        inverse: rgb(38, 49, 63),
    };

    pub const DARK: Self = Self {
        bg: rgb(18, 24, 32),
        nav: rgb(23, 31, 41),
        surface: rgb(29, 39, 50),
        surface_raised: rgb(29, 39, 50),
        surface_sunken: rgb(34, 45, 57),
        hover: rgb(36, 48, 61),
        pressed: rgb(42, 58, 77),
        selected: rgb(30, 52, 80),
        outline: rgb(51, 64, 79),
        divider: rgb(42, 54, 68),
        ink: rgb(231, 237, 245),
        ink_muted: rgb(154, 168, 184),
        ink_faint: rgb(116, 131, 154),
        accent: rgb(91, 156, 248),
        accent_pressed: rgb(74, 139, 232),
        accent_line: rgb(86, 122, 186),
        accent_soft: rgb(30, 52, 80),
        on_accent: rgb(12, 22, 36),
        danger: rgb(232, 106, 124),
        danger_soft: rgb(60, 30, 38),
        inverse: rgb(226, 235, 245),
    };

    /// Pick the palette for a `dark` flag.
    pub const fn pick(&self, dark: bool) -> &'static Self {
        if dark {
            &Self::DARK
        } else {
            &Self::LIGHT
        }
    }
}

/// Corner radii as `RoundRect` ellipse diameters (2 × the visual radius).
pub struct Radius;
impl Radius {
    /// Floating toolbar / bar face — 14 DIP.
    pub const BAR: i32 = 28;
    /// Popover, panel and dialog card — 12 DIP.
    pub const CARD: i32 = 24;
    /// Button, field and segmented chip — 9 DIP.
    pub const CONTROL: i32 = 18;
    /// Small inline chip — 7 DIP.
    pub const CHIP: i32 = 14;
    /// Colour swatch / dot — 5 DIP.
    pub const SWATCH: i32 = 10;
}

/// Spacing scale in DIP.
pub struct Space;
impl Space {
    pub const XS: i32 = 4;
    pub const S: i32 = 6;
    pub const M: i32 = 8;
    pub const L: i32 = 12;
    pub const XL: i32 = 16;
}

/// Type scale in DIP. One family for all chrome: Microsoft YaHei UI.
pub struct TypeScale;
impl TypeScale {
    pub const CAPTION: i32 = 11;
    pub const LABEL: i32 = 12;
    pub const BODY: i32 = 13;
    pub const CONTROL: i32 = 14;
    pub const TITLE: i32 = 16;
    pub const DISPLAY: i32 = 22;
    pub const REGULAR: i32 = 400;
    pub const MEDIUM: i32 = 500;
    pub const SEMIBOLD: i32 = 600;
}

/// Elevation shared by every floating surface (soft tinted pad, never CS_DROPSHADOW).
pub struct Elevation;
impl Elevation {
    pub const SHADOW_PAD: i32 = 8;
}

/// 96-DPI → physical pixels.
pub fn dip(value: i32, dpi: u32) -> i32 {
    (value * dpi.max(96) as i32 + 48) / 96
}

/// Chrome font in the shared family. Caller owns the returned `HFONT`.
pub unsafe fn font(size_dip: i32, weight: i32, dpi: u32) -> HFONT {
    ui_font(size_dip, weight, dpi, windows::core::w!("Microsoft YaHei UI"))
}

/// Chrome font with an explicit family (font previews only — never chrome).
pub unsafe fn ui_font(
    size_dip: i32,
    weight: i32,
    dpi: u32,
    family: windows::core::PCWSTR,
) -> HFONT {
    CreateFontW(
        -dip(size_dip, dpi),
        0,
        0,
        0,
        weight,
        0,
        0,
        0,
        windows::Win32::Graphics::Gdi::DEFAULT_CHARSET,
        windows::Win32::Graphics::Gdi::OUT_DEFAULT_PRECIS,
        windows::Win32::Graphics::Gdi::CLIP_DEFAULT_PRECIS,
        windows::Win32::Graphics::Gdi::ANTIALIASED_QUALITY,
        windows::Win32::Graphics::Gdi::DEFAULT_PITCH.0 as u32,
        family,
    )
}

/// Legacy names kept so the toolbar surfaces keep compiling while they migrate
/// to the semantic `Palette` roles above.
pub struct ToolbarTheme;

impl ToolbarTheme {
    pub const PANEL: u32 = Palette::LIGHT.surface;
    pub const PANEL_RAISED: u32 = Palette::LIGHT.surface_raised;
    pub const WELL: u32 = Palette::LIGHT.surface_sunken;
    pub const OUTLINE: u32 = Palette::LIGHT.outline;
    pub const INK: u32 = Palette::LIGHT.ink;
    pub const INK_MUTED: u32 = Palette::LIGHT.ink_muted;
    pub const INK_FAINT: u32 = Palette::LIGHT.ink_faint;
    pub const BLUE: u32 = Palette::LIGHT.accent;
    pub const BLUE_PRESSED: u32 = Palette::LIGHT.accent_pressed;
    pub const ACCENT: u32 = Palette::LIGHT.accent_line;
    pub const SELECTED: u32 = Palette::LIGHT.selected;
    pub const HOVER: u32 = Palette::LIGHT.hover;
    pub const PRESSED: u32 = Palette::LIGHT.pressed;
    pub const DIVIDER: u32 = Palette::LIGHT.divider;
    pub const WHITE_EDGE: u32 = Palette::LIGHT.ink_faint;
    pub const DANGER: u32 = Palette::LIGHT.danger;
    pub const DANGER_SOFT: u32 = Palette::LIGHT.danger_soft;
    pub const INVERSE: u32 = Palette::LIGHT.inverse;

    pub const PANEL_RADIUS: i32 = Radius::BAR;
    /// Button chips sit one step smaller than the bar face.
    pub const BUTTON_RADIUS: i32 = Radius::CHIP;
    pub const MAIN_BUTTON: i32 = 36;
    pub const MAIN_PAD_X: i32 = 9;
    pub const MAIN_PAD_Y: i32 = 6;
    pub const MAIN_GAP: i32 = 3;
    pub const MAIN_GROUP_GAP: i32 = 8;
    pub const COLOR_DOT: i32 = 14;
    pub const BAR_GAP: i32 = 6;
    pub const TIP_DELAY_MS: u32 = 400;

    pub fn colorref(bgr: u32) -> COLORREF {
        COLORREF(bgr)
    }
}

/// Preset swatches BGRA — keep readable presets; paint style follows main bar.
pub const PRESET_SWATCHES_BGRA: [[u8; 4]; 8] = [
    [0x4D, 0x48, 0xE5, 255], // #E5484D
    [0x46, 0x8C, 0xF0, 255], // #F08C46
    [0x4B, 0xCB, 0xEB, 255], // #EBCB4B
    [0x7B, 0xB7, 0x35, 255], // #35B77B
    [0xE8, 0x79, 0x39, 255], // #3979E8
    [0xDB, 0x64, 0x98, 255], // #9864DB
    [0x32, 0x29, 0x25, 255], // #252932
    [0xFF, 0xFF, 0xFF, 255], // #FFFFFF
];

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(value: u32) -> f32 {
        let s = value as f32 / 255.0;
        if s <= 0.04045 {
            s / 12.92
        } else {
            ((s + 0.055) / 1.055).powf(2.4)
        }
    }

    fn luminance(color: u32) -> f32 {
        0.2126 * channel(color & 0xff)
            + 0.7152 * channel((color >> 8) & 0xff)
            + 0.0722 * channel((color >> 16) & 0xff)
    }

    fn contrast(a: u32, b: u32) -> f32 {
        let (hi, lo) = (
            luminance(a).max(luminance(b)),
            luminance(a).min(luminance(b)),
        );
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn roles_are_distinct_and_legacy_names_resolve_to_the_light_palette() {
        let light = &Palette::LIGHT;
        let dark = &Palette::DARK;
        for role in [
            light.bg,
            light.nav,
            light.surface,
            light.surface_raised,
            light.surface_sunken,
            light.hover,
            light.pressed,
            light.selected,
            light.outline,
            light.divider,
            light.ink,
            light.ink_muted,
            light.accent,
            light.danger,
        ] {
            assert_ne!(role, 0, "every role must be an explicit colour");
        }
        assert_ne!(light.surface, light.surface_sunken);
        assert_ne!(light.ink, light.ink_muted);
        assert_ne!(light.accent, light.selected);
        assert_ne!(light.bg, dark.bg);
        assert_ne!(light.ink, dark.ink);
        // Toolbar names are aliases, not a second palette.
        assert_eq!(ToolbarTheme::PANEL, light.surface);
        assert_eq!(ToolbarTheme::INK, light.ink);
        assert_eq!(ToolbarTheme::BLUE, light.accent);
        assert_eq!(ToolbarTheme::SELECTED, light.selected);
        assert_eq!(ToolbarTheme::DANGER, light.danger);
        assert_eq!(ToolbarTheme::INVERSE, light.inverse);
    }

    #[test]
    fn body_and_muted_text_keep_readable_contrast_in_both_themes() {
        for palette in [&Palette::LIGHT, &Palette::DARK] {
            assert!(
                contrast(palette.ink, palette.surface_raised) >= 7.0,
                "body ink needs AAA contrast, got {}",
                contrast(palette.ink, palette.surface_raised)
            );
            assert!(
                contrast(palette.ink_muted, palette.surface_raised) >= 3.0,
                "muted ink needs AA contrast, got {}",
                contrast(palette.ink_muted, palette.surface_raised)
            );
            assert!(
                contrast(palette.on_accent, palette.accent) >= 3.0,
                "button label needs AA contrast against the accent"
            );
        }
    }

    #[test]
    fn radius_and_type_scales_are_ordered() {
        assert!(Radius::BAR > Radius::CARD);
        assert!(Radius::CARD > Radius::CONTROL);
        assert!(Radius::CONTROL > Radius::CHIP);
        assert!(Radius::CHIP > Radius::SWATCH);
        assert!(TypeScale::CAPTION < TypeScale::LABEL);
        assert!(TypeScale::LABEL < TypeScale::BODY);
        assert!(TypeScale::BODY < TypeScale::CONTROL);
        assert!(TypeScale::CONTROL < TypeScale::TITLE);
        assert!(TypeScale::TITLE < TypeScale::DISPLAY);
    }
}

