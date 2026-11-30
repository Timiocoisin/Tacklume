use tacklume_capture::coordinate::NormRect;
use windows::Win32::Foundation::RECT;

pub const LABELS: [&str; 16] = [
    "矩形",
    "椭圆",
    "直线",
    "箭头",
    "画笔",
    "荧光笔",
    "文字",
    "马赛克",
    "遮挡",
    "撤销",
    "重做",
    "贴图",
    "复制",
    "另存为 PNG",
    "取消",
    "完成",
];

#[derive(Debug, Default)]
pub struct Layout {
    pub window: RECT,
    pub buttons: Vec<RECT>,
}

pub fn scale(dip: i32, dpi: u32) -> i32 {
    (dip * dpi as i32 + 48) / 96
}

pub fn layout(selection: NormRect, monitor: RECT, dpi: u32) -> Layout {
    let pad = scale(5, dpi);
    let gap = scale(2, dpi);
    let button_width = scale(30, dpi);
    let button_height = scale(30, dpi);
    let available = monitor.right - monitor.left;
    let columns =
        ((available - 2 * pad + gap) / (button_width + gap)).clamp(1, LABELS.len() as i32);
    let rows = (LABELS.len() as i32 + columns - 1) / columns;
    let width = 2 * pad + columns * (button_width + gap) - gap;
    let height = 2 * pad + rows * (button_height + gap) - gap;
    let x =
        (selection.right - width).clamp(monitor.left, (monitor.right - width).max(monitor.left));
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
        .map(|index| {
            let left = pad + index % columns * (button_width + gap);
            let top = pad + index / columns * (button_height + gap);
            RECT {
                left,
                top,
                right: left + button_width,
                bottom: top + button_height,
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
                    let l = layout(selection, monitor, dpi);
                    assert_eq!(l.buttons.len(), LABELS.len());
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
