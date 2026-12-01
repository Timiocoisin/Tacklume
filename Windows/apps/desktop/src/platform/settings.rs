use crate::{
    config::{
        config_path, AppConfig, ARROW, CONFIG_VERSION, ELLIPSE, ERASER, HIGHLIGHTER, LINE, MOSAIC,
        PEN, PRESET_COLOR_NAMES, RECT, SERIAL, SOLID, TEXT,
    },
    editor::{
        icons::rounded,
        layout::scale,
        renderer::{SettingsLabel, SettingsText},
        session::{make_font, make_ui_font},
        soft_layer::Surface,
        theme::{Palette, Radius},
    },
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
        Graphics::Gdi::*,
        System::LibraryLoader::GetModuleHandleW,
        UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
    },
};

const PAGES: [&str; 9] = [
    "常规设置",
    "快捷键",
    "截图设置",
    "标注设置",
    "长截图",
    "桌面贴图",
    "悬浮球",
    "保存与输出",
    "关于软件",
];
const SEARCH: usize = 40;
static mut WINDOW: HWND = HWND(std::ptr::null_mut());

#[derive(Clone, Copy)]
enum Control {
    Switch(fn(&mut AppConfig) -> &mut bool),
    Choice(fn(&mut AppConfig) -> &mut u32, &'static [&'static str]),
    Number(fn(&mut AppConfig) -> &mut u32, u32, u32, u32, &'static str),
    Float(
        fn(&mut AppConfig) -> &mut f32,
        f32,
        f32,
        f32,
        f32,
        &'static str,
    ),
    Read(&'static str),
    Action(fn(&mut State) -> Result<(), String>, &'static str),
    /// Restore one annotation tool's defaults (index into `AppConfig::tools`).
    ToolReset(usize),
    /// Cycle the default font of the text tool.
    TextFace,
    Format,
    OcrLanguage,
    Hotkey(usize),
}
type Row = (&'static str, &'static str, Control);
macro_rules! toggle {
    ($f:ident) => {
        Control::Switch(|c| &mut c.$f)
    };
}
macro_rules! choice {($f:ident,$($v:literal),+)=>{Control::Choice(|c|&mut c.$f,&[$($v),+])};}
macro_rules! number {
    ($f:ident,$min:literal,$max:literal,$step:literal,$unit:literal) => {
        Control::Number(|c| &mut c.$f, $min, $max, $step, $unit)
    };
}
macro_rules! float {
    ($f:ident,$min:literal,$max:literal,$step:literal,$factor:literal,$unit:literal) => {
        Control::Float(|c| &mut c.$f, $min, $max, $step, $factor, $unit)
    };
}

/// Short names for the shared toolbar palette (order matches `PRESET_COLORS`).
const COLOR_NAMES: [&str; 8] = PRESET_COLOR_NAMES;
const DASH_NAMES: [&str; 5] = ["实线", "虚线", "点线", "点划线", "双点划线"];
const PAINT_NAMES: [&str; 3] = ["仅描边", "填充", "描边与填充"];
const HEAD_NAMES: [&str; 4] = ["线条", "空心", "实心", "内凹"];
/// Common families that ship with Chinese Windows.
const FONT_FACES: [(&str, &str); 5] = [
    ("SimSun", "宋体"),
    ("Microsoft YaHei UI", "微软雅黑"),
    ("SimHei", "黑体"),
    ("KaiTi", "楷体"),
    ("FangSong", "仿宋"),
];

macro_rules! tool_color {
    ($index:expr) => {
        Control::Choice(|c: &mut AppConfig| &mut c.tools[$index].color, &COLOR_NAMES)
    };
}
macro_rules! tool_size {
    ($index:expr,$min:literal,$max:literal,$step:literal) => {
        Control::Float(
            |c: &mut AppConfig| &mut c.tools[$index].size,
            $min,
            $max,
            $step,
            1.0,
            " px",
        )
    };
}
macro_rules! tool_opacity {
    ($index:expr) => {
        Control::Float(
            |c: &mut AppConfig| &mut c.tools[$index].opacity,
            0.05,
            1.0,
            0.05,
            100.0,
            "%",
        )
    };
}
macro_rules! tool_mode {
    ($index:expr,$items:expr) => {
        Control::Choice(|c: &mut AppConfig| &mut c.tools[$index].mode, $items)
    };
}
macro_rules! tool_extra {
    ($index:expr,$items:expr) => {
        Control::Choice(|c: &mut AppConfig| &mut c.tools[$index].extra, $items)
    };
}
macro_rules! tool_flag {
    ($index:expr) => {
        Control::Switch(|c: &mut AppConfig| &mut c.tools[$index].flag)
    };
}
macro_rules! tool_reset {
    ($index:expr) => {
        Control::ToolReset($index)
    };
}

fn rows(page: usize) -> Vec<Row> {
    use Control::*;
    match page {
        0 => vec![
            (
                "设置中心主题",
                "仅应用于设置窗口。",
                choice!(settings_theme, "跟随系统", "浅色", "深色"),
            ),
            (
                "复制成功提示",
                "复制截图或贴图后显示。",
                toggle!(copy_notice),
            ),
            (
                "提示时长",
                "调整复制提示的停留时间。",
                number!(copy_notice_ms, 600, 5000, 200, " ms"),
            ),
            (
                "关闭窗口后继续运行",
                "可随时从系统托盘重新打开。",
                Read("驻留托盘"),
            ),
            (
                "开机自动启动",
                "登录 Windows 后自动在托盘运行；仅写入当前用户。",
                toggle!(auto_start),
            ),
            (
                "导入设置",
                "从本地 TOML 文件恢复设置。",
                Action(import, "选择文件"),
            ),
            (
                "导出设置",
                "将当前设置保存为本地 TOML 文件。",
                Action(export, "选择位置"),
            ),
            (
                "恢复全部设置",
                "清除当前自定义设置。",
                Action(reset_all, "恢复默认"),
            ),
        ],
        1 => vec![
            ("区域截图", "全局快捷键", Hotkey(0)),
            ("剪贴板贴图", "全局快捷键", Hotkey(1)),
            (
                "选中显示器",
                "再按一次 Ctrl+A 选中全部显示器。",
                Read("F / Ctrl + A"),
            ),
            ("刷新截图", "按住时连续刷新画面。", Read("F5")),
            (
                "复制、保存与贴图",
                "快速保存为 Ctrl+Shift+S。",
                Read("Ctrl + C / S / T"),
            ),
            ("撤销与重做", "截图标注中的快捷键。", Read("Ctrl + Z / Y")),
            ("长截图", "框选后使用。", Read("L")),
            ("序号标注", "框选后切换序号工具。", Read("Shift + 4")),
            ("复制文字", "仅在截图选区内生效，默认未设置。", Hotkey(2)),
            ("关闭当前贴图", "贴图窗口获得焦点时使用。", Read("Esc")),
            ("隐藏当前贴图", "贴图获得焦点时使用。", Read("H")),
            (
                "显示全部并恢复交互",
                "也可从贴图管理单独恢复。",
                Read("托盘菜单"),
            ),
            ("贴图管理", "也可通过桌面贴图设置打开。", Read("托盘菜单")),
        ],
        2 => vec![
            (
                "默认定位模式",
                "下一次截图生效。",
                choice!(capture_detection, "关闭", "窗口", "控件"),
            ),
            (
                "Alt 放大镜",
                "查看坐标、颜色与辅助线。",
                toggle!(capture_magnifier),
            ),
            ("默认显示 RGB", "关闭时以 HEX 显示。", toggle!(capture_rgb)),
            (
                "选区历史容量",
                "仅记录本次运行的选区坐标。",
                number!(region_history, 0, 100, 10, " 条"),
            ),
            (
                "清空选区历史",
                "清除当前进程记录的选区坐标。",
                Action(clear_history, "清空"),
            ),
            (
                "显示复制文字",
                "下一次截图时，在主工具栏显示 OCR 图标。",
                toggle!(ocr_visible),
            ),
            (
                "识别语言",
                "查看和选择本机已安装的 Windows OCR 语言。",
                OcrLanguage,
            ),
            (
                "Windows 语言组件",
                "在对应语言的语言选项中安装光学字符识别。",
                Action(windows_languages, "打开设置"),
            ),
        ],
        3 => vec![
            (
                "默认使用椭圆",
                "关闭时使用矩形；新截图直接选中对应形状工具。",
                toggle!(geometry_ellipse),
            ),
            // ---- 形状工具（索引 1..12）----
            (
                "矩形颜色",
                "新建矩形使用的预设颜色。",
                tool_color!(RECT),
            ),
            (
                "矩形线宽",
                "新建矩形的描边粗细。",
                tool_size!(RECT, 1.0, 100.0, 1.0),
            ),
            (
                "矩形不透明度",
                "轮廓与填充的整体不透明度。",
                tool_opacity!(RECT),
            ),
            (
                "矩形填充",
                "仅描边、纯填充，或描边加填充。",
                tool_mode!(RECT, &PAINT_NAMES),
            ),
            (
                "矩形线型",
                "实线、虚线或点划线。",
                tool_extra!(RECT, &DASH_NAMES),
            ),
            (
                "恢复矩形默认",
                "只恢复矩形，不影响其他工具。",
                tool_reset!(RECT),
            ),
            (
                "椭圆颜色",
                "新建椭圆使用的预设颜色。",
                tool_color!(ELLIPSE),
            ),
            (
                "椭圆线宽",
                "新建椭圆的描边粗细。",
                tool_size!(ELLIPSE, 1.0, 100.0, 1.0),
            ),
            (
                "椭圆不透明度",
                "轮廓与填充的整体不透明度。",
                tool_opacity!(ELLIPSE),
            ),
            (
                "椭圆填充",
                "仅描边、纯填充，或描边加填充。",
                tool_mode!(ELLIPSE, &PAINT_NAMES),
            ),
            (
                "椭圆线型",
                "实线、虚线或点划线。",
                tool_extra!(ELLIPSE, &DASH_NAMES),
            ),
            (
                "恢复椭圆默认",
                "只恢复椭圆，不影响其他工具。",
                tool_reset!(ELLIPSE),
            ),
            // ---- 线条与箭头（索引 13..27）----
            ("直线颜色", "新建直线使用的预设颜色。", tool_color!(LINE)),
            (
                "直线线宽",
                "新建直线的描边粗细。",
                tool_size!(LINE, 1.0, 100.0, 1.0),
            ),
            (
                "直线不透明度",
                "笔迹的整体不透明度。",
                tool_opacity!(LINE),
            ),
            ("直线线型", "实线、虚线或点划线。", tool_extra!(LINE, &DASH_NAMES)),
            (
                "恢复直线默认",
                "只恢复直线，不影响其他工具。",
                tool_reset!(LINE),
            ),
            ("箭头颜色", "新建箭头使用的预设颜色。", tool_color!(ARROW)),
            (
                "箭头线宽",
                "箭杆与箭头的描边粗细。",
                tool_size!(ARROW, 1.0, 100.0, 1.0),
            ),
            (
                "箭头不透明度",
                "箭头的整体不透明度。",
                tool_opacity!(ARROW),
            ),
            (
                "箭头方向",
                "单向箭头或双向箭头。",
                tool_mode!(ARROW, &["单向", "双向"]),
            ),
            (
                "箭头样式",
                "箭头头部的形状。",
                tool_extra!(ARROW, &HEAD_NAMES),
            ),
            (
                "恢复箭头默认",
                "只恢复箭头，不影响其他工具。",
                tool_reset!(ARROW),
            ),
            ("画笔颜色", "新建自由笔迹使用的预设颜色。", tool_color!(PEN)),
            (
                "画笔线宽",
                "自由笔迹的描边粗细。",
                tool_size!(PEN, 1.0, 100.0, 1.0),
            ),
            (
                "画笔不透明度",
                "笔迹的整体不透明度。",
                tool_opacity!(PEN),
            ),
            ("画笔平滑", "开启后自动平滑手绘曲线。", tool_flag!(PEN)),
            (
                "恢复画笔默认",
                "只恢复画笔，不影响其他工具。",
                tool_reset!(PEN),
            ),
            // ---- 荧光笔与文字（索引 28..37）----
            (
                "荧光笔颜色",
                "新建高亮笔迹使用的预设颜色。",
                tool_color!(HIGHLIGHTER),
            ),
            (
                "荧光笔线宽",
                "高亮笔迹的宽度。",
                tool_size!(HIGHLIGHTER, 4.0, 60.0, 2.0),
            ),
            (
                "荧光笔不透明度",
                "高亮叠加的透明度。",
                tool_opacity!(HIGHLIGHTER),
            ),
            (
                "荧光笔形状",
                "直线、矩形高亮，或自由涂抹。",
                tool_mode!(HIGHLIGHTER, &["直线", "矩形", "自由"]),
            ),
            (
                "恢复荧光笔默认",
                "只恢复荧光笔，不影响其他工具。",
                tool_reset!(HIGHLIGHTER),
            ),
            ("文字颜色", "新建文字使用的预设颜色。", tool_color!(TEXT)),
            (
                "文字字体",
                "新建文字使用的默认字体，点击切换。",
                Control::TextFace,
            ),
            (
                "文字字号",
                "新建文字标注的默认字号。",
                tool_size!(TEXT, 6.0, 144.0, 2.0),
            ),
            (
                "文字字重",
                "常规或加粗。",
                tool_mode!(TEXT, &["常规", "加粗"]),
            ),
            ("文字斜体", "新建文字是否使用斜体。", tool_flag!(TEXT)),
            (
                "恢复文字默认",
                "只恢复文字工具，不影响其他工具。",
                tool_reset!(TEXT),
            ),
            // ---- 遮挡与色块（索引 38..43）----
            (
                "马赛克强度",
                "像素块尺寸；模糊模式下为半径上限。",
                tool_size!(MOSAIC, 2.0, 64.0, 1.0),
            ),
            (
                "马赛克效果",
                "像素化或模糊。",
                tool_mode!(MOSAIC, &["马赛克", "模糊"]),
            ),
            (
                "马赛克画笔",
                "开启后默认用画笔涂抹，关闭则框选遮挡。",
                tool_flag!(MOSAIC),
            ),
            (
                "恢复马赛克默认",
                "只恢复马赛克，不影响其他工具。",
                tool_reset!(MOSAIC),
            ),
            ("色块颜色", "新建遮挡色块使用的预设颜色。", tool_color!(SOLID)),
            (
                "色块不透明度",
                "遮挡色块的填充不透明度。",
                tool_opacity!(SOLID),
            ),
            (
                "恢复色块默认",
                "只恢复色块，不影响其他工具。",
                tool_reset!(SOLID),
            ),
            // ---- 橡皮与序号（索引 44..50）----
            (
                "橡皮大小",
                "新建橡皮擦的笔头尺寸。",
                tool_size!(ERASER, 1.0, 100.0, 1.0),
            ),
            (
                "橡皮模式",
                "画笔擦除或矩形框选擦除。",
                tool_mode!(ERASER, &["画笔", "矩形"]),
            ),
            (
                "恢复橡皮默认",
                "只恢复橡皮，不影响其他工具。",
                tool_reset!(ERASER),
            ),
            ("序号颜色", "新建序号标注使用的预设颜色。", tool_color!(SERIAL)),
            (
                "序号大小",
                "新建序号的字号；编号从 1 开始。",
                tool_size!(SERIAL, 14.0, 100.0, 1.0),
            ),
            (
                "序号样式",
                "实心、描边，或描边加填充。",
                tool_mode!(SERIAL, &["实心", "描边", "描边与填充"]),
            ),
            (
                "恢复序号默认",
                "只恢复序号，不影响其他工具。",
                tool_reset!(SERIAL),
            ),
            // ---- 操作提示（索引 51）----
            (
                "工具提示",
                "截图时显示工具悬停名称。",
                toggle!(toolbar_hints),
            ),
        ],
        4 => vec![
            (
                "预览最大宽度",
                "空间不足时使用紧凑布局。",
                number!(long_width, 120, 320, 10, " DIP"),
            ),
            (
                "当前画面定位框",
                "在预览中用绿框标出当前画面。",
                toggle!(long_indicator),
            ),
            (
                "最大拼接高度",
                "达到上限后保留并允许导出已有结果。",
                number!(long_height, 2048, 16384, 1024, " px"),
            ),
            ("拼接模式", "手动滚动选区内的内容。", Read("纵向拼接")),
        ],
        5 => vec![
            (
                "默认置顶",
                "仅应用于新建贴图。",
                toggle!(pin_default_topmost),
            ),
            (
                "默认不透明度",
                "仅应用于新建贴图。",
                float!(pin_default_opacity, 0.2, 1.0, 0.05, 100.0, "%"),
            ),
            (
                "关闭全部贴图前确认",
                "通过托盘关闭全部贴图时生效。",
                toggle!(confirm_close_pins),
            ),
            (
                "滚轮缩放步长",
                "每滚一格的放大比例，应用于新建贴图。",
                float!(pin_scale_step, 1.02, 1.5, 0.01, 100.0, "%"),
            ),
            (
                "贴图管理",
                "查看、隐藏、关闭贴图，或恢复鼠标交互。",
                Action(open_pin_manager, "打开"),
            ),
        ],
        6 => vec![
            (
                "显示悬浮球",
                "立即显示或隐藏悬浮球。",
                toggle!(ball_enabled),
            ),
            (
                "悬浮球大小",
                "即时调整桌面悬浮球。",
                number!(ball_size, 34, 60, 2, " DIP"),
            ),
            (
                "悬停时展开",
                "展开截图、剪贴板贴图和长截图。",
                toggle!(ball_hover),
            ),
            ("靠边吸附", "靠近边缘松开鼠标时吸附。", toggle!(ball_snap)),
            ("记忆位置", "重启后恢复位置。", toggle!(ball_remember)),
            (
                "截图期间隐藏",
                "开始截图时隐藏，结束后恢复。",
                toggle!(ball_hide_capture),
            ),
            (
                "恢复默认位置",
                "回到主显示器右侧。",
                Action(reset_position, "恢复"),
            ),
        ],
        7 => vec![
            (
                "默认保存目录",
                "用于另存为和快速保存。",
                Action(pick_directory, "选择目录"),
            ),
            (
                "记忆上次目录",
                "优先使用上次另存为的位置。",
                toggle!(remember_dir),
            ),
            ("默认图片格式", "用于另存为和快速保存。", Format),
            (
                "JPEG 图片质量",
                "仅用于 JPEG 编码。",
                float!(jpeg_quality, 0.1, 1.0, 0.05, 100.0, "%"),
            ),
            (
                "保存成功提示",
                "显示保存结果的完整路径。",
                toggle!(save_notice),
            ),
        ],
        _ => vec![
            (
                "构建日期",
                "来自本次 Release 构建。",
                Read(option_env!("TACKLUME_BUILD_DATE").unwrap_or("未记录")),
            ),
            (
                "日志目录",
                "打开当前运行的输出目录。",
                Action(log_folder, "打开"),
            ),
            (
                "导出诊断信息",
                "保存版本、架构和配置版本到本地。",
                Action(diagnostics, "导出"),
            ),
            (
                "第三方许可",
                "查看随软件分发的依赖许可声明。",
                Action(notices, "查看"),
            ),
            (
                "Tacklume",
                "Windows 截图与贴图工具。",
                Read(env!("CARGO_PKG_VERSION")),
            ),
            ("运行架构", "原生桌面程序。", Read(std::env::consts::ARCH)),
            (
                "许可证",
                "项目 Cargo 包元数据。",
                Read(env!("CARGO_PKG_LICENSE")),
            ),
            (
                "项目仓库",
                "打开 GitHub 项目主页。",
                Action(repository, "打开"),
            ),
            ("问题反馈", "打开 GitHub 问题列表。", Action(issues, "打开")),
            (
                "配置文件",
                "打开配置所在文件夹。",
                Action(config_folder, "打开"),
            ),
            (
                "版本信息",
                "复制版本和运行架构。",
                Action(copy_version, "复制"),
            ),
        ],
    }
}

struct State {
    hwnd: HWND,
    recorder: Option<usize>,
    search: HWND,
    log_dir: Option<std::path::PathBuf>,
    icon: HICON,
    dpi: u32,
    config: AppConfig,
    dark: bool,
    page: usize,
    query: String,
    scroll: i32,
    selected: usize,
    hot: Option<usize>,
    hits: Vec<(RECT, usize, usize)>,
    status: String,
    font: HFONT,
    small: HFONT,
    title: HFONT,
    text_renderer: Option<SettingsText>,
}
impl State {
    fn px(&self, n: i32) -> i32 {
        scale(n, self.dpi)
    }
    fn records(&self) -> Vec<(usize, usize, Row)> {
        if self.query.is_empty() {
            return rows(self.page)
                .into_iter()
                .enumerate()
                .filter(|(i, _)| {
                    self.page != 7 || *i != 3 || self.config.default_save_format != "png"
                })
                .map(|(i, r)| (self.page, i, r))
                .collect();
        }
        PAGES
            .iter()
            .enumerate()
            .flat_map(|(page, title)| {
                rows(page)
                    .into_iter()
                    .enumerate()
                    .filter_map(move |(i, r)| {
                        if page == 7 && i == 3 && self.config.default_save_format == "png" {
                            return None;
                        }
                        [*title, r.0, r.1]
                            .iter()
                            .any(|v| v.to_lowercase().contains(&self.query))
                            .then_some((page, i, r))
                    })
            })
            .collect()
    }
    fn commit(&mut self) -> Result<(), String> {
        let previous = AppConfig::load();
        let keys = [self.config.capture_hotkey, self.config.pin_hotkey];
        let old = [previous.capture_hotkey, previous.pin_hotkey];
        if self.config.ocr_hotkey != 0 && keys.contains(&self.config.ocr_hotkey) {
            self.config = previous;
            return Err("复制文字与全局快捷键冲突。".into());
        }
        if old != keys {
            if let Err(error) = unsafe { super::hotkeys::replace(keys) } {
                self.config = previous;
                return Err(error);
            }
        }
        // Auto-start lives in the registry; reconcile it against the desired
        // value (the file may be stale, e.g. after a manual registry edit).
        let startup_previous = super::startup::is_enabled();
        let startup_changed = startup_previous != self.config.auto_start;
        if startup_changed {
            if let Err(error) = super::startup::set_enabled(self.config.auto_start) {
                if old != keys {
                    let _ = unsafe { super::hotkeys::replace(old) };
                }
                self.config = previous;
                return Err(format!("无法修改开机启动：{error}"));
            }
        }

        if let Err(error) = self.config.write_to(&config_path()) {
            if old != keys {
                let _ = unsafe { super::hotkeys::replace(old) };
            }
            if startup_changed {
                let _ = super::startup::set_enabled(startup_previous);
            }
            self.config = previous;
            return Err(format!("保存设置失败：{error}"));
        }
        self.dark = is_dark(self.config.settings_theme);
        unsafe {
            super::floating_ball::apply_config(&self.config);
        }
        Ok(())
    }
    unsafe fn fonts(&mut self) {
        self.text_renderer = SettingsText::new(self.dpi).ok();
        for font in [self.font, self.small, self.title] {
            if !font.0.is_null() {
                let _ = DeleteObject(font.into());
            }
        }
        self.font = make_font(self.px(14), 500, w!("Microsoft YaHei UI"));
        self.small = make_ui_font(self.px(12), 400, w!("Microsoft YaHei UI"));
        self.title = make_ui_font(self.px(25), 650, w!("Microsoft YaHei UI"));
        SendMessageW(
            self.search,
            WM_SETFONT,
            Some(WPARAM(self.font.0 as usize)),
            None,
        );
        let _ = SetWindowPos(
            self.search,
            None,
            self.px(42),
            self.px(77),
            self.px(132),
            self.px(23),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    unsafe fn activate(&mut self, page: usize, index: usize, minus: bool) {
        if !self.query.is_empty() {
            self.page = page;
            self.query.clear();
            let _ = SetWindowTextW(self.search, w!(""));
            self.scroll = {
                let rows = self.records();
                let pos = rows.iter().position(|(_, i, _)| *i == index).unwrap_or(0);
                self.px(row_offset(page, &rows, pos.saturating_sub(2), false))
                    .saturating_sub(self.px(SECTION_GAP))
            };
            self.selected = self
                .records()
                .iter()
                .position(|&(_, i, _)| i == index)
                .unwrap_or(usize::MAX);
            return;
        }
        let Some(row) = rows(page).get(index).copied() else {
            return;
        };
        // Re-read the file, but keep the registry-backed auto-start truth.
        let auto_start = super::startup::is_enabled();
        self.config = AppConfig::load();
        self.config.auto_start = auto_start;
        match row.2 {
            Control::Switch(f) => {
                let v = f(&mut self.config);
                *v = !*v;
            }
            Control::Choice(f, items) => {
                let v = f(&mut self.config);
                *v = (*v + 1) % items.len() as u32;
            }
            Control::Number(f, min, max, step, _) => {
                let v = f(&mut self.config);
                *v = if minus {
                    v.saturating_sub(step)
                } else {
                    v.saturating_add(step)
                }
                .clamp(min, max);
            }
            Control::Float(f, min, max, step, _, _) => {
                let v = f(&mut self.config);
                *v = (*v + if minus { -step } else { step }).clamp(min, max);
            }
            Control::Format => {
                self.config.default_save_format = if self.config.default_save_format == "png" {
                    "jpg"
                } else {
                    "png"
                }
                .into()
            }
            Control::TextFace => {
                let position = FONT_FACES
                    .iter()
                    .position(|(family, _)| *family == self.config.text_font_family)
                    .unwrap_or(0);
                let (family, label) = FONT_FACES[(position + 1) % FONT_FACES.len()];
                self.config.text_font_family = family.into();
                self.config.text_font_label = label.into();
            }
            Control::Hotkey(index) => {
                self.recorder = Some(index);
                self.status = "按下组合键，Esc 取消，Delete 清除。".into();
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(self.hwnd));
                return;
            }
            Control::OcrLanguage => {
                if let Err(error) = select_ocr_language(self) {
                    self.status = error;
                }
                return;
            }
            Control::Read(_) => return,
            Control::ToolReset(index) => reset_tool(&mut self.config, index),
            Control::Action(action, _) => {
                self.status = action(self).err().unwrap_or_else(|| "操作已结束".into());
                return;
            }
        }
        self.status = self.commit().err().unwrap_or_else(|| "设置已保存".into());
    }
}

fn is_dark(theme: u32) -> bool {
    use windows::Win32::System::Registry::*;
    match theme {
        2 => true,
        0 => unsafe {
            let mut value = 1u32;
            let mut bytes = 4;
            let _ = RegGetValueW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut value as *mut u32).cast()),
                Some(&mut bytes),
            );
            value == 0
        },
        _ => false,
    }
}

