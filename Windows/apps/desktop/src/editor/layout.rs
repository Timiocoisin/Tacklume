use super::theme::ToolbarTheme;
use tacklume_capture::coordinate::NormRect;
use windows::Win32::Foundation::RECT;

pub const ERASER: usize = 7;
pub const SERIAL: usize = 8;
pub const ACTION_START: usize = SERIAL + 1;

pub const PIN: usize = ACTION_START + 2;
pub const LONG_CAPTURE: usize = ACTION_START + 5;
pub const COPY_TEXT: usize = ACTION_START + 6;
pub const CANCEL: usize = ACTION_START + 7;
pub const FINISH: usize = ACTION_START + 8;
pub const GROUP_STARTS: [usize; 3] = [ACTION_START, PIN, CANCEL];

pub const LABELS: [&str; 18] = [
    "几何图形 (Tab 切换形状)",
    "直线",
    "箭头",
    "画笔",
    "荧光笔",
    "文字",
    "马赛克",
    "橡皮擦 (E)",
    "序号 (Shift+4)",
    "撤销 (Ctrl+Z)",
    "重做 (Ctrl+Y)",
    "贴图",
    "复制 (Ctrl+C)",
    "另存为 (Ctrl+S)",
    "长截图 (L)",
    "复制文字 (本地 OCR)",
    "取消 (Esc)",
    "完成 (Enter)",
];

#[derive(Debug, Default)]
pub struct Layout {
    pub window: RECT,
    pub buttons: Vec<RECT>,
}

pub fn scale(dip: i32, dpi: u32) -> i32 {
    (dip * dpi as i32 + 48) / 96
}

pub fn layout(selection: NormRect, monitor: RECT, dpi: u32, ocr_visible: bool) -> Layout {
    let available = (monitor.right - monitor.left).max(1);
    let pad_x = scale(ToolbarTheme::MAIN_PAD_X, dpi).min((available - 1) / 2);
    let pad_y = scale(ToolbarTheme::MAIN_PAD_Y, dpi);
    let gap = scale(ToolbarTheme::MAIN_GAP, dpi);
    let group_gap = scale(ToolbarTheme::MAIN_GROUP_GAP, dpi);
    let button_size = scale(ToolbarTheme::MAIN_BUTTON, dpi);
    let button_width = button_size.min(available - 2 * pad_x);
    let total = LABELS.len() as i32 - i32::from(!ocr_visible);
    let tools = ACTION_START as i32;
    let row_width = |count| 2 * pad_x + count * (button_width + gap) - gap;
    let extra = group_gap * GROUP_STARTS.len() as i32;
    let single_row = row_width(total) + extra <= available;
    // On narrower screens put the whole action group on the next row when it fits.
    let fit = ((available - 2 * pad_x + gap) / (button_width + gap)).clamp(1, tools);
    let columns = if single_row {
        total
    } else {
        (2..=fit)
            .rev()
            .find(|columns| (total - 1) % columns != 0)
            .unwrap_or(fit)
    };
    let rows = (total + columns - 1) / columns;
    let width = row_width(columns) + if single_row { extra } else { 0 };
    let height = 2 * pad_y + rows * (button_size + gap) - gap;
    let edge = scale(5, dpi).min((available - width).max(0) / 2);
    let x =
        (selection.right - width - edge).clamp(monitor.left + edge, monitor.right - width - edge);
    let clearance = scale(5, dpi);
    // Keep space for the tool name below the toolbar, including on the lower screen edge.
    let bottom = (monitor.bottom - scale(31, dpi)).max(monitor.top + height);
    let below = selection.bottom + clearance;
    let y = if below + height <= bottom {
        below
    } else {
        selection.top - clearance - height
    }
    .clamp(monitor.top, (bottom - height).max(monitor.top));

    let buttons = (0..LABELS.len() as i32)
        .map(|id| {
            if !ocr_visible && id == COPY_TEXT as i32 {
                return RECT::default();
            }
            let index = id - i32::from(!ocr_visible && id > COPY_TEXT as i32);
            let row = index / columns;
            let count = (total - row * columns).min(columns);
            let row_offset = (width - row_width(count)) / 2;
            let group_offset = if single_row {
                group_gap
                    * GROUP_STARTS
                        .iter()
                        .filter(|&&start| id >= start as i32)
                        .count() as i32
            } else {
                0
            };
            let left = pad_x
                + index % columns * (button_width + gap)
                + if single_row { group_offset } else { row_offset };
            let top = pad_y + row * (button_size + gap);
            RECT {
                left,
                top,
                right: left + button_width,
                bottom: top + button_size,
            }
        })
        .collect();
    Layout {
        window: RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        },
        buttons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolbar_fits_dpi_matrix_and_negative_coordinates() {
        for dpi in [96, 120, 144, 168, 192] {
            for monitor_width in [1024, 3840] {
                let monitor = RECT {
                    left: -monitor_width,
                    top: -200,
                    right: 0,
                    bottom: 880,
                };
                for selection in [
                    NormRect::from_points(-2, 877, 0, 880),
                    NormRect::from_points(-900, -190, 10, -180),
                ] {
                    let shown = layout(selection, monitor, dpi, true);
                    let hidden = layout(selection, monitor, dpi, false);
                    assert!(
                        hidden.window.right - hidden.window.left
                            <= shown.window.right - shown.window.left
                    );
                    assert_eq!(hidden.buttons[COPY_TEXT], RECT::default());
                    assert_eq!(hidden.buttons[CANCEL].top, hidden.buttons[FINISH].top);
                    let l = shown;
                    assert_eq!(l.buttons.len(), LABELS.len());
                    assert_eq!(CANCEL + 1, FINISH);
                    assert_eq!(l.buttons[CANCEL].top, l.buttons[FINISH].top);
                    assert!(l.buttons[CANCEL].right <= l.buttons[FINISH].left);
                    assert!(l.window.left >= monitor.left && l.window.right <= monitor.right);
                    assert!(l.window.top >= monitor.top && l.window.bottom <= monitor.bottom);
                    if selection.bottom == monitor.bottom {
                        assert!(l.window.bottom < selection.top);
                    }
                    for button in &l.buttons {
                        assert!(button.left >= 0 && button.top >= 0);
                        assert!(button.right <= l.window.right - l.window.left);
                        assert!(button.bottom <= l.window.bottom - l.window.top);
                    }
                }
            }
        }
    }
}
