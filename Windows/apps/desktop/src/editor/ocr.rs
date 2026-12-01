use std::sync::mpsc::{self, Receiver};

use tacklume_output::image::OwnedImage;
use windows::{
    Globalization::Language,
    Graphics::Imaging::{BitmapAlphaMode, BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
    Win32::{
        Foundation::{HWND, LPARAM, POINT, WPARAM},
        System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED},
        UI::WindowsAndMessaging::{PostMessageW, WM_APP},
    },
};

pub(super) const READY: u32 = WM_APP + 54;

pub(super) struct Request {
    anchor: POINT,
    result: Receiver<Result<String, String>>,
}

impl Request {
    pub(super) fn start(
        owner: HWND,
        anchor: POINT,
        image: OwnedImage,
        language: String,
    ) -> Result<Self, String> {
        let (sender, result) = mpsc::channel();
        let target = owner.0 as usize;
        std::thread::Builder::new()
            .name("tacklume-ocr".into())
            .spawn(move || {
                if sender.send(recognize(&image, &language)).is_ok() {
                    let owner = HWND(target as *mut _);
                    let _ = unsafe { PostMessageW(Some(owner), READY, WPARAM(0), LPARAM(0)) };
                }
            })
            .map_err(|e| format!("无法启动文字识别：{e}"))?;
        Ok(Self { anchor, result })
    }

    pub(super) fn take_ready(&self) -> Option<(POINT, Result<String, String>)> {
        self.result.try_recv().ok().map(|text| (self.anchor, text))
    }
}

const NO_LANGUAGE: &str =
    "没有可用的 OCR 语言。请在 Windows「语言和区域」的语言选项中安装对应的光学字符识别组件。";

pub(crate) fn available_languages() -> Result<Vec<(String, String)>, String> {
    std::thread::spawn(|| {
        unsafe { RoInitialize(RO_INIT_MULTITHREADED) }?;
        let _runtime = Runtime;
        let languages = OcrEngine::AvailableRecognizerLanguages()?;
        let mut items = Vec::new();
        for index in 0..languages.Size()? {
            let language = languages.GetAt(index)?;
            items.push((
                language.LanguageTag()?.to_string_lossy(),
                language.DisplayName()?.to_string_lossy(),
            ));
        }
        Ok::<_, windows::core::Error>(items)
    })
    .join()
    .map_err(|_| "无法读取 Windows OCR 语言。".to_string())?
    .map_err(|e| format!("无法读取 Windows OCR 语言：{e}"))
}

struct Runtime;

impl Drop for Runtime {
    fn drop(&mut self) {
        unsafe { RoUninitialize() };
    }
}

fn recognize(image: &OwnedImage, language: &str) -> Result<String, String> {
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }
        .map_err(|e| format!("无法初始化 Windows OCR：{e}"))?;
    let _runtime = Runtime;
    let max =
        OcrEngine::MaxImageDimension().map_err(|e| format!("当前系统无法调用 Windows OCR：{e}"))?;
    let engine = if language.is_empty() {
        OcrEngine::TryCreateFromUserProfileLanguages()
            .or_else(|_| {
                let languages = OcrEngine::AvailableRecognizerLanguages()?;
                OcrEngine::TryCreateFromLanguage(&languages.GetAt(0)?)
            })
            .map_err(|_| NO_LANGUAGE.to_string())?
    } else {
        let tag = windows::core::HSTRING::from(language);
        Language::CreateLanguage(&tag)
            .and_then(|language| OcrEngine::TryCreateFromLanguage(&language))
            .map_err(|_| {
                format!("无法使用 OCR 语言 {language}。请安装对应语言组件或选择「跟随系统」。")
            })?
    };

    let (width, height, pixels) = fit_image(image, max);
    let text = recognize_pixels(engine, width, height, &pixels)
        .map_err(|e| format!("Windows OCR 识别失败：{e}"))?;
    if text.trim().is_empty() {
        return Err("所选区域内未识别到文字。".into());
    }
    Ok(text)
}