pub(super) unsafe fn recording() -> bool {
    if WINDOW.0.is_null() || GetForegroundWindow() != WINDOW {
        return false;
    }
    let state = GetWindowLongPtrW(WINDOW, GWLP_USERDATA) as *const State;
    state.as_ref().is_some_and(|state| state.recorder.is_some())
}

pub(super) unsafe fn open(icon: HICON, log_dir: Option<&std::path::Path>) {
    if !WINDOW.0.is_null() && IsWindow(Some(WINDOW)).as_bool() {
        let _ = ShowWindow(WINDOW, SW_RESTORE);
        let _ = SetForegroundWindow(WINDOW);
        return;
    }
    let Ok(module) = GetModuleHandleW(None) else {
        return;
    };
    let class = w!("Tacklume.Settings");
    let _ = RegisterClassW(&WNDCLASSW {
        hInstance: module.into(),
        lpszClassName: class,
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
        ..Default::default()
    });
    let mut pointer = POINT::default();
    let _ = GetCursorPos(&mut pointer);
    let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let _ = GetMonitorInfoW(monitor, &mut info);
    let (mut dpi, mut dy) = (96, 96);
    let _ = windows::Win32::UI::HiDpi::GetDpiForMonitor(
        monitor,
        windows::Win32::UI::HiDpi::MDT_EFFECTIVE_DPI,
        &mut dpi,
        &mut dy,
    );
    let work = info.rcWork;
    let width = scale(960, dpi).min(work.right - work.left);
    let height = scale(680, dpi).min(work.bottom - work.top);
    let Ok(hwnd) = CreateWindowExW(
        WS_EX_APPWINDOW,
        class,
        w!("Tacklume 设置"),
        WS_OVERLAPPEDWINDOW,
        work.left + (work.right - work.left - width) / 2,
        work.top + (work.bottom - work.top - height) / 2,
        width,
        height,
        None,
        None,
        Some(module.into()),
        None,
    ) else {
        return;
    };
    let Ok(search) = CreateWindowExW(
        WINDOW_EX_STYLE(0),
        w!("EDIT"),
        None,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
        0,
        0,
        10,
        10,
        Some(hwnd),
        Some(HMENU(SEARCH as *mut _)),
        Some(module.into()),
        None,
    ) else {
        let _ = DestroyWindow(hwnd);
        return;
    };
    SendMessageW(
        search,
        0x1501,
        Some(WPARAM(1)),
        Some(LPARAM(w!("搜索设置").0 as isize)),
    );
    SendMessageW(
        hwnd,
        WM_SETICON,
        Some(WPARAM(ICON_SMALL as usize)),
        Some(LPARAM(icon.0 as isize)),
    );
    let mut config = AppConfig::load();
    // The Run entry is the source of truth for auto-start; show what Windows
    // will actually do instead of a stale config flag.
    config.auto_start = super::startup::is_enabled();
    let mut state = Box::new(State {
        hwnd,
        recorder: None,
        search,
        log_dir: log_dir.map(std::path::Path::to_path_buf),
        icon,
        dpi: GetDpiForWindow(hwnd).max(96),
        dark: is_dark(config.settings_theme),
        config,
        page: 0,
        query: String::new(),
        scroll: 0,
        selected: usize::MAX,
        hot: None,
        hits: Vec::new(),
        status: String::new(),
        font: HFONT::default(),
        small: HFONT::default(),
        title: HFONT::default(),
        text_renderer: None,
    });
    state.fonts();
    SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(state) as isize);
    WINDOW = hwnd;
    let _ = ShowWindow(hwnd, SW_SHOW);
    let _ = SetForegroundWindow(hwnd);
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
    let Some(s) = ptr.as_mut() else {
        return DefWindowProcW(hwnd, msg, wparam, lparam);
    };
    let invalidate = || {
        let _ = InvalidateRect(Some(hwnd), None, false);
    };
    match msg {
        WM_CTLCOLOREDIT if HWND(lparam.0 as *mut _) == s.search => {
            let dc = HDC(wparam.0 as *mut _);
            let theme = Palette::LIGHT.pick(s.dark);
            let (bg, fg) = (theme.surface_raised, theme.ink);
            SetBkColor(dc, COLORREF(bg));
            SetTextColor(dc, COLORREF(fg));
            SetDCBrushColor(dc, COLORREF(bg));
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            paint(s, dc);
            let _ = EndPaint(hwnd, &ps);
        }
        WM_PRINTCLIENT => paint(s, HDC(wparam.0 as *mut _)),
        WM_SIZE => invalidate(),
        WM_SETTINGCHANGE => {
            s.dark = is_dark(s.config.settings_theme);
            invalidate();
        }
        WM_GETMINMAXINFO => {
            if let Some(i) = (lparam.0 as *mut MINMAXINFO).as_mut() {
                i.ptMinTrackSize = POINT {
                    x: s.px(760),
                    y: s.px(520),
                };
            }
        }
        WM_DPICHANGED => {
            s.dpi = (wparam.0 & 0xffff) as u32;
            s.fonts();
            s.scroll = 0;
            if let Some(r) = (lparam.0 as *const RECT).as_ref() {
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            invalidate();
        }
        WM_COMMAND if wparam.0 & 0xffff == SEARCH && wparam.0 >> 16 == EN_CHANGE as usize => {
            let mut raw = [0u16; 256];
            let n = GetWindowTextW(s.search, &mut raw);
            s.query = String::from_utf16_lossy(&raw[..n as usize])
                .trim()
                .to_lowercase();
            s.scroll = 0;
            s.selected = usize::MAX;
            invalidate();
        }
        WM_MOUSEWHEEL => {
            let delta = (wparam.0 >> 16) as i16 as i32;
            let mut r = RECT::default();
            let _ = GetClientRect(hwnd, &mut r);
            let rows = s.records();
            let end = rows
                .len()
                .checked_sub(1)
                .map(|last| row_offset(s.page, &rows, last, !s.query.is_empty()) + ROW_HEIGHT)
                .unwrap_or(0);
            let max = (s.px(end + list_start(s) + 42) - r.bottom).max(0);
            s.scroll = (s.scroll - delta * s.px(43) / 120).clamp(0, max);
            invalidate();
        }
        WM_MOUSEMOVE | WM_LBUTTONUP => {
            let x = (lparam.0 as i16) as i32;
            let y = ((lparam.0 >> 16) as i16) as i32;
            let found = s
                .hits
                .iter()
                .position(|(r, _, _)| x >= r.left && x < r.right && y >= r.top && y < r.bottom);
            if msg == WM_MOUSEMOVE {
                if s.hot != found {
                    s.hot = found;
                    invalidate();
                }
            } else if x < s.px(200) && y >= s.px(116) {
                let page = ((y - s.px(116)) / s.px(38)) as usize;
                if page < PAGES.len() {
                    let _ = SetWindowTextW(s.search, w!(""));
                    s.page = page;
                    s.scroll = 0;
                    s.selected = usize::MAX;
                    invalidate();
                }
            } else if let Some((r, page, index)) = found.and_then(|i| s.hits.get(i).copied()) {
                let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(hwnd));
                if !s.query.is_empty() || x >= r.right - s.px(170) {
                    s.selected = s
                        .records()
                        .iter()
                        .position(|&(p, i, _)| p == page && i == index)
                        .unwrap_or(usize::MAX);
                    s.activate(
                        page,
                        index,
                        x >= r.right - s.px(157) && x < r.right - s.px(115),
                    );
                }
                invalidate();
            } else if y >= s.px(24) && y <= s.px(60) && s.query.is_empty() && s.page != 8 {
                let mut r = RECT::default();
                let _ = GetClientRect(hwnd, &mut r);
                if x >= r.right - s.px(152)
                    && x <= r.right - s.px(32)
                    && confirm(hwnd, "恢复当前页面的默认设置？")
                {
                    s.config = AppConfig::load();
                    restore_page(&mut s.config, s.page);
                    s.status = s.commit().err().unwrap_or_else(|| "已恢复当前页面".into());
                    invalidate();
                }
            }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN if s.recorder.is_some() => {
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let key = wparam.0 as u32;
            if key == 27 {
                s.recorder = None;
                s.status = "已取消录制".into();
            } else if !matches!(key,0x10..=0x12|0xA0..=0xA5) {
                let index = s.recorder.unwrap();
                let mut modifiers = 0;
                for (vk, m) in [
                    (VK_CONTROL, MOD_CONTROL),
                    (VK_MENU, MOD_ALT),
                    (VK_SHIFT, MOD_SHIFT),
                ] {
                    if GetKeyState(i32::from(vk.0)) < 0 {
                        modifiers |= m.0;
                    }
                }
                let packed = if key == 46 {
                    0
                } else {
                    (modifiers << 16) | key
                };
                if index == 2 && !super::hotkeys::valid_ocr(packed) {
                    s.status = "请选择未被截图操作占用的组合键。".into();
                } else if !super::hotkeys::valid(packed) {
                    s.status = "需要 Ctrl、Alt 或 Shift 与字母、数字或功能键组合。".into();
                } else {
                    s.config = AppConfig::load();
                    if index == 0 {
                        s.config.capture_hotkey = packed;
                    } else if index == 1 {
                        s.config.pin_hotkey = packed;
                    } else {
                        s.config.ocr_hotkey = packed;
                    }
                    s.status = s.commit().err().unwrap_or_else(|| "快捷键已更新".into());
                    s.recorder = None;
                }
            }
            invalidate();
        }
        WM_KEYDOWN => {
            let data = s.records();
            match wparam.0 {
                27 => {
                    let _ = DestroyWindow(hwnd);
                }
                9 => {
                    let _ = windows::Win32::UI::Input::KeyboardAndMouse::SetFocus(Some(s.search));
                }
                38 | 40 if !data.is_empty() => {
                    s.selected = if s.selected == usize::MAX {
                        0
                    } else if wparam.0 == 38 {
                        s.selected.saturating_sub(1)
                    } else {
                        (s.selected + 1).min(data.len() - 1)
                    };
                    s.scroll = s
                        .px(row_offset(
                            s.page,
                            &data,
                            s.selected.saturating_sub(3),
                            !s.query.is_empty(),
                        ))
                        .saturating_sub(s.px(SECTION_GAP));
                    invalidate();
                }
                13 | 37 | 39 if !data.is_empty() => {
                    let (page, index, _) = data[s.selected.min(data.len() - 1)];
                    s.activate(page, index, wparam.0 == 37);
                    invalidate();
                }
                _ => {}
            }
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            WINDOW = HWND::default();
            let state = Box::from_raw(ptr);
            for font in [state.font, state.small, state.title] {
                let _ = DeleteObject(font.into());
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        _ => return DefWindowProcW(hwnd, msg, wparam, lparam),
    }
    LRESULT(0)
}

unsafe fn fill(dc: HDC, r: RECT, color: u32) {
    let brush = CreateSolidBrush(COLORREF(color));
    FillRect(dc, &r, brush);
    let _ = DeleteObject(brush.into());
}

/// Live sample strip: every annotation tool drawn with its configured defaults.
unsafe fn paint_defaults_preview(
    dc: HDC,
    area: RECT,
    dpi: u32,
    config: &AppConfig,
    muted: u32,
    paper: u32,
    labels: &mut Vec<SettingsLabel>,
) {
    use crate::editor::attrs::PRESET_COLORS;
    const CAPTIONS: [&str; 10] = [
        "矩形", "椭圆", "直线", "箭头", "画笔", "荧光", "文字", "马赛克", "色块", "序号",
    ];
    const ORDER: [usize; 10] = [RECT, ELLIPSE, LINE, ARROW, PEN, HIGHLIGHTER, TEXT, MOSAIC, SOLID, SERIAL];
    let px = |value: i32| scale(value, dpi);
    let color = |index: u32| {
        // PRESET_COLORS is BGRA; COLORREF packs R in the low byte.
        let [b, g, r, _] = PRESET_COLORS[index as usize % PRESET_COLORS.len()];
        u32::from(r) | (u32::from(g) << 8) | (u32::from(b) << 16)
    };
    let blend = |bgr: u32, alpha: f32| {
        let mix = |shift: u32| {
            let fg = ((bgr >> shift) & 0xff) as f32;
            let bg = ((paper >> shift) & 0xff) as f32;
            (fg * alpha + bg * (1.0 - alpha)).round() as u32
        };
        mix(0) | (mix(8) << 8) | (mix(16) << 16)
    };
    let cell = ((area.right - area.left) / CAPTIONS.len() as i32).max(1);
    for (index, caption) in CAPTIONS.iter().enumerate() {
        let x0 = area.left + index as i32 * cell;
        let sample = RECT {
            left: x0 + cell / 5,
            top: area.top + px(2),
            right: x0 + cell - cell / 5,
            bottom: area.bottom - px(13),
        };
        let tool = config.tools[ORDER[index]];
        let ink = color(tool.color);
        let cy = (sample.top + sample.bottom) / 2;
        // Preview stroke in device pixels, capped so wide tools still fit.
        let stroke = ((tool.size / 3.0).clamp(1.0, 5.0) * dpi as f32 / 96.0).round() as i32;
        let pen = |width: i32, color: u32| {
            CreatePen(PS_SOLID, width.max(1), COLORREF(color))
        };
        match index {
            0 | 1 => {
                // Rect / ellipse with the selected paint mode and opacity.
                let filled = tool.mode != 0;
                let brush: HGDIOBJ = if filled {
                    CreateSolidBrush(COLORREF(blend(ink, tool.opacity))).into()
                } else {
                    GetStockObject(NULL_BRUSH)
                };
                // Dashed GDI pens are width-1 only; that still reads as a style hint.
                let p = if tool.extra > 0 {
                    CreatePen(PS_DASH, 1, COLORREF(ink))
                } else {
                    pen(stroke, ink)
                };
                let old_brush = SelectObject(dc, brush);
                let old_pen = SelectObject(dc, p.into());
                let r = RECT {
                    left: sample.left + px(2),
                    top: sample.top + px(5),
                    right: sample.right - px(2),
                    bottom: sample.bottom - px(4),
                };
                if index == 0 {
                    let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(4), px(4));
                } else {
                    let _ = Ellipse(dc, r.left, r.top, r.right, r.bottom);
                }
                SelectObject(dc, old_pen);
                SelectObject(dc, old_brush);
                let _ = DeleteObject(p.into());
                if filled {
                    let _ = DeleteObject(brush);
                }
            }
            2 => {
                // Line, split into runs when a dashed style is selected.
                let p = pen(stroke, ink);
                let old = SelectObject(dc, p.into());
                let (x1, x2) = (sample.left, sample.right);
                if tool.extra > 0 {
                    let gap = px(3);
                    let step = px(6);
                    let mut x = x1;
                    while x + gap < x2 {
                        let _ = MoveToEx(dc, x, cy, None);
                        let _ = LineTo(dc, (x + gap).min(x2), cy);
                        x += step;
                    }
                } else {
                    let _ = MoveToEx(dc, x1, cy, None);
                    let _ = LineTo(dc, x2, cy);
                }
                SelectObject(dc, old);
                let _ = DeleteObject(p.into());
            }
            3 => {
                // Arrow: shaft plus heads (one or two).
                let p = pen(stroke, ink);
                let old = SelectObject(dc, p.into());
                let head = px(5).max(3);
                let _ = MoveToEx(dc, sample.left, cy, None);
                let _ = LineTo(dc, sample.right, cy);
                let _ = Polyline(
                    dc,
                    &[
                        POINT { x: sample.right - head, y: cy - head },
                        POINT { x: sample.right, y: cy },
                        POINT { x: sample.right - head, y: cy + head },
                    ],
                );
                if tool.mode == 1 {
                    let _ = Polyline(
                        dc,
                        &[
                            POINT { x: sample.left + head, y: cy - head },
                            POINT { x: sample.left, y: cy },
                            POINT { x: sample.left + head, y: cy + head },
                        ],
                    );
                }
                SelectObject(dc, old);
                let _ = DeleteObject(p.into());
            }
            4 => {
                // Pen: a short freehand wave.
                let p = pen(stroke, ink);
                let old = SelectObject(dc, p.into());
                let amplitude = px(5);
                let step = ((sample.right - sample.left) / 4).max(1);
                let _ = Polyline(
                    dc,
                    &[
                        POINT { x: sample.left, y: cy + amplitude },
                        POINT { x: sample.left + step, y: cy - amplitude },
                        POINT { x: sample.left + 2 * step, y: cy + amplitude / 2 },
                        POINT { x: sample.left + 3 * step, y: cy - amplitude / 2 },
                        POINT { x: sample.right, y: cy + amplitude },
                    ],
                );
                SelectObject(dc, old);
                let _ = DeleteObject(p.into());
            }
            5 => {
                // Highlighter: line, filled rectangle, or freehand band.
                let bar = ((tool.size / 4.0).round() as i32).clamp(px(3), px(9));
                let tone = blend(ink, tool.opacity);
                match tool.mode {
                    1 => {
                        let brush = CreateSolidBrush(COLORREF(tone));
                        let old = SelectObject(dc, brush.into());
                        let r = RECT {
                            left: sample.left,
                            top: cy - bar,
                            right: sample.right,
                            bottom: cy + bar,
                        };
                        let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(3), px(3));
                        SelectObject(dc, old);
                        let _ = DeleteObject(brush.into());
                    }
                    2 => {
                        let p = pen(bar, tone);
                        let old = SelectObject(dc, p.into());
                        let _ = Polyline(
                            dc,
                            &[
                                POINT { x: sample.left, y: cy + px(3) },
                                POINT { x: sample.left + px(8), y: cy - px(4) },
                                POINT { x: sample.left + px(16), y: cy + px(4) },
                                POINT { x: sample.right, y: cy - px(2) },
                            ],
                        );
                        SelectObject(dc, old);
                        let _ = DeleteObject(p.into());
                    }
                    _ => {
                        let p = pen(bar, tone);
                        let old = SelectObject(dc, p.into());
                        let _ = MoveToEx(dc, sample.left, cy + px(2), None);
                        let _ = LineTo(dc, sample.right, cy + px(2));
                        SelectObject(dc, old);
                        let _ = DeleteObject(p.into());
                    }
                }
            }
            6 => {
                // Text: real font at the configured size, capped to fit the card.
                let size = tool.size.clamp(10.0, 20.0).round() as i32;
                let family = super::tray::to_wide(&config.text_font_family);
                let font = CreateFontW(
                    -px(size),
                    0,
                    0,
                    0,
                    if tool.mode == 1 { 700 } else { 400 },
                    if tool.flag { 1 } else { 0 },
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    DEFAULT_PITCH.0 as u32,
                    PCWSTR(family.as_ptr()),
                );
                let old = SelectObject(dc, font.into());
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(ink));
                let mut text: Vec<u16> = "Aa".encode_utf16().collect();
                let mut bounds = sample;
                let _ = DrawTextW(
                    dc,
                    &mut text,
                    &mut bounds,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
            }
            7 => {
                // Mosaic: block grid, or soft bars when blur is selected.
                let block = ((tool.size / 8.0).round() as i32).clamp(px(3), px(6));
                let tone = blend(0x006a7484, 0.75);
                let brush = CreateSolidBrush(COLORREF(tone));
                if tool.mode == 1 {
                    for row in 0..3 {
                        let top = cy - px(7) + row * px(5);
                        let _ = FillRect(
                            dc,
                            &RECT {
                                left: sample.left,
                                top,
                                right: sample.right,
                                bottom: top + px(4),
                            },
                            brush,
                        );
                    }
                } else {
                    for row in 0..2 {
                        for column in 0..3 {
                            let left = sample.left + column * (block + px(1));
                            let top = cy - block + row * (block + px(1));
                            let _ = FillRect(
                                dc,
                                &RECT {
                                    left,
                                    top,
                                    right: left + block,
                                    bottom: top + block,
                                },
                                brush,
                            );
                        }
                    }
                }
                let _ = DeleteObject(brush.into());
            }
            8 => {
                // Solid block: the configured fill at its opacity, with a hairline
                // so a dark block still reads on a dark card.
                let brush = CreateSolidBrush(COLORREF(blend(ink, tool.opacity)));
                let old = SelectObject(dc, brush.into());
                let r = RECT {
                    left: sample.left + px(1),
                    top: cy - px(7),
                    right: sample.right - px(1),
                    bottom: cy + px(7),
                };
                let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(4), px(4));
                SelectObject(dc, old);
                let _ = DeleteObject(brush.into());
                let edge = pen(px(1).max(1), muted);
                let old = SelectObject(dc, edge.into());
                let none = SelectObject(dc, GetStockObject(NULL_BRUSH));
                let _ = RoundRect(dc, r.left, r.top, r.right, r.bottom, px(4), px(4));
                SelectObject(dc, none);
                SelectObject(dc, old);
                let _ = DeleteObject(edge.into());
            }
            _ => {
                // Serial: filled or outlined disc with its number.
                let r = px(8);
                let p = pen(px(1).max(1), ink);
                let old_pen = SelectObject(dc, p.into());
                let fill = if tool.mode == 0 {
                    SelectObject(dc, CreateSolidBrush(COLORREF(ink)).into())
                } else {
                    SelectObject(dc, GetStockObject(NULL_BRUSH))
                };
                let _ = Ellipse(dc, sample.left + px(2), cy - r, sample.left + px(2) + 2 * r, cy + r);
                SelectObject(dc, fill);
                SelectObject(dc, old_pen);
                let _ = DeleteObject(p.into());
                let font = CreateFontW(
                    -px(12),
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    DEFAULT_PITCH.0 as u32,
                    w!("Microsoft YaHei UI"),
                );
                let old = SelectObject(dc, font.into());
                SetBkMode(dc, TRANSPARENT);
                SetTextColor(dc, COLORREF(if tool.mode == 0 { paper } else { ink }));
                let mut text: Vec<u16> = "1".encode_utf16().collect();
                let mut bounds = RECT {
                    left: sample.left + px(2),
                    top: cy - r,
                    right: sample.left + px(2) + 2 * r,
                    bottom: cy + r,
                };
                let _ = DrawTextW(
                    dc,
                    &mut text,
                    &mut bounds,
                    DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                );
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
            }
        }
        labels.push(SettingsLabel {
            bounds: RECT {
                left: x0,
                top: area.bottom - px(13),
                right: x0 + cell,
                bottom: area.bottom,
            },
            clip: None,
            text: (*caption).to_string(),
            ink: muted,
            alignment: DT_CENTER,
            size: 12,
            weight: 400,
        });
    }
}

