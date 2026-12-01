//! Per-tool annotation attribute state (physical pixels).

use crate::config::{
    AppConfig, ARROW, ELLIPSE, ERASER, HIGHLIGHTER, LINE, MOSAIC, PEN, RECT, SERIAL, SOLID, TEXT,
};
use crate::editor::theme::PRESET_SWATCHES_BGRA;
use tacklume_annotations::doc::{
    AnnotationType as Tool, ArrowHead, GeometryDash, GeometryOptions, GeometryPaint,
    HighlighterShape, MosaicEffect,
};

pub const PRESET_COLORS: [[u8; 4]; 8] = PRESET_SWATCHES_BGRA;

pub const STROKE_WIDTHS: [f32; 6] = [1.0, 2.0, 3.0, 5.0, 8.0, 12.0];
pub const HIGHLIGHTER_WIDTHS: [f32; 6] = [8.0, 12.0, 16.0, 20.0, 28.0, 36.0];
pub const FONT_SIZES: [f32; 7] = [12.0, 16.0, 20.0, 24.0, 32.0, 40.0, 48.0];
pub const HIGHLIGHTER_ALPHAS: [f32; 5] = [0.20, 0.35, 0.50, 0.65, 0.80];
pub const FILL_ALPHAS: [u8; 3] = [80, 155, 255];
pub const MOSAIC_BLOCKS: [u32; 5] = [4, 8, 12, 20, 32];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillMode {
    Stroke,
    Filled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrowStyle {
    Single,
    Double,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolAttrs {
    pub color: [u8; 4],
    pub geometry: GeometryOptions,
    pub stroke_width: f32,
    pub serial_number: u32,
    pub fill_mode: FillMode,
    pub fill_color: [u8; 4],
    pub arrow: ArrowStyle,
    pub arrow_head: ArrowHead,
    pub highlighter_shape: HighlighterShape,
    pub highlighter_multiply: bool,
    pub smooth_pen: bool,
    pub font_size: f32,
    pub font_weight: u16,
    pub font_family: String,
    pub font_label: String,
    pub text_italic: bool,
    pub text_outline: bool,
    pub text_background: bool,
    pub mosaic_block: u32,
    pub mosaic_blur: u32,
    pub mosaic_brush: bool,
    pub eraser_rect: bool,
    pub mosaic_effect: MosaicEffect,
    pub block_color: [u8; 4],
}

impl ToolAttrs {
    pub fn mosaic_strength(&self) -> (u32, u32, u32) {
        if self.mosaic_effect == MosaicEffect::Blur {
            (1, 40, self.mosaic_blur)
        } else {
            (2, 64, self.mosaic_block)
        }
    }

    pub fn set_mosaic_strength(&mut self, value: u32) {
        if self.mosaic_effect == MosaicEffect::Blur {
            self.mosaic_blur = value.clamp(1, 40);
        } else {
            self.mosaic_block = value.clamp(2, 64);
        }
    }
}

impl Default for ToolAttrs {
    fn default() -> Self {
        Self {
            color: PRESET_COLORS[0],
            geometry: GeometryOptions::default(),
            stroke_width: 3.0,
            serial_number: 1,
            fill_mode: FillMode::Stroke,
            fill_color: [68, 68, 239, 80],
            arrow: ArrowStyle::Single,
            arrow_head: ArrowHead::default(),
            highlighter_shape: HighlighterShape::Line,
            highlighter_multiply: true,
            smooth_pen: true,
            font_size: 20.0,
            font_weight: 400,
            font_family: "SimSun".into(),
            font_label: "宋体".into(),
            text_italic: false,
            text_outline: false,
            text_background: false,
            mosaic_block: 12,
            mosaic_blur: 8,
            mosaic_brush: false,
            eraser_rect: false,
            mosaic_effect: MosaicEffect::Pixelate,
            block_color: [40, 40, 40, 255],
        }
    }
}

#[derive(Clone, Debug)]
pub struct AttrStore {
    pub rect: ToolAttrs,
    pub ellipse: ToolAttrs,
    pub line: ToolAttrs,
    pub arrow: ToolAttrs,
    pub pen: ToolAttrs,
    pub highlighter: ToolAttrs,
    pub text: ToolAttrs,
    pub mosaic: ToolAttrs,
    pub solid: ToolAttrs,
    pub eraser: ToolAttrs,
    pub serial: ToolAttrs,
}

impl Default for AttrStore {
    fn default() -> Self {
        let mut highlighter = ToolAttrs::default();
        highlighter.color = PRESET_COLORS[2];
        highlighter.stroke_width = 16.0;
        highlighter.geometry.opacity = 0.65;
        let mut text = ToolAttrs::default();
        text.color = PRESET_COLORS[4];
        text.font_size = 20.0;
        let mut solid = ToolAttrs::default();
        solid.block_color = [40, 40, 40, 255];
        Self {
            rect: ToolAttrs::default(),
            ellipse: ToolAttrs::default(),
            line: ToolAttrs::default(),
            arrow: ToolAttrs::default(),
            pen: ToolAttrs::default(),
            highlighter,
            text,
            mosaic: ToolAttrs {
                color: [0, 0, 0, 255],
                stroke_width: 12.0,
                ..ToolAttrs::default()
            },
            solid,
            serial: ToolAttrs {
                stroke_width: 30.0,
                geometry: GeometryOptions {
                    paint: tacklume_annotations::doc::GeometryPaint::Fill,
                    ..Default::default()
                },
                ..Default::default()
            },
            eraser: ToolAttrs {
                stroke_width: 12.0,
                ..ToolAttrs::default()
            },
        }
    }
}

impl AttrStore {
    /// Apply the settings centre's per-tool defaults to a fresh capture.
    pub fn apply_config(&mut self, config: &AppConfig) {
        let tools = &config.tools;
        let paint = |mode: u32| match mode {
            1 => GeometryPaint::Fill,
            2 => GeometryPaint::StrokeAndFill,
            _ => GeometryPaint::Stroke,
        };
        let dash = |index: u32| match index {
            1 => GeometryDash::Dash,
            2 => GeometryDash::Dot,
            3 => GeometryDash::DashDot,
            4 => GeometryDash::DashDotDot,
            _ => GeometryDash::Solid,
        };
        for (tool, index) in [
            (Tool::Rect, RECT),
            (Tool::Ellipse, ELLIPSE),
            (Tool::Line, LINE),
            (Tool::Arrow, ARROW),
            (Tool::Pen, PEN),
            (Tool::Highlighter, HIGHLIGHTER),
            (Tool::Text, TEXT),
            (Tool::Mosaic, MOSAIC),
            (Tool::SolidBlock, SOLID),
            (Tool::Eraser, ERASER),
            (Tool::Serial, SERIAL),
        ] {
            let default = tools[index];
            let attrs = self.get_mut(tool);
            if !matches!(tool, Tool::Mosaic | Tool::Eraser) {
                attrs.color = PRESET_COLORS[default.color as usize % PRESET_COLORS.len()];
            }
            attrs.geometry.opacity = default.opacity;
            attrs.stroke_width = default.size;
            match tool {
                Tool::Rect | Tool::Ellipse => {
                    attrs.geometry.paint = paint(default.mode);
                    attrs.geometry.dash = dash(default.extra);
                }
                Tool::Line => attrs.geometry.dash = dash(default.extra),
                Tool::Arrow => {
                    attrs.arrow = if default.mode == 1 {
                        ArrowStyle::Double
                    } else {
                        ArrowStyle::Single
                    };
                    attrs.arrow_head = match default.extra {
                        1 => ArrowHead::Outline,
                        2 => ArrowHead::Solid,
                        3 => ArrowHead::Notched,
                        _ => ArrowHead::Open,
                    };
                }
                Tool::Pen => attrs.smooth_pen = default.flag,
                Tool::Highlighter => {
                    attrs.highlighter_shape = match default.mode {
                        1 => HighlighterShape::Rectangle,
                        2 => HighlighterShape::Freehand,
                        _ => HighlighterShape::Line,
                    };
                }
                Tool::Text => {
                    attrs.font_size = default.size;
                    attrs.font_weight = if default.mode == 1 { 700 } else { 400 };
                    attrs.text_italic = default.flag;
                    attrs.font_family.clone_from(&config.text_font_family);
                    attrs.font_label.clone_from(&config.text_font_label);
                }
                Tool::Mosaic => {
                    attrs.mosaic_block = default.size.round() as u32;
                    attrs.mosaic_effect = if default.mode == 1 {
                        MosaicEffect::Blur
                    } else {
                        MosaicEffect::Pixelate
                    };
                    attrs.mosaic_brush = default.flag;
                }
                Tool::SolidBlock => {
                    let [b, g, r, _] = PRESET_COLORS[default.color as usize % PRESET_COLORS.len()];
                    attrs.block_color = [
                        b,
                        g,
                        r,
                        (default.opacity * 255.0).round().clamp(0.0, 255.0) as u8,
                    ];
                }
                Tool::Eraser => attrs.eraser_rect = default.mode == 1,
                // Serial keeps its own ordering: filled by default, then stroke.
                Tool::Serial => {
                    attrs.geometry.paint = match default.mode {
                        1 => GeometryPaint::Stroke,
                        2 => GeometryPaint::StrokeAndFill,
                        _ => GeometryPaint::Fill,
                    }
                }
            }
        }
    }

    pub fn get(&self, tool: Tool) -> &ToolAttrs {
        match tool {
            Tool::Rect => &self.rect,
            Tool::Ellipse => &self.ellipse,
            Tool::Line => &self.line,
            Tool::Arrow => &self.arrow,
            Tool::Pen => &self.pen,
            Tool::Highlighter => &self.highlighter,
            Tool::Text => &self.text,
            Tool::Mosaic => &self.mosaic,
            Tool::SolidBlock => &self.solid,
            Tool::Eraser => &self.eraser,
            Tool::Serial => &self.serial,
        }
    }

    pub fn get_mut(&mut self, tool: Tool) -> &mut ToolAttrs {
        match tool {
            Tool::Rect => &mut self.rect,
            Tool::Ellipse => &mut self.ellipse,
            Tool::Line => &mut self.line,
            Tool::Arrow => &mut self.arrow,
            Tool::Pen => &mut self.pen,
            Tool::Highlighter => &mut self.highlighter,
            Tool::Text => &mut self.text,
            Tool::Mosaic => &mut self.mosaic,
            Tool::SolidBlock => &mut self.solid,
            Tool::Eraser => &mut self.eraser,
            Tool::Serial => &mut self.serial,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PropKind {
    Color(usize),
    CustomColor,
    Width(usize),
    FillStroke,
    FillSolid,
    ArrowHead,
    HighlightMode,
    PenSmoothing,
    FontSize(usize),
    TextFont,
    TextSize,
    TextItalic,
    TextOutline,
    TextBackground,
    FontRegular,
    FontBold,
    HlAlpha(usize),
    Mosaic(usize),
    MosaicRect,
    MosaicBrush,
    MosaicEffect,
    MosaicStrength,
    BlockBlack,
    BlockWhite,
    BlockCustom,
    BlockColor(usize),
    FillAlpha(usize),
    Reset,
    GeoRect,
    GeoEllipse,
    GeoMode,
    GeoDash,
    GeoWidth,
    GeoOpacity,
    GeoFillColor,
    GeoSample,
    GeoMore,
    GeoAlpha,
    SerialNumber,
    SerialStyle,
    EraserBrush,
    EraserRect,
    EraserClear,
}

impl PropKind {
    pub fn label(self, tool: Option<Tool>) -> String {
        const COLORS: [&str; 8] = [
            "红色", "橙色", "黄色", "绿色", "蓝色", "紫色", "深灰", "白色",
        ];
        match self {
            Self::SerialNumber => "设置下一个编号或修改已选编号".into(),
            Self::SerialStyle => "切换序号外观".into(),
            Self::GeoWidth if tool == Some(Tool::Serial) => "序号大小".into(),
            Self::Color(i) | Self::BlockColor(i) => COLORS[i].into(),
            Self::CustomColor => "颜色面板".into(),
            Self::BlockCustom => "自定义颜色".into(),
            Self::Width(i) => format!("线宽 {} px", widths_for(tool.unwrap_or(Tool::Rect))[i]),
            Self::FillStroke => "仅描边".into(),
            Self::FillSolid => "填充形状".into(),
            Self::FillAlpha(i) => format!(
                "填充不透明度 {}%",
                (u32::from(FILL_ALPHAS[i]) * 100 + 127) / 255
            ),
            Self::HighlightMode => "荧光笔模式与混合".into(),
            Self::PenSmoothing => "切换笔迹平滑".into(),
            Self::ArrowHead => "箭头样式".into(),
            Self::FontSize(i) => format!("字号 {} px", FONT_SIZES[i]),
            Self::TextFont => "字体".into(),
            Self::TextSize => "字号".into(),
            Self::TextItalic => "斜体".into(),
            Self::TextOutline => "描边".into(),
            Self::TextBackground => "背景".into(),
            Self::FontRegular => "常规字重".into(),
            Self::FontBold => "加粗".into(),
            Self::HlAlpha(i) => format!(
                "荧光笔不透明度 {}%",
                (HIGHLIGHTER_ALPHAS[i] * 100.0).round()
            ),
            Self::MosaicRect => "矩形遮挡".into(),
            Self::MosaicBrush => "画笔遮挡".into(),
            Self::MosaicEffect => "遮挡效果".into(),
            Self::MosaicStrength => "效果强度".into(),
            Self::Mosaic(i) => format!("马赛克像素块 {} px", MOSAIC_BLOCKS[i]),
            Self::BlockBlack => "深色遮挡".into(),
            Self::BlockWhite => "白色遮挡".into(),
            Self::GeoRect => "矩形".into(),
            Self::GeoEllipse => "椭圆".into(),
            Self::GeoMode => "绘制模式".into(),
            Self::GeoDash => "轮廓线型".into(),
            Self::GeoWidth => "线宽".into(),
            Self::GeoOpacity => "整体不透明度".into(),
            Self::GeoMore => "更多颜色与图形设置".into(),
            Self::GeoSample => "从当前冻结截图取色 (Esc 取消)".into(),
            Self::GeoAlpha => "分别调整轮廓或填充不透明度".into(),
            Self::GeoFillColor => "填充颜色".into(),
            Self::Reset => "恢复此工具的默认设置".into(),
            Self::EraserBrush => "画笔擦除".into(),
            Self::EraserRect => "矩形擦除".into(),
            Self::EraserClear => "清空所有标注（可撤销）".into(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct PropLayout {
    pub window: windows::Win32::Foundation::RECT,
    pub items: Vec<(PropKind, windows::Win32::Foundation::RECT)>,
    pub separators: Vec<windows::Win32::Foundation::RECT>,
}

pub fn widths_for(tool: Tool) -> &'static [f32] {
    if tool == Tool::Highlighter {
        &HIGHLIGHTER_WIDTHS
    } else {
        &STROKE_WIDTHS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ToolDefault, SOLID};

    #[test]
    fn shipped_defaults_reach_every_tool() {
        let mut store = AttrStore::default();
        store.apply_config(&AppConfig::default());
        assert_eq!(store.rect.color, PRESET_COLORS[0]);
        assert_eq!(store.rect.stroke_width, 3.0);
        assert_eq!(store.ellipse.stroke_width, 3.0);
        assert_eq!(store.line.stroke_width, 3.0);
        assert_eq!(store.arrow.stroke_width, 3.0);
        assert_eq!(store.pen.stroke_width, 3.0);
        assert_eq!(store.highlighter.stroke_width, 16.0);
        assert_eq!(store.highlighter.geometry.opacity, 0.65);
        assert_eq!(store.highlighter.highlighter_shape, HighlighterShape::Line);
        assert_eq!(store.text.font_size, 20.0);
        assert_eq!(store.mosaic.mosaic_block, 12);
        assert_eq!(store.serial.geometry.paint, GeometryPaint::Fill);
        assert_eq!(store.eraser.stroke_width, 12.0);
    }

    #[test]
    fn every_tool_default_field_maps_to_its_attribute() {
        let mut config = AppConfig::default();
        config.tools[RECT] = ToolDefault::new(4, 7.0, 0.4, 2, 3, false);
        config.tools[ARROW] = ToolDefault::new(1, 5.0, 1.0, 1, 2, false);
        config.tools[PEN] = ToolDefault::new(2, 9.0, 0.8, 0, 0, false);
        config.tools[HIGHLIGHTER] = ToolDefault::new(3, 22.0, 0.35, 1, 0, false);
        config.tools[TEXT] = ToolDefault::new(5, 48.0, 1.0, 1, 0, true);
        config.tools[MOSAIC] = ToolDefault::new(0, 24.0, 1.0, 1, 0, true);
        config.tools[SOLID] = ToolDefault::new(6, 0.0, 0.5, 0, 0, false);
        config.tools[ERASER] = ToolDefault::new(0, 18.0, 1.0, 1, 0, false);
        config.tools[SERIAL] = ToolDefault::new(7, 44.0, 1.0, 1, 0, false);
        config.text_font_family = "KaiTi".into();
        config.text_font_label = "楷体".into();

        let mut store = AttrStore::default();
        store.apply_config(&config);

        assert_eq!(store.rect.color, PRESET_COLORS[4]);
        assert_eq!(store.rect.stroke_width, 7.0);
        assert!((store.rect.geometry.opacity - 0.4).abs() < 0.001);
        assert_eq!(store.rect.geometry.paint, GeometryPaint::StrokeAndFill);
        assert_eq!(store.rect.geometry.dash, GeometryDash::DashDot);

        assert_eq!(store.arrow.arrow, ArrowStyle::Double);
        assert_eq!(store.arrow.arrow_head, ArrowHead::Solid);
        assert_eq!(store.arrow.color, PRESET_COLORS[1]);

        assert!(!store.pen.smooth_pen);
        assert_eq!(store.pen.stroke_width, 9.0);

        assert_eq!(store.highlighter.highlighter_shape, HighlighterShape::Rectangle);
        assert_eq!(store.highlighter.stroke_width, 22.0);

        assert_eq!(store.text.font_size, 48.0);
        assert_eq!(store.text.font_weight, 700);
        assert!(store.text.text_italic);
        assert_eq!(store.text.font_family, "KaiTi");
        assert_eq!(store.text.font_label, "楷体");

        assert_eq!(store.mosaic.mosaic_block, 24);
        assert_eq!(store.mosaic.mosaic_effect, MosaicEffect::Blur);
        assert!(store.mosaic.mosaic_brush);

        let [b, g, r, a] = store.solid.block_color;
        let [preset_b, preset_g, preset_r, _] = PRESET_COLORS[6];
        assert_eq!([b, g, r], [preset_b, preset_g, preset_r]);
        assert_eq!(a, 128);

        assert!(store.eraser.eraser_rect);
        assert_eq!(store.eraser.stroke_width, 18.0);

        assert_eq!(store.serial.color, PRESET_COLORS[7]);
        assert_eq!(store.serial.stroke_width, 44.0);
        assert_eq!(store.serial.geometry.paint, GeometryPaint::Stroke);
    }
}