fn fit_image(image: &OwnedImage, max: u32) -> (u32, u32, std::borrow::Cow<'_, [u8]>) {
    let longest = image.width.max(image.height);
    if longest <= max {
        return (image.width, image.height, (&image.pixel_buffer[..]).into());
    }

    let width = (image.width * max / longest).max(1);
    let height = (image.height * max / longest).max(1);
    let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let source_y = ((2 * y + 1) * image.height / (2 * height)) as usize;
        for x in 0..width {
            let source_x = ((2 * x + 1) * image.width / (2 * width)) as usize;
            let offset = source_y * image.stride as usize + source_x * 4;
            pixels.extend_from_slice(&image.pixel_buffer[offset..offset + 4]);
        }
    }
    (width, height, pixels.into())
}

fn recognize_pixels(
    engine: OcrEngine,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> windows::core::Result<String> {
    let writer = DataWriter::new()?;
    writer.WriteBytes(pixels)?;
    let buffer = writer.DetachBuffer()?;
    let bitmap = SoftwareBitmap::CreateCopyWithAlphaFromBuffer(
        &buffer,
        BitmapPixelFormat::Bgra8,
        width as i32,
        height as i32,
        BitmapAlphaMode::Ignore,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.get()?;
    let lines = result.Lines()?;
    let mut text = String::new();
    for index in 0..lines.Size()? {
        if index != 0 {
            text.push_str("\r\n");
        }
        text.push_str(&lines.GetAt(index)?.Text()?.to_string_lossy());
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tacklume_output::image::SourceType;

    #[test]
    #[ignore = "requires a Windows OCR language pack capable of recognizing Latin text"]
    fn recognizes_two_lines_in_unpacked_process() {
        use windows::Win32::Foundation::RECT;
        use windows::{
            core::w,
            Win32::Graphics::Gdi::{DrawTextW, GdiFlush, SetBkMode, DT_LEFT, TRANSPARENT},
        };

        const WIDTH: i32 = 640;
        const HEIGHT: i32 = 160;
        let mut image = unsafe {
            let surface =
                crate::editor::soft_layer::Surface::new(Default::default(), WIDTH, HEIGHT)
                    .expect("test image surface");
            let pixels = surface.pixels.cast::<u8>();
            let byte_count = (WIDTH * HEIGHT * 4) as usize;
            pixels.write_bytes(255, byte_count);
            SetBkMode(surface.dc, TRANSPARENT);
            for (top, line) in [
                (24, w!("TACKLUME SCREENSHOT")),
                (72, w!("COPY TEXT LOCALLY")),
            ] {
                let mut line = line.as_wide().to_vec();
                let mut rect = RECT {
                    left: 24,
                    top,
                    right: WIDTH,
                    bottom: HEIGHT,
                };
                assert!(DrawTextW(surface.dc, &mut line, &mut rect, DT_LEFT) > 0);
            }
            let _ = GdiFlush();
            OwnedImage::from_bgra(
                WIDTH as u32,
                HEIGHT as u32,
                std::slice::from_raw_parts(pixels, byte_count).to_vec(),
                SourceType::Synthetic,
            )
            .unwrap()
        };
        let text = recognize(&image, "").expect("local OCR");
        let languages = available_languages().expect("installed OCR languages");
        assert!(!languages.is_empty());
        assert!(
            languages.iter().any(|(tag, _)| recognize(&image, tag)
                .is_ok_and(|text| text.contains("TACKLUME SCREENSHOT"))),
            "an installed OCR language should recognize the fixture when explicitly selected"
        );
        assert!(recognize(&image, "invalid-ocr-tag").is_err());
        assert!(
            text.contains("TACKLUME SCREENSHOT\r\nCOPY TEXT LOCALLY"),
            "{text:?}"
        );
        image.pixel_buffer.fill(255);
        assert_eq!(
            recognize(&image, "").unwrap_err(),
            "所选区域内未识别到文字。"
        );
    }
}