/// Restore exactly one annotation tool's defaults; other tools keep their values.
fn reset_tool(c: &mut AppConfig, index: usize) {
    c.tools[index] = AppConfig::default().tools[index];
}

fn restore_page(c: &mut AppConfig, page: usize) {    let d = AppConfig::default();
    macro_rules! reset{($($f:ident),+)=>{$(c.$f=d.$f;)+};}
    match page {
        0 => {
            reset!(settings_theme, copy_notice, copy_notice_ms, auto_start);
        }
        1 => {
            reset!(capture_hotkey, pin_hotkey);
        }
        2 => {
            reset!(
                capture_detection,
                capture_magnifier,
                capture_rgb,
                region_history
            );
        }
        3 => {
            reset!(
                geometry_ellipse,
                toolbar_hints,
                default_stroke,
                text_font_size,
                highlighter_alpha,
                mosaic_block,
                serial_style,
                serial_size,
                serial_color,
                text_font_family,
                text_font_label
            );
            c.tools = d.tools;
        }
        4 => {
            reset!(long_indicator, long_width, long_height);
        }
        5 => {
            reset!(pin_default_topmost, pin_default_opacity, confirm_close_pins);
        }
        6 => {
            reset!(
                ball_enabled,
                ball_x,
                ball_y,
                ball_size,
                ball_hover,
                ball_snap,
                ball_remember,
                ball_hide_capture
            );
        }
        7 => {
            reset!(
                remember_dir,
                save_directory,
                last_save_dir,
                default_save_format,
                jpeg_quality,
                save_notice
            );
        }
        _ => {}
    }
}
fn confirm(hwnd: HWND, message: &str) -> bool {
    unsafe {
        crate::editor::chrome::confirm(
            Some(hwnd),
            crate::editor::chrome::Card::ask("Tacklume 设置", message, "确认"),
        )
    }
}
fn reset_all(s: &mut State) -> Result<(), String> {
    if confirm(s.hwnd, "恢复所有设置为默认值？") {
        s.config = AppConfig::default();
        s.commit()?;
    }
    Ok(())
}
fn reset_position(s: &mut State) -> Result<(), String> {
    s.config.ball_x = i32::MIN;
    s.config.ball_y = i32::MIN;
    s.commit()
}
fn clear_history(_: &mut State) -> Result<(), String> {
    crate::editor::session::clear_region_history();
    Ok(())
}
fn copy_version(s: &mut State) -> Result<(), String> {
    unsafe {
        crate::editor::session::copy_position_text(
            s.hwnd,
            &format!(
                "Tacklume {} ({})",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::ARCH
            ),
        )
    }
}
fn shell(s: &State, path: &str) -> Result<(), String> {
    let text = super::tray::to_wide(path);
    let result = unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            Some(s.hwnd),
            w!("open"),
            PCWSTR(text.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    if result.0 as isize <= 32 {
        Err("无法打开目标".into())
    } else {
        Ok(())
    }
}
fn windows_languages(s: &mut State) -> Result<(), String> {
    shell(s, "ms-settings:regionlanguage")
}

fn open_pin_manager(s: &mut State) -> Result<(), String> {
    unsafe { super::runtime::open_pin_manager(s.hwnd) }
}

fn select_ocr_language(s: &mut State) -> Result<(), String> {
    let languages = crate::editor::ocr::available_languages();
    let items = languages.as_deref().unwrap_or_default();
    let selected = unsafe {
        let menu = CreatePopupMenu().map_err(|e| e.to_string())?;
        let populate = || -> windows::core::Result<()> {
            let active = |tag: &str| {
                if s.config.ocr_language.eq_ignore_ascii_case(tag) {
                    MF_CHECKED
                } else {
                    MF_UNCHECKED
                }
            };
            AppendMenuW(menu, MF_STRING | active(""), 1, w!("跟随系统"))?;
            for (index, (tag, name)) in items.iter().enumerate() {
                let caption = super::tray::to_wide(&format!("{name} ({tag})"));
                AppendMenuW(
                    menu,
                    MF_STRING | active(tag),
                    index + 2,
                    PCWSTR(caption.as_ptr()),
                )?;
            }
            if items.is_empty() {
                AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, w!("未找到可用的 OCR 语言"))?;
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, None)?;
            AppendMenuW(
                menu,
                MF_STRING,
                items.len() + 2,
                w!("打开 Windows 语言设置"),
            )
        };
        if let Err(error) = populate() {
            let _ = DestroyMenu(menu);
            return Err(error.to_string());
        }
        super::tray::track_menu(s.hwnd, menu) as usize
    };
    if selected == 0 {
        return Ok(());
    }
    if selected == items.len() + 2 {
        return windows_languages(s);
    }
    s.config.ocr_language = if selected == 1 {
        String::new()
    } else {
        items[selected - 2].0.clone()
    };
    s.commit()?;
    s.status = "识别语言已保存".into();
    Ok(())
}

fn repository(s: &mut State) -> Result<(), String> {
    shell(s, "https://github.com/Timiocoisin/Tacklume")
}
fn issues(s: &mut State) -> Result<(), String> {
    shell(s, "https://github.com/Timiocoisin/Tacklume/issues")
}
fn config_folder(s: &mut State) -> Result<(), String> {
    let path = config_path();
    let parent = path.parent().ok_or("找不到配置目录")?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    shell(s, &parent.to_string_lossy())
}
fn log_folder(s: &mut State) -> Result<(), String> {
    let path = s.log_dir.as_ref().ok_or("当前没有运行日志目录")?;
    shell(s, &path.to_string_lossy())
}
fn notices(s: &mut State) -> Result<(), String> {
    let content = include_str!("../../../../THIRD_PARTY_NOTICES.md");
    let text = super::tray::to_wide(content);
    unsafe {
        let _ = MessageBoxW(
            Some(s.hwnd),
            PCWSTR(text.as_ptr()),
            w!("第三方依赖许可"),
            MB_OK,
        );
    }
    Ok(())
}
fn diagnostics(s: &mut State) -> Result<(), String> {
    if let Some(path) = unsafe { config_dialog(s.hwnd, true) } {
        let text = format!(
            r#"version = "{}"
architecture = "{}"
config_version = {CONFIG_VERSION}
"#,
            env!("CARGO_PKG_VERSION"),
            std::env::consts::ARCH
        );
        std::fs::write(path, text).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn pick_directory(s: &mut State) -> Result<(), String> {
    use windows::Win32::{System::Com::CoTaskMemFree, UI::Shell::*};
    unsafe {
        let info = BROWSEINFOW {
            hwndOwner: s.hwnd,
            lpszTitle: w!("选择默认保存目录"),
            ulFlags: BIF_RETURNONLYFSDIRS,
            ..Default::default()
        };
        let item = SHBrowseForFolderW(&info);
        if item.is_null() {
            return Ok(());
        }
        let mut text = [0u16; 260];
        let usable = SHGetPathFromIDListW(item, &mut text).as_bool();
        CoTaskMemFree(Some(item.cast()));
        if !usable {
            return Err("无法读取所选位置".into());
        }
        let n = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        s.config.save_directory = String::from_utf16_lossy(&text[..n]);
        s.config.last_save_dir.clear();
        s.commit()
    }
}
unsafe fn config_dialog(hwnd: HWND, save: bool) -> Option<std::path::PathBuf> {
    use windows::{core::PWSTR, Win32::UI::Controls::Dialogs::*};
    let filter: Vec<_> = "TOML 配置 (*.toml)\0*.toml\0\0".encode_utf16().collect();
    let mut name = [0u16; 1024];
    let mut form = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: hwnd,
        lpstrFilter: PCWSTR(filter.as_ptr()),
        lpstrFile: PWSTR(name.as_mut_ptr()),
        nMaxFile: name.len() as u32,
        lpstrDefExt: w!("toml"),
        Flags: OFN_NOCHANGEDIR
            | OFN_PATHMUSTEXIST
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    let ok = if save {
        GetSaveFileNameW(&mut form)
    } else {
        GetOpenFileNameW(&mut form)
    };
    if !ok.as_bool() {
        return None;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    Some(std::path::PathBuf::from(String::from_utf16_lossy(
        &name[..end],
    )))
}
fn export(s: &mut State) -> Result<(), String> {
    if let Some(path) = unsafe { config_dialog(s.hwnd, true) } {
        s.config.write_to(&path).map_err(|e| e.to_string())?;
    }
    Ok(())
}
fn import(s: &mut State) -> Result<(), String> {
    let Some(path) = (unsafe { config_dialog(s.hwnd, false) }) else {
        return Ok(());
    };
    let contents = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    if !contents.lines().any(|line| {
        line.trim().starts_with("config_version") || line.trim().starts_with("jpeg_quality")
    }) {
        return Err("该文件不是 Tacklume 设置".into());
    }
    let config = crate::config::parse_toml(&contents).ok_or("配置无效")?;
    if confirm(s.hwnd, "导入将替换当前设置。继续吗？") {
        s.config = config;
        s.commit()?;
    }
    Ok(())
}
unsafe fn text(
    dc: HDC,
    font: HFONT,
    value: &str,
    mut r: RECT,
    color: u32,
    align: DRAW_TEXT_FORMAT,
) {
    if value.is_empty() {
        return;
    }
    let old = SelectObject(dc, font.into());
    SetBkMode(dc, TRANSPARENT);
    SetTextColor(dc, COLORREF(color));
    DrawTextW(
        dc,
        &mut value.encode_utf16().collect::<Vec<_>>(),
        &mut r,
        align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
    SelectObject(dc, old);
}
fn value(c: Control, config: &mut AppConfig) -> String {
    match c {
        Control::Switch(f) => if *f(config) { "开" } else { "关" }.into(),
        Control::Choice(f, items) => items[(*f(config) as usize).min(items.len() - 1)].into(),
        Control::Number(f, _, _, _, unit) => format!("{}{}", *f(config), unit),
        Control::Float(f, _, _, _, factor, unit) => format!("{:.0}{}", *f(config) * factor, unit),
        Control::Read(v) | Control::Action(_, v) => v.into(),
        Control::ToolReset(_) => "恢复".into(),
        Control::TextFace => config.text_font_label.clone(),
        Control::OcrLanguage => {
            if config.ocr_language.is_empty() {
                "跟随系统".into()
            } else {
                config.ocr_language.clone()
            }
        }
        Control::Hotkey(index) => super::hotkeys::display(
            [config.capture_hotkey, config.pin_hotkey, config.ocr_hotkey][index],
        ),
        Control::Format => if config.default_save_format == "png" {
            "PNG"
        } else {
            "JPEG"
        }
        .into(),
    }
}
unsafe fn nav_glyph(dc: HDC, index: usize, x: i32, y: i32, dpi: u32, color: u32) {
    let paths: &[&[(i32, i32)]] = match index {
        0 => &[
            &[(-7, -4), (7, -4)],
            &[(-7, 4), (7, 4)],
            &[(-3, -7), (-3, -1)],
            &[(3, 1), (3, 7)],
        ],
        1 => &[
            &[(-8, -5), (8, -5), (8, 5), (-8, 5), (-8, -5)],
            &[(-5, -1), (5, -1)],
            &[(-3, 2), (3, 2)],
        ],
        2 => &[
            &[(-7, -3), (-7, -7), (-3, -7)],
            &[(3, -7), (7, -7), (7, -3)],
            &[(7, 3), (7, 7), (3, 7)],
            &[(-3, 7), (-7, 7), (-7, 3)],
        ],
        3 => &[
            &[(-7, 7), (-6, 2), (4, -8), (8, -4), (-2, 6), (-7, 7)],
            &[(2, -6), (6, -2)],
        ],
        4 => &[
            &[(-4, -8), (-7, -8), (-7, 8), (-4, 8)],
            &[(4, -8), (7, -8), (7, 8), (4, 8)],
            &[(0, -5), (0, 5)],
            &[(-2, 3), (0, 5), (2, 3)],
        ],
        5 => &[
            &[
                (2, -8),
                (8, -2),
                (4, -1),
                (1, 2),
                (1, 5),
                (-5, -1),
                (-2, -1),
                (1, -4),
                (2, -8),
            ],
            &[(-2, 2), (-7, 7)],
        ],
        6 => &[
            &[
                (-7, -3),
                (-3, -7),
                (3, -7),
                (7, -3),
                (7, 3),
                (3, 7),
                (-3, 7),
                (-7, 3),
                (-7, -3),
            ],
            &[(-2, 0), (2, 0)],
        ],
        7 => &[
            &[(0, -8), (0, 3)],
            &[(-4, -1), (0, 3), (4, -1)],
            &[(-7, 3), (-7, 7), (7, 7), (7, 3)],
        ],
        _ => &[
            &[
                (-7, -3),
                (-3, -7),
                (3, -7),
                (7, -3),
                (7, 3),
                (3, 7),
                (-3, 7),
                (-7, 3),
                (-7, -3),
            ],
            &[(0, -3), (0, -2)],
            &[(0, 0), (0, 4)],
        ],
    };
    let px = |v| (v * dpi as i32) / 96;
    let pen = CreatePen(PS_SOLID, scale(1, dpi).max(1), COLORREF(color));
    let old = SelectObject(dc, pen.into());
    for path in paths {
        let points: Vec<_> = path
            .iter()
            .map(|&(a, b)| POINT {
                x: x + px(a),
                y: y + px(b),
            })
            .collect();
        let _ = Polyline(dc, &points);
    }
    SelectObject(dc, old);
    let _ = DeleteObject(pen.into());
}

const ROW_HEIGHT: i32 = 56;
const SECTION_GAP: i32 = 31;
const CONTENT_START: i32 = 104;
const PREVIEW_START: i32 = 178;

fn section_at(page: usize, index: usize) -> Option<&'static str> {
    const SECTIONS: [&[(usize, &str)]; 9] = [
        &[(0, "外观与通知"), (3, "应用行为"), (5, "配置管理")],
        &[(0, "全局快捷键"), (2, "截图与编辑"), (9, "桌面贴图")],
        &[(0, "定位与取色"), (3, "选区记录"), (5, "文字识别")],
        &[(0, "形状工具"), (13, "线条与箭头"), (29, "荧光笔与文字"), (40, "遮挡与色块"), (47, "橡皮与序号"), (54, "操作提示")],
        &[(0, "预览"), (2, "拼接与限制")],
        &[(0, "新建贴图"), (2, "批量操作"), (3, "缩放与管理")],
        &[(0, "显示与交互"), (3, "停靠与位置")],
        &[(0, "保存位置"), (2, "格式与通知")],
        &[(0, "构建与诊断"), (4, "应用信息")],
    ];
    SECTIONS[page]
        .iter()
        .find_map(|&(i, label)| (i == index).then_some(label))
}

fn row_offset(page: usize, rows: &[(usize, usize, Row)], position: usize, searching: bool) -> i32 {
    if rows.is_empty() {
        return 0;
    }
    let group_count = if searching {
        0
    } else {
        rows[..=position.min(rows.len().saturating_sub(1))]
            .iter()
            .filter(|(_, index, _)| section_at(page, *index).is_some())
            .count() as i32
    };
    position as i32 * ROW_HEIGHT + group_count * SECTION_GAP
}

fn list_start(s: &State) -> i32 {
    if s.query.is_empty() && matches!(s.page, 3 | 6) {
        PREVIEW_START
    } else {
        CONTENT_START
    }
}

unsafe fn paint(s: &mut State, target: HDC) {
    let mut frame = RECT::default();
    let _ = GetClientRect(s.hwnd, &mut frame);
    let buffer = Surface::new(target, frame.right.max(1), frame.bottom.max(1));
    let dc = buffer.as_ref().map_or(target, |b| b.dc);
    let theme = Palette::LIGHT.pick(s.dark);
    let (bg, nav, paper, ink, muted, line, active, hot, blue) = (
        theme.bg,
        theme.nav,
        theme.surface_raised,
        theme.ink,
        theme.ink_muted,
        theme.outline,
        theme.accent_soft,
        theme.hover,
        theme.accent,
    );
    // Switch knob / recessed control face read correctly in both themes.
    let knob = if s.dark { theme.ink } else { theme.surface_raised };
    let control_fill = theme.surface_sunken;
    let px = |n| scale(n, s.dpi);
    let at = |left, top, right, bottom| RECT {
        left,
        top,
        right,
        bottom,
    };
    let mut labels = Vec::new();
    let mut text_clip = None;
    macro_rules! label {
        ($font:expr,$value:expr,$bounds:expr,$ink:expr,$align:expr $(,)?) => {{
            let (size, weight) = if $font == s.title {
                (25, 650)
            } else if $font == s.small {
                (12, 400)
            } else {
                (14, 500)
            };
            let value: &str = $value;
            let bounds: RECT = $bounds;
            if !value.is_empty() && bounds.right > bounds.left && bounds.bottom > bounds.top {
                labels.push(SettingsLabel {
                    bounds,
                    clip: text_clip,
                    text: value.to_owned(),
                    ink: $ink,
                    alignment: $align,
                    size,
                    weight,
                });
            }
        }};
    }
    let side = px(200);
    let left = side + px(32);
    let right = frame.right - px(32);
    fill(dc, frame, bg);
    fill(dc, at(0, 0, side, frame.bottom), nav);
    fill(dc, at(side, 0, side + 1, frame.bottom), line);
    if !s.icon.0.is_null() {
        let _ = DrawIconEx(
            dc,
            px(16),
            px(17),
            s.icon,
            px(31),
            px(31),
            0,
            None,
            DI_NORMAL,
        );
    }
    label!(
        s.font,
        "Tacklume",
        at(px(54), px(17), side - px(12), px(48)),
        ink,
        DT_LEFT,
    );
    let search_frame = at(px(16), px(71), side - px(16), px(103));
    rounded(dc, search_frame, px(Radius::CONTROL), paper, line, 1);
    let pen = CreatePen(PS_SOLID, px(1).max(1), COLORREF(muted));
    let old_pen = SelectObject(dc, pen.into());
    let old_brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
    let _ = Ellipse(dc, px(25), px(81), px(34), px(90));
    let _ = Polyline(
        dc,
        &[
            POINT {
                x: px(32),
                y: px(88),
            },
            POINT {
                x: px(37),
                y: px(93),
            },
        ],
    );
    SelectObject(dc, old_brush);
    SelectObject(dc, old_pen);
    let _ = DeleteObject(pen.into());
    for (i, title) in PAGES.iter().enumerate() {
        let y = px(116) + i as i32 * px(38);
        let r = at(px(10), y, side - px(10), y + px(34));
        let picked = i == s.page && s.query.is_empty();
        if picked {
            rounded(dc, r, px(Radius::CONTROL), active, active, 1);
        }
        nav_glyph(
            dc,
            i,
            px(34),
            y + px(17),
            s.dpi,
            if picked { blue } else { muted },
        );
        label!(
            s.font,
            title,
            at(px(55), y, side - px(15), r.bottom),
            if picked { blue } else { ink },
            DT_LEFT,
        );
    }
    label!(
        s.title,
        if s.query.is_empty() {
            PAGES[s.page]
        } else {
            "搜索结果"
        },
        at(left, px(20), right - px(132), px(65)),
        ink,
        DT_LEFT,
    );
    if s.query.is_empty() && s.page != 8 {
        let r = at(right - px(120), px(27), right, px(58));
        rounded(dc, r, px(Radius::CONTROL), paper, line, 1);
        label!(s.small, "恢复本页默认", r, muted, DT_CENTER);
    }
    let detail = if s.query.is_empty() {
        [
            "管理界面外观、通知与配置文件",
            "修改全局快捷键，查看操作说明",
            "调整识别、取色和选区记录",
            "调整各标注工具的默认颜色、粗细与样式，上方实时预览",
            "调整纵向拼接与预览",
            "设置新贴图的默认行为",
            "调整桌面入口的外观和交互",
            "选择默认目录与图像格式",
            "查看版本、许可和本地诊断信息",
        ][s.page]
    } else {
        "选择条目以跳转到所在页面"
    };
    label!(
        s.small,
        detail,
        at(left, px(66), right, px(88)),
        muted,
        DT_LEFT,
    );
    fill(dc, at(left, px(97), right, px(97) + 1), line);
    let show_preview = s.query.is_empty() && matches!(s.page, 3 | 6);
    if show_preview {
        let card = at(left, px(108), right, px(166));
        rounded(dc, card, px(Radius::CARD), paper, line, 1);
        label!(
            s.small,
            "实时预览",
            at(left + px(16), px(116), left + px(116), px(153)),
            muted,
            DT_LEFT,
        );
        if s.page == 6 {
            let size = px((s.config.ball_size as i32).min(54));
            let center = left + px(144);
            let top = px(136) - size / 2;
            let face = at(center, top, center + size, top + size);
            rounded(
                dc,
                face,
                px(16),
                if s.config.ball_enabled { active } else { hot },
                line,
                1,
            );
            if !s.icon.0.is_null() {
                let logo = (size * 2 / 3).max(1);
                let _ = DrawIconEx(
                    dc,
                    face.left + (size - logo) / 2,
                    face.top + (size - logo) / 2,
                    s.icon,
                    logo,
                    logo,
                    0,
                    None,
                    DI_NORMAL,
                );
            }
        } else {
            paint_defaults_preview(
                dc,
                at(left + px(116), px(112), right - px(12), px(162)),
                s.dpi,
                &s.config,
                muted,
                paper,
                &mut labels,
            );
        }
    }
    let start = px(list_start(s));
    let bottom = frame.bottom - px(36);
    let clip = SaveDC(dc);
    IntersectClipRect(dc, left, start, right, bottom.max(start));
    text_clip = Some(at(left, start, right, bottom.max(start)));
    let data = s.records();
    s.hits.clear();
    if data.is_empty() {
        label!(
            s.font,
            "没有匹配的设置",
            at(left, start, right, start + px(51)),
            muted,
            DT_LEFT,
        );
    }
    let searching = !s.query.is_empty();
    for (pos, &(page, index, row)) in data.iter().enumerate() {
        let y = start + px(row_offset(page, &data, pos, searching)) - s.scroll;
        let r = at(left, y, right, y + px(ROW_HEIGHT));
        if !searching {
            if let Some(section) = section_at(page, index) {
                let end = data[pos + 1..]
                    .iter()
                    .position(|(_, i, _)| section_at(page, *i).is_some())
                    .unwrap_or(data.len() - pos - 1);
                let last = row_offset(page, &data, pos + end, false);
                let group_bottom = start + px(last + ROW_HEIGHT) - s.scroll;
                rounded(dc, at(left, y, right, group_bottom), px(Radius::CARD), paper, line, 1);
                label!(
                    s.font,
                    section,
                    at(left + px(1), y - px(29), right, y - px(5)),
                    ink,
                    DT_LEFT,
                );
            } else {
                fill(dc, at(left + px(16), y, right - px(16), y + 1), line);
            }
        }
        if r.bottom <= start || r.top >= bottom {
            continue;
        }
        let highlight = s.hot == Some(s.hits.len()) || s.selected == pos;
        s.hits.push((
            at(left, y.max(start), right, r.bottom.min(bottom)),
            page,
            index,
        ));
        if searching || highlight {
            let inset = if searching {
                r
            } else {
                at(
                    r.left + px(4),
                    r.top + px(3),
                    r.right - px(4),
                    r.bottom - px(3),
                )
            };
            rounded(
                dc,
                inset,
                px(Radius::CONTROL),
                if highlight { hot } else { paper },
                if highlight && s.selected == pos {
                    blue
                } else {
                    line
                },
                1,
            );
        }
        let title = if s.query.is_empty() {
            row.0.into()
        } else {
            format!("{} · {}", PAGES[page], row.0)
        };
        label!(
            s.font,
            &title,
            at(left + px(18), y + px(6), right - px(182), y + px(28)),
            ink,
            DT_LEFT,
        );
        let hint = if page == 7 && index == 0 && !s.config.save_directory.is_empty() {
            &s.config.save_directory
        } else {
            row.1
        };
        label!(
            s.small,
            hint,
            at(left + px(18), y + px(28), right - px(178), y + px(49)),
            muted,
            DT_LEFT,
        );
        let control = at(right - px(170), y + px(11), right - px(13), y + px(43));
        if !s.query.is_empty() {
            label!(s.font, "›", control, blue, DT_RIGHT);
            continue;
        }
        if let Control::Switch(get) = row.2 {
            let checked = *get(&mut s.config);
            let track = at(
                control.right - px(45),
                y + px(16),
                control.right,
                y + px(39),
            );
            let face = if checked { blue } else { line };
            rounded(dc, track, px(22), face, face, 1);
            let head = if checked {
                track.right - px(20)
            } else {
                track.left + px(4)
            };
            let dot = at(head, track.top + px(4), head + px(15), track.top + px(19));
            rounded(dc, dot, px(15), knob, knob, 1);
            label!(
                s.small,
                if checked { "开" } else { "关" },
                at(
                    control.left,
                    control.top,
                    track.left - px(8),
                    control.bottom,
                ),
                muted,
                DT_RIGHT,
            );
            continue;
        }
        let read = matches!(row.2, Control::Read(_));
        let v = if let Control::Hotkey(index) = row.2 {
            if s.recorder == Some(index) {
                "请按快捷键…".into()
            } else {
                value(row.2, &mut s.config)
            }
        } else {
            value(row.2, &mut s.config)
        };
        if !read {
            rounded(
                dc,
                control,
                px(Radius::CONTROL),
                if matches!(row.2, Control::Switch(_)) && v == "开" {
                    active
                } else {
                    control_fill
                },
                line,
                1,
            );
        }
        label!(
            s.small,
            &v,
            control,
            if read { muted } else { blue },
            DT_CENTER,
        );
        if matches!(row.2, Control::Number(..) | Control::Float(..)) {
            label!(
                s.font,
                "−",
                at(control.left, y, control.left + px(43), r.bottom),
                muted,
                DT_CENTER,
            );
            label!(
                s.font,
                "+",
                at(control.right - px(43), y, control.right, r.bottom),
                blue,
                DT_CENTER,
            );
        }
    }
    let _ = RestoreDC(dc, clip);
    text_clip = None;
    label!(
        s.small,
        &s.status,
        at(left, frame.bottom - px(34), right, frame.bottom),
        muted,
        DT_LEFT,
    );
    let rendered = s
        .text_renderer
        .as_mut()
        .is_some_and(|renderer| renderer.paint(dc, frame, &labels).is_ok());
    if !rendered {
        for label in &labels {
            let saved = SaveDC(dc);
            if let Some(r) = label.clip {
                IntersectClipRect(dc, r.left, r.top, r.right, r.bottom);
            }
            let font = match label.size {
                12 => s.small,
                25 => s.title,
                _ => s.font,
            };
            text(
                dc,
                font,
                &label.text,
                label.bounds,
                label.ink,
                label.alignment,
            );
            let _ = RestoreDC(dc, saved);
        }
    }
    if buffer.is_some() {
        let _ = BitBlt(
            target,
            0,
            0,
            frame.right,
            frame.bottom,
            Some(dc),
            0,
            0,
            SRCCOPY,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{ToolDefault, TOOLS};
    use windows::Win32::System::StationsAndDesktops::*;

    #[test]
    fn setting_search_finds_specific_items() {
        let result: Vec<_> = PAGES
            .iter()
            .enumerate()
            .flat_map(|(page, _)| rows(page).into_iter().map(move |row| (page, row)))
            .filter(|(_, row)| row.0.contains("马赛克强度"))
            .map(|(page, row)| (page, row.0))
            .collect();
        assert_eq!(result, vec![(3, "马赛克强度")]);
        let shapes: Vec<_> = rows(3)
            .into_iter()
            .filter(|row| row.0.contains("矩形"))
            .map(|row| row.0)
            .collect();
        assert!(shapes.len() >= 5, "search should reach every rectangle row");
    }

    #[test]
    fn annotation_page_lists_every_tool_and_its_own_reset() {
        let page = rows(3);
        assert_eq!(page.len(), 55);
        let resets = page
            .iter()
            .filter(|row| matches!(row.2, Control::ToolReset(_)))
            .count();
        assert_eq!(resets, TOOLS.len(), "one reset row per annotation tool");
        for (index, name) in [
            (0, "形状工具"),
            (13, "线条与箭头"),
            (29, "荧光笔与文字"),
            (40, "遮挡与色块"),
            (47, "橡皮与序号"),
            (54, "操作提示"),
        ] {
            assert_eq!(section_at(3, index), Some(name), "section at {index}");
            if index > 0 {
                assert_eq!(section_at(3, index - 1), None);
            }
        }
        assert!(page[13].0.starts_with("直线"));
        assert!(page[29].0.starts_with("荧光笔"));
        assert!(page[40].0.starts_with("马赛克"));
        assert!(page[47].0.starts_with("橡皮"));
        assert!(page[54].0.starts_with("工具提示"));
    }

    #[test]
    fn row_controls_are_bound_to_the_matching_tool_field() {
        let mut config = AppConfig::default();
        let find = |name: &str| {
            rows(3)
                .into_iter()
                .find(|row| row.0 == name)
                .unwrap_or_else(|| panic!("missing row {name}"))
                .2
        };
        if let Control::Choice(f, _) = find("矩形颜色") {
            *f(&mut config) = 5;
        }
        assert_eq!(config.tools[RECT].color, 5);
        if let Control::Float(f, _, _, _, _, _) = find("椭圆线宽") {
            *f(&mut config) = 9.0;
        }
        assert_eq!(config.tools[ELLIPSE].size, 9.0);
        if let Control::Float(f, _, _, _, _, _) = find("荧光笔不透明度") {
            *f(&mut config) = 0.4;
        }
        assert_eq!(config.tools[HIGHLIGHTER].opacity, 0.4);
        if let Control::Float(f, _, _, _, _, _) = find("文字字号") {
            *f(&mut config) = 36.0;
        }
        assert_eq!(config.tools[TEXT].size, 36.0);
        if let Control::Choice(f, _) = find("序号样式") {
            *f(&mut config) = 2;
        }
        assert_eq!(config.tools[SERIAL].mode, 2);
        if let Control::Choice(f, _) = find("橡皮模式") {
            *f(&mut config) = 1;
        }
        assert_eq!(config.tools[ERASER].mode, 1);
    }

    #[test]
    fn general_page_exposes_auto_start_under_app_behaviour() {
        let page = rows(0);
        assert_eq!(page.len(), 8);
        assert_eq!(page[4].0, "开机自动启动");
        assert_eq!(section_at(0, 3), Some("应用行为"));
        assert_eq!(section_at(0, 4), None);
        assert_eq!(section_at(0, 5), Some("配置管理"));
        assert_eq!(section_at(0, 6), None);
        let mut config = AppConfig::default();
        if let Control::Switch(f) = page[4].2 {
            *f(&mut config) = !*f(&mut config);
        }
        assert!(config.auto_start, "the toggle must bind to auto_start");
    }

    #[test]
    fn restoring_the_general_page_turns_auto_start_off() {
        let mut config = AppConfig::default();
        config.auto_start = true;
        restore_page(&mut config, 0);
        assert!(!config.auto_start);
    }

    #[test]
    fn per_tool_reset_leaves_the_other_tools_alone() {
        let mut config = AppConfig::default();
        config.tools[RECT] = ToolDefault::new(5, 40.0, 0.30, 2, 4, false);
        config.tools[TEXT] = ToolDefault::new(1, 60.0, 0.50, 1, 0, true);
        reset_tool(&mut config, RECT);
        assert_eq!(config.tools[RECT], AppConfig::default().tools[RECT]);
        assert_eq!(config.tools[TEXT].size, 60.0);
        assert_eq!(config.tools[TEXT].mode, 1);
    }

    #[test]
    fn page_restore_resets_all_annotation_defaults_only() {
        let mut config = AppConfig::default();
        config.tools[TEXT].size = 96.0;
        config.tools[MOSAIC].mode = 1;
        config.geometry_ellipse = true;
        config.toolbar_hints = false;
        config.long_width = 300;
        restore_page(&mut config, 3);
        assert_eq!(config.tools, AppConfig::default().tools);
        assert!(!config.geometry_ellipse);
        assert!(config.toolbar_hints);
        assert_eq!(config.long_width, 300, "other pages must be untouched");
    }

    #[test]
    fn preview_reflects_a_changed_tool_default() {
        unsafe {
            let screen = GetDC(None);
            let (width, height) = (1000, 54);
            let render = |config: &AppConfig| {
                let surface =
                    crate::editor::soft_layer::Surface::new(screen, width, height).unwrap();
                fill(
                    surface.dc,
                    RECT {
                        left: 0,
                        top: 0,
                        right: width,
                        bottom: height,
                    },
                    0x00ffffff,
                );
                let mut labels = Vec::new();
                paint_defaults_preview(
                    surface.dc,
                    RECT {
                        left: 0,
                        top: 0,
                        right: width,
                        bottom: height,
                    },
                    96,
                    config,
                    0x006a7484,
                    0x00ffffff,
                    &mut labels,
                );
                assert_eq!(labels.len(), 10, "one caption per tool sample");
                let _ = GdiFlush();
                std::slice::from_raw_parts(surface.pixels, (width * height) as usize).to_vec()
            };
            let mut config = AppConfig::default();
            let red = render(&config);
            config.tools[RECT].color = 4;
            let blue = render(&config);
            let _ = ReleaseDC(None, screen);
            assert_ne!(red, blue, "changing the rect colour must repaint the preview");
        }
    }

    #[test]
    fn renders_nine_settings_pages_on_private_desktop() {
        let Some(output) = std::env::var_os("TACKLUME_SETTINGS_EVIDENCE") else {
            return;
        };
        let output = std::path::PathBuf::from(output);
        std::fs::create_dir_all(&output).unwrap();
        let desktop = std::thread::spawn(move || unsafe {
            let name =
                super::super::tray::to_wide(&format!("TacklumeSettings-{}", std::process::id()));
            let desktop = CreateDesktopW(
                PCWSTR(name.as_ptr()),
                PCWSTR::null(),
                None,
                DESKTOP_CONTROL_FLAGS(0),
                DESKTOP_CREATEWINDOW.0 | DESKTOP_READOBJECTS.0 | DESKTOP_WRITEOBJECTS.0,
                None,
            )
            .unwrap();
            SetThreadDesktop(desktop).unwrap();
            let icon = super::super::tray::load_app_icon().unwrap_or_default();
            open(icon, None);
            let hwnd = WINDOW;
            assert!(!hwnd.0.is_null());
            open(icon, None);
            let second = WINDOW;
            assert_eq!(second, hwnd);
            let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
            (*state).dpi = 144;
            // Evidence must not depend on the machine's real config file.
            (*state).config = AppConfig::default();
            (*state).fonts();
            SetWindowPos(hwnd, None, 0, 0, 1440, 1020, SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
            let save = |state: &mut State, name: &str| {
                let mut rect = RECT::default();
                GetClientRect(hwnd, &mut rect).unwrap();
                let dc = GetDC(None);
                let image = Surface::new(dc, rect.right, rect.bottom).unwrap();
                let _ = ReleaseDC(None, dc);
                paint(state, image.dc);
                let _ = SetViewportOrgEx(image.dc, state.px(42), state.px(77), None);
                SendMessageW(
                    state.search,
                    WM_PRINT,
                    Some(WPARAM(image.dc.0 as usize)),
                    Some(LPARAM(
                        (PRF_CLIENT | PRF_NONCLIENT | PRF_ERASEBKGND) as isize,
                    )),
                );
                let _ = GdiFlush();
                let data =
                    std::slice::from_raw_parts(image.pixels, (rect.right * rect.bottom) as usize);
                let pixels = data
                    .iter()
                    .flat_map(|[b, g, r, _]| [*b, *g, *r, 255])
                    .collect();
                let image = tacklume_output::image::OwnedImage::from_bgra(
                    rect.right as u32,
                    rect.bottom as u32,
                    pixels,
                    tacklume_output::image::SourceType::Synthetic,
                )
                .unwrap();
                tacklume_output::encode::encode_to_file(
                    &image,
                    &output.join(format!("{name}.png")),
                    &Default::default(),
                )
                .unwrap();
            };
            (*state).dark = false;
            for page in 0..PAGES.len() {
                (*state).page = page;
                save(&mut *state, &format!("page-{}", page + 1));
            }
            (*state).dark = true;
            (*state).page = 0;
            save(&mut *state, "dark");
            // Auto-start row in its "on" state (registry untouched: value comes
            // from the state's config mirror).
            (*state).dark = false;
            (*state).config.auto_start = true;
            save(&mut *state, "auto-start-on");
            (*state).config.auto_start = false;
            (*state).page = 3;
            save(&mut *state, "dark-annotation");
            // Lower half of the annotation page (eraser / serial / hints).
            (*state).dark = false;
            (*state).page = 3;
            (*state).scroll = (*state).px(2500);
            save(&mut *state, "annotation-lower");
            (*state).scroll = 0;
            // Search across every page: the annotation rows must be reachable here.
            (*state).dark = false;
            (*state).query = "马赛克".into();
            let _ = SetWindowTextW((*state).search, w!("马赛克"));
            save(&mut *state, "search");
            // Picking a result must jump to its page and scroll it into view.
            let target = rows(3)
                .iter()
                .position(|row| row.0 == "序号样式")
                .expect("serial style row");
            (*state).page = 0;
            (*state).query = "序号样式".into();
            (*state).activate(3, target, false);
            assert_eq!((*state).page, 3);
            assert!(
                (*state).scroll > (*state).px(1000),
                "search jump should scroll to the lower tool group"
            );
            save(&mut *state, "search-jump");
            (*state).query.clear();
            let _ = SetWindowTextW((*state).search, w!(""));
            (*state).scroll = 0;
            (*state).page = 1;
            (*state).activate(1, 0, false);
            assert_eq!((*state).recorder, Some(0));
            save(&mut *state, "hotkey-recording");
            use windows::Win32::UI::Input::KeyboardAndMouse::*;
            let mods = MOD_CONTROL | MOD_ALT | MOD_SHIFT;
            let key = |vk: VIRTUAL_KEY| (mods.0 << 16) | u32::from(vk.0);
            super::super::hotkeys::start(hwnd, [key(VK_F9), key(VK_F10)]);
            RegisterHotKey(Some((*state).search), 77, mods, u32::from(VK_F11.0)).unwrap();
            let error = super::super::hotkeys::replace([key(VK_F11), key(VK_F10)]).unwrap_err();
            assert_eq!(super::super::hotkeys::action(10), Some(0));
            assert!(super::super::hotkeys::replace([key(VK_F8), key(VK_F10)]).is_ok());
            assert_eq!(super::super::hotkeys::action(11), Some(0));
            (*state).recorder = None;
            (*state).status = error;
            save(&mut *state, "hotkey-conflict");
            let _ = UnregisterHotKey(Some((*state).search), 77);
            super::super::hotkeys::stop();
            DestroyWindow(hwnd).unwrap();
            let closed = WINDOW;
            assert!(closed.0.is_null());
            desktop.0 as usize
        })
        .join()
        .unwrap();
        unsafe {
            let _ = CloseDesktop(HDESK(desktop as *mut _));
        }
    }
}
