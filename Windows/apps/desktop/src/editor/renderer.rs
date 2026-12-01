use tacklume_annotations::composite::{apply_eraser, composite_preview_object};
use tacklume_annotations::doc::{
    AnnotationDocument, AnnotationObject, AnnotationType, ArrowHead, GeometryDash, GeometryOptions,
    GeometryPaint, HighlighterShape,
};
use tacklume_output::encode::ComGuard;
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::{Matrix3x2, Vector2};

unsafe fn geometry_stroke_styles(
    factory: &ID2D1Factory,
) -> windows::core::Result<Vec<ID2D1StrokeStyle>> {
    [
        D2D1_DASH_STYLE_SOLID,
        D2D1_DASH_STYLE_DASH,
        D2D1_DASH_STYLE_DOT,
        D2D1_DASH_STYLE_DASH_DOT,
        D2D1_DASH_STYLE_DASH_DOT_DOT,
    ]
    .into_iter()
    .map(|dash_style| {
        factory.CreateStrokeStyle(
            &D2D1_STROKE_STYLE_PROPERTIES {
                startCap: D2D1_CAP_STYLE_ROUND,
                endCap: D2D1_CAP_STYLE_ROUND,
                dashCap: D2D1_CAP_STYLE_ROUND,
                lineJoin: D2D1_LINE_JOIN_ROUND,
                dashStyle: dash_style,
                miterLimit: 2.0,
                ..Default::default()
            },
            None,
        )
    })
    .collect::<windows::core::Result<Vec<_>>>()
}

pub(super) struct StrokeSamples {
    target: ID2D1DCRenderTarget,
    styles: Vec<ID2D1StrokeStyle>,
    _factory: ID2D1Factory,
}
impl StrokeSamples {
    pub unsafe fn new() -> windows::core::Result<Self> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        })?;
        let styles = geometry_stroke_styles(&factory)?;
        Ok(Self {
            target,
            styles,
            _factory: factory,
        })
    }
    pub unsafe fn paint(
        &self,
        dc: windows::Win32::Graphics::Gdi::HDC,
        rect: windows::Win32::Foundation::RECT,
        background: u32,
        ink: u32,
        index: usize,
        width: f32,
        dpi: u32,
    ) -> windows::core::Result<()> {
        self.target.BindDC(dc, &rect)?;
        let color = |bgr: u32| D2D1_COLOR_F {
            r: (bgr & 255) as f32 / 255.0,
            g: ((bgr >> 8) & 255) as f32 / 255.0,
            b: ((bgr >> 16) & 255) as f32 / 255.0,
            a: 1.0,
        };
        let brush = self.target.CreateSolidColorBrush(&color(ink), None)?;
        let y = (rect.bottom - rect.top) as f32 * 0.5;
        self.target.BeginDraw();
        self.target.Clear(Some(&color(background)));
        self.target
            .SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        self.target.DrawLine(
            point(4.0, y),
            point((rect.right - rect.left - 4) as f32, y),
            &brush,
            width * dpi as f32 / 96.0,
            &self.styles[index],
        );
        self.target.EndDraw(None, None)
    }
}

pub(super) struct PanelText {
    target: ID2D1DCRenderTarget,
    chinese: IDWriteTextFormat,
    latin: IDWriteTextFormat,
    dpi: f32,
}

impl PanelText {
    pub unsafe fn new(dpi: u32) -> windows::core::Result<Self> {
        let factory: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dpi = dpi as f32;
        let target = factory.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let text: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        let format = |family: PCWSTR, size| {
            let format = text.CreateTextFormat(
                family,
                None,
                DWRITE_FONT_WEIGHT_NORMAL,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("zh-CN"),
            )?;
            format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
            format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            Ok::<_, windows::core::Error>(format)
        };
        Ok(Self {
            target,
            chinese: format(w!("SimSun"), 13.0)?,
            latin: format(w!("Times New Roman"), 13.0)?,
            dpi,
        })
    }

    pub unsafe fn paint(
        &self,
        dc: windows::Win32::Graphics::Gdi::HDC,
        face: windows::Win32::Foundation::RECT,
        labels: &[(
            windows::Win32::Foundation::RECT,
            String,
            u32,
            windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
        )],
    ) -> windows::core::Result<()> {
        use windows::Win32::Graphics::Gdi::DT_CENTER;
        self.target.BindDC(dc, &face)?;
        let brush = self
            .target
            .CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
        let to_dip = |px: i32| px as f32 * 96.0 / self.dpi;
        self.target.BeginDraw();
        for (rect, text, color, alignment) in labels {
            let chinese = text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c));
            let format = if chinese { &self.chinese } else { &self.latin };
            let alignment = if (*alignment & DT_CENTER) == DT_CENTER {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            };
            let _ = format.SetTextAlignment(alignment);
            brush.SetColor(&D2D1_COLOR_F {
                r: (color & 255) as f32 / 255.0,
                g: ((color >> 8) & 255) as f32 / 255.0,
                b: ((color >> 16) & 255) as f32 / 255.0,
                a: 1.0,
            });
            self.target.DrawText(
                &text.encode_utf16().collect::<Vec<_>>(),
                format,
                &D2D_RECT_F {
                    left: to_dip(rect.left - face.left),
                    top: to_dip(rect.top - face.top),
                    right: to_dip(rect.right - face.left),
                    bottom: to_dip(rect.bottom - face.top),
                },
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        }
        self.target.EndDraw(None, None)
    }
}

pub(crate) struct SettingsLabel {
    pub bounds: windows::Win32::Foundation::RECT,
    pub clip: Option<windows::Win32::Foundation::RECT>,
    pub text: String,
    pub ink: u32,
    pub alignment: windows::Win32::Graphics::Gdi::DRAW_TEXT_FORMAT,
    pub size: u32,
    pub weight: i32,
}

pub(crate) struct SettingsText {
    target: ID2D1DCRenderTarget,
    factory: IDWriteFactory,
    formats: std::collections::HashMap<(u32, i32), IDWriteTextFormat>,
    dpi: f32,
}

impl SettingsText {
    pub(crate) unsafe fn new(dpi: u32) -> windows::core::Result<Self> {
        let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
        let dpi = dpi as f32;
        let target = d2d.CreateDCRenderTarget(&D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: dpi,
            dpiY: dpi,
            ..Default::default()
        })?;
        target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        let factory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
        Ok(Self {
            target,
            factory,
            formats: Default::default(),
            dpi,
        })
    }

    pub(crate) unsafe fn paint(
        &mut self,
        dc: windows::Win32::Graphics::Gdi::HDC,
        face: windows::Win32::Foundation::RECT,
        labels: &[SettingsLabel],
    ) -> windows::core::Result<()> {
        use windows::Win32::Graphics::Gdi::{GdiFlush, DT_CENTER, DT_RIGHT};
        for label in labels {
            if let std::collections::hash_map::Entry::Vacant(entry) =
                self.formats.entry((label.size, label.weight))
            {
                let format = self.factory.CreateTextFormat(
                    w!("Microsoft YaHei UI"),
                    None,
                    DWRITE_FONT_WEIGHT(label.weight),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    label.size as f32,
                    w!("zh-CN"),
                )?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let ellipsis = self.factory.CreateEllipsisTrimmingSign(&format)?;
                format.SetTrimming(
                    &DWRITE_TRIMMING {
                        granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                        ..Default::default()
                    },
                    &ellipsis,
                )?;
                entry.insert(format);
            }
        }
        let _ = GdiFlush();
        self.target.BindDC(dc, &face)?;
        let brush = self
            .target
            .CreateSolidColorBrush(&D2D1_COLOR_F::default(), None)?;
        let rect = |bounds: windows::Win32::Foundation::RECT| {
            let dip = |px: i32| px as f32 * 96.0 / self.dpi;
            D2D_RECT_F {
                left: dip(bounds.left - face.left),
                top: dip(bounds.top - face.top),
                right: dip(bounds.right - face.left),
                bottom: dip(bounds.bottom - face.top),
            }
        };
        self.target.BeginDraw();
        for label in labels {
            let format = &self.formats[&(label.size, label.weight)];
            let _ = format.SetTextAlignment(if (label.alignment & DT_CENTER) == DT_CENTER {
                DWRITE_TEXT_ALIGNMENT_CENTER
            } else if (label.alignment & DT_RIGHT) == DT_RIGHT {
                DWRITE_TEXT_ALIGNMENT_TRAILING
            } else {
                DWRITE_TEXT_ALIGNMENT_LEADING
            });
            brush.SetColor(&D2D1_COLOR_F {
                r: (label.ink & 255) as f32 / 255.0,
                g: ((label.ink >> 8) & 255) as f32 / 255.0,
                b: ((label.ink >> 16) & 255) as f32 / 255.0,
                a: 1.0,
            });
            if let Some(clip) = label.clip {
                self.target
                    .PushAxisAlignedClip(&rect(clip), D2D1_ANTIALIAS_MODE_ALIASED);
            }
            let text: Vec<u16> = label.text.encode_utf16().collect();
            self.target.DrawText(
                &text,
                format,
                &rect(label.bounds),
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
            if label.clip.is_some() {
                self.target.PopAxisAlignedClip();
            }
        }
        self.target.EndDraw(None, None)
    }
}

pub struct AnnotationRenderer {
    d2d: ID2D1Factory,
    text: IDWriteFactory,
    wic: IWICImagingFactory,
    stroke: ID2D1StrokeStyle,
    geometry_strokes: Vec<ID2D1StrokeStyle>,
    _apartment: ComGuard,
}

impl AnnotationRenderer {
    pub fn new() -> Result<Self, String> {
        let apartment = ComGuard::new()?;
        win("initialize annotation renderer", || unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let text = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            let wic = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let stroke = d2d.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 2.0,
                    ..Default::default()
                },
                None,
            )?;
            let geometry_strokes = geometry_stroke_styles(&d2d)?;
            Ok(Self {
                d2d,
                text,
                wic,
                stroke,
                geometry_strokes,
                _apartment: apartment,
            })
        })
    }

    unsafe fn text_layout(
        &self,
        style: &tacklume_annotations::doc::TextProps,
    ) -> windows::core::Result<IDWriteTextLayout> {
        let family = crate::platform::tray::to_wide(&style.font_family);
        let format = self.text.CreateTextFormat(
            PCWSTR(family.as_ptr()),
            None,
            DWRITE_FONT_WEIGHT(style.font_weight as i32),
            if style.italic {
                DWRITE_FONT_STYLE_ITALIC
            } else {
                DWRITE_FONT_STYLE_NORMAL
            },
            DWRITE_FONT_STRETCH_NORMAL,
            style.font_size,
            w!("zh-CN"),
        )?;
        let g = &style.text_bounds;
        let utf16: Vec<_> = style.text.encode_utf16().collect();
        self.text.CreateTextLayout(
            &utf16,
            &format,
            (g.x1 - g.x0).max(1.0),
            (g.y1 - g.y0).max(1.0),
        )
    }

    pub fn text_extent(&self, style: &tacklume_annotations::doc::TextProps) -> Option<(f32, f32)> {
        unsafe {
            let layout = self.text_layout(style).ok()?;
            let mut metrics = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut metrics).ok()?;
            Some((
                metrics
                    .widthIncludingTrailingWhitespace
                    .min(metrics.layoutWidth),
                metrics.height.min(metrics.layoutHeight),
            ))
        }
    }

    pub fn compose(&self, doc: &AnnotationDocument, pixels: &mut Vec<u8>) -> Result<(), String> {
        pixels.clone_from(&doc.original_image);
        let mut ordered: Vec<_> = doc.annotations.iter().collect();
        ordered.sort_by_key(|object| object.z_order);
        let mut start = 0;
        for (i, object) in ordered.iter().enumerate() {
            if matches!(
                object.annotation_type,
                AnnotationType::Mosaic | AnnotationType::Eraser
            ) || object.highlighter_multiply
            {
                self.rasterize(
                    pixels,
                    doc.image_width,
                    doc.image_height,
                    point(0.0, 0.0),
                    &ordered[start..i],
                )?;
                if object.annotation_type == AnnotationType::Eraser {
                    apply_eraser(
                        pixels,
                        &doc.original_image,
                        doc.image_width,
                        doc.image_height,
                        object,
                    );
                } else {
                    self.draft(pixels, doc.image_width, doc.image_height, object)?;
                }
                start = i + 1;
            }
        }
        self.rasterize(
            pixels,
            doc.image_width,
            doc.image_height,
            point(0.0, 0.0),
            &ordered[start..],
        )
    }

    pub fn draft(
        &self,
        pixels: &mut [u8],
        width: u32,
        height: u32,
        object: &AnnotationObject,
    ) -> Result<(), String> {
        if object.annotation_type == AnnotationType::Mosaic {
            composite_preview_object(pixels, width, height, object);
            return Ok(());
        }
        // The committed buffer is cached. Rasterize only the part touched by the draft.
        let (mut left, mut top, mut right, mut bottom) = object.geometry.normalized();
        for &(x, y) in &object.points {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        if let Some((x, y)) = object.serial.and_then(|mark| mark.tip) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
        let margin = (object.stroke_width * 4.0).max(18.0);
        let x0 = (left - margin).floor().max(0.0) as usize;
        let y0 = (top - margin).floor().max(0.0) as usize;
        let x1 = ((right + margin).ceil() as usize).min(width as usize);
        let y1 = ((bottom + margin).ceil() as usize).min(height as usize);
        if x0 >= x1 || y0 >= y1 {
            return Ok(());
        }
        let mut patch = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
        for y in y0..y1 {
            let start = (y * width as usize + x0) * 4;
            patch.extend_from_slice(&pixels[start..start + (x1 - x0) * 4]);
        }
        let patch_width = (x1 - x0) as u32;
        let patch_height = (y1 - y0) as u32;
        let offset = point(x0 as f32, y0 as f32);
        if object.highlighter_multiply {
            let mut mask = [0, 0, 0, 255].repeat(patch.len() / 4);
            let mut marker = object.clone();
            marker.stroke_color = [255; 4];
            marker.opacity = 1.0;
            self.rasterize(&mut mask, patch_width, patch_height, offset, &[&marker])?;
            let alpha = object.opacity * f32::from(object.stroke_color[3]) / 255.0;
            for (pixel, coverage) in patch.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                let strength = f32::from(coverage[0]) / 255.0 * alpha;
                for (channel, &ink) in pixel[..3].iter_mut().zip(&object.stroke_color[..3]) {
                    *channel = (f32::from(*channel)
                        * (1.0 - strength * (1.0 - f32::from(ink) / 255.0)))
                        .round() as u8;
                }
            }
        } else {
            self.rasterize(&mut patch, patch_width, patch_height, offset, &[object])?;
        }
        for (row, source) in patch.chunks_exact((x1 - x0) * 4).enumerate() {
            let start = ((y0 + row) * width as usize + x0) * 4;
            pixels[start..start + source.len()].copy_from_slice(source);
        }
        Ok(())
    }

    fn rasterize(
        &self,
        pixels: &mut [u8],
        width: u32,
        height: u32,
        offset: Vector2,
        objects: &[&AnnotationObject],
    ) -> Result<(), String> {
        if objects.is_empty() {
            return Ok(());
        }
        win("compose annotations at original resolution", || unsafe {
            let bitmap = self.wic.CreateBitmap(
                width,
                height,
                &GUID_WICPixelFormat32bppPBGRA,
                WICBitmapCacheOnLoad,
            )?;
            let stride = width as usize * 4;
            {
                let bounds = WICRect {
                    X: 0,
                    Y: 0,
                    Width: width as i32,
                    Height: height as i32,
                };
                let lock = bitmap.Lock(&bounds, WICBitmapLockWrite.0 as u32)?;
                let pitch = lock.GetStride()? as usize;
                let mut len = 0;
                let mut data = std::ptr::null_mut();
                lock.GetDataPointer(&mut len, &mut data)?;
                if data.is_null()
                    || pitch < stride
                    || (height as usize - 1) * pitch + stride > len as usize
                {
                    return Err(windows::core::Error::from_hresult(
                        windows::Win32::Foundation::E_FAIL,
                    ));
                }
                let mapped = std::slice::from_raw_parts_mut(data, len as usize);
                for (row, source) in pixels.chunks_exact(stride).enumerate() {
                    let dest = &mut mapped[row * pitch..row * pitch + stride];
                    dest.copy_from_slice(source);
                    convert_alpha(dest, true);
                }
            }

            let target = self.d2d.CreateWicBitmapRenderTarget(
                &bitmap,
                &D2D1_RENDER_TARGET_PROPERTIES {
                    r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE,
                    pixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    dpiX: 96.0,
                    dpiY: 96.0,
                    ..Default::default()
                },
            )?;
            target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            target.BeginDraw();
            let drawing = objects
                .iter()
                .try_for_each(|object| self.draw(&target, object, offset));
            let ended = target.EndDraw(None, None);
            drawing?;
            ended?;
            drop(target);
            bitmap.CopyPixels(std::ptr::null(), stride as u32, pixels)?;
            convert_alpha(pixels, false);
            Ok(())
        })
    }
    fn stroke_style(&self, dash: GeometryDash) -> &ID2D1StrokeStyle {
        &self.geometry_strokes[match dash {
            GeometryDash::Solid => 0,
            GeometryDash::Dash => 1,
            GeometryDash::Dot => 2,
            GeometryDash::DashDot => 3,
            GeometryDash::DashDotDot => 4,
        }]
    }

    unsafe fn geometry(
        &self,
        target: &ID2D1RenderTarget,
        object: &AnnotationObject,
        style: GeometryOptions,
        offset: Vector2,
    ) -> windows::core::Result<()> {
        let (l, t, r, b) = object.geometry.normalized();
        let (width, height) = (r - l, b - t);
        if width < 1.0 || height < 1.0 {
            return Ok(());
        }
        let center = point((l + r) * 0.5, (t + b) * 0.5);
        let stroke_width = object.stroke_width.clamp(1.0, 100.0).min(width.min(height));
        let stroke = style.paint != GeometryPaint::Fill;
        let fill = style.paint != GeometryPaint::Stroke;
        let inset = if stroke { stroke_width * 0.5 } else { 0.0 };
        let (rx, ry) = (
            (width * 0.5 - inset).max(0.5),
            (height * 0.5 - inset).max(0.5),
        );
        let brush = |[b, g, r, a]: [u8; 4]| {
            target.CreateSolidColorBrush(
                &D2D1_COLOR_F {
                    r: r as f32 / 255.0,
                    g: g as f32 / 255.0,
                    b: b as f32 / 255.0,
                    a: a as f32 / 255.0 * style.opacity.clamp(0.0, 1.0),
                },
                None,
            )
        };
        let stroke_brush = brush(object.stroke_color)?;
        let fill_brush = brush(style.fill_color)?;
        let dash = self.stroke_style(style.dash);
        let mut previous = Matrix3x2::identity();
        target.GetTransform(&mut previous);
        let mut transform = Matrix3x2::rotation_around(style.rotation, center);
        transform.M31 -= offset.X;
        transform.M32 -= offset.Y;
        target.SetTransform(&transform);
        let result = (|| {
            if object.annotation_type == AnnotationType::Rect {
                let radius = (style.corner_radius - inset).clamp(0.0, rx.min(ry));
                let rect = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: center.X - rx,
                        top: center.Y - ry,
                        right: center.X + rx,
                        bottom: center.Y + ry,
                    },
                    radiusX: radius,
                    radiusY: radius,
                };
                if fill {
                    target.FillRoundedRectangle(&rect, &fill_brush);
                }
                if stroke {
                    target.DrawRoundedRectangle(&rect, &stroke_brush, stroke_width, dash);
                }
            } else if style.sweep_angle >= 359.99 && style.inner_ratio <= 0.0 {
                let ellipse = D2D1_ELLIPSE {
                    point: center,
                    radiusX: rx,
                    radiusY: ry,
                };
                if fill {
                    target.FillEllipse(&ellipse, &fill_brush);
                }
                if stroke {
                    target.DrawEllipse(&ellipse, &stroke_brush, stroke_width, dash);
                }
            } else {
                let path = self.ellipse_path(center, rx, ry, style)?;
                if fill {
                    target.FillGeometry(&path, &fill_brush, None::<&ID2D1Brush>);
                }
                if stroke {
                    target.DrawGeometry(&path, &stroke_brush, stroke_width, dash);
                }
            }
            Ok(())
        })();
        target.SetTransform(&previous);
        result
    }

    unsafe fn ellipse_path(
        &self,
        center: Vector2,
        rx: f32,
        ry: f32,
        style: GeometryOptions,
    ) -> windows::core::Result<ID2D1PathGeometry> {
        let path = self.d2d.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.SetFillMode(D2D1_FILL_MODE_ALTERNATE);
        let at = |angle: f32, ratio: f32| {
            let (y, x) = angle.to_radians().sin_cos();
            point(center.X + rx * ratio * x, center.Y + ry * ratio * y)
        };
        let arc = |start: f32, sweep: f32, ratio: f32| {
            let parts = (sweep.abs() / 180.0).ceil() as usize;
            for index in 1..=parts {
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: at(start + sweep * index as f32 / parts as f32, ratio),
                    size: D2D_SIZE_F {
                        width: rx * ratio,
                        height: ry * ratio,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: if sweep >= 0.0 {
                        D2D1_SWEEP_DIRECTION_CLOCKWISE
                    } else {
                        D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE
                    },
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
            }
        };
        let start = style.start_angle;
        let sweep = style.sweep_angle.clamp(1.0, 360.0);
        let inner = style.inner_ratio.clamp(0.0, 0.95);
        sink.BeginFigure(at(start, 1.0), D2D1_FIGURE_BEGIN_FILLED);
        arc(start, sweep, 1.0);
        if sweep >= 359.99 {
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            if inner > 0.0 {
                sink.BeginFigure(at(start, inner), D2D1_FIGURE_BEGIN_FILLED);
                arc(start, -360.0, inner);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        } else {
            if inner > 0.0 {
                sink.AddLine(at(start + sweep, inner));
                arc(start + sweep, -sweep, inner);
            } else {
                sink.AddLine(center);
            }
            sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        }
        sink.Close()?;
        Ok(path)
    }

    unsafe fn draw(
        &self,
        target: &ID2D1RenderTarget,
        object: &AnnotationObject,
        offset: Vector2,
    ) -> windows::core::Result<()> {
        use AnnotationType::*;
        if let Some(style) = object.geometry_options {
            return self.geometry(target, object, style, offset);
        }
        let pt = |x, y| point(x - offset.X, y - offset.Y);
        let (l, t, r, b) = object.geometry.normalized();
        let width = object.stroke_width.max(1.0);
        let [blue, green, red, alpha] = match object.annotation_type {
            Text => match &object.text {
                Some(style) => style.text_color,
                None => return Ok(()),
            },
            SolidBlock => object.fill_color,
            _ => object.stroke_color,
        };
        let alpha = match object.annotation_type {
            SolidBlock => 1.0,
            _ => (alpha as f32 / 255.0) * object.opacity,
        };
        let brush = target.CreateSolidColorBrush(
            &D2D1_COLOR_F {
                r: red as f32 / 255.0,
                g: green as f32 / 255.0,
                b: blue as f32 / 255.0,
                a: alpha.clamp(0.0, 1.0),
            },
            None,
        )?;
        let bounds = |a: Vector2, z: Vector2| D2D_RECT_F {
            left: a.X,
            top: a.Y,
            right: z.X,
            bottom: z.Y,
        };
        match object.annotation_type {
            Serial => {
                let Some(mark) = object.serial else {
                    return Ok(());
                };
                let center = pt((l + r) * 0.5, (t + b) * 0.5);
                let radius = (r - l) * 0.5;
                if let Some((x, y)) = mark.tip {
                    let tip = pt(x, y);
                    let (dx, dy) = (tip.X - center.X, tip.Y - center.Y);
                    let length = dx.hypot(dy);
                    if length > radius + 3.0 {
                        let (ux, uy) = (dx / length, dy / length);
                        let head = (radius * 0.55).clamp(5.0, 14.0).min(length - radius);
                        let stroke = (radius * 0.16).clamp(1.5, 4.0);
                        target.DrawLine(center, tip, &brush, stroke, &self.stroke);
                        for side in [-1.0, 1.0] {
                            let joint = point(
                                tip.X - head * ux - head * 0.45 * uy * side,
                                tip.Y - head * uy + head * 0.45 * ux * side,
                            );
                            target.DrawLine(joint, tip, &brush, stroke, &self.stroke);
                        }
                    }
                }
                let circle = D2D1_ELLIPSE {
                    point: center,
                    radiusX: radius,
                    radiusY: radius,
                };
                let filled = mark.shape != GeometryPaint::Stroke;
                match mark.shape {
                    GeometryPaint::Stroke => {
                        target.DrawEllipse(&circle, &brush, (radius * 0.12).max(1.5), None)
                    }
                    GeometryPaint::Fill => target.FillEllipse(&circle, &brush),
                    GeometryPaint::StrokeAndFill => target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: bounds(pt(l, t), pt(r, b)),
                            radiusX: radius * 0.37,
                            radiusY: radius * 0.37,
                        },
                        &brush,
                    ),
                }
                let label = mark.number.to_string();
                let size = (radius * 1.22).min(radius * 3.05 / label.len() as f32);
                let format = self.text.CreateTextFormat(
                    w!("Segoe UI"),
                    None,
                    DWRITE_FONT_WEIGHT_BOLD,
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    size,
                    w!("en-US"),
                )?;
                format.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
                format.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let ink = if filled {
                    let light =
                        0.2126 * (red as f32) + 0.7152 * (green as f32) + 0.0722 * (blue as f32);
                    let v = if light > 150.0 { 0.08 } else { 0.98 };
                    target.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: v,
                            g: v,
                            b: v,
                            a: alpha,
                        },
                        None,
                    )?
                } else {
                    brush.clone()
                };
                target.DrawText(
                    &label.encode_utf16().collect::<Vec<_>>(),
                    &format,
                    &bounds(pt(l, t), pt(r, b)),
                    &ink,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
            }
            Rect => {
                let width = width.round().min((r - l).min(b - t)).max(1.0);
                let half = width / 2.0;
                let a = pt(l.round() + half, t.round() + half);
                let z = pt(r.round() - half, b.round() - half);
                if object.filled {
                    let [fb, fg, fr, fa] = object.fill_color;
                    let fill = target.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: fr as f32 / 255.0,
                            g: fg as f32 / 255.0,
                            b: fb as f32 / 255.0,
                            a: (fa as f32 / 255.0).clamp(0.05, 1.0) * object.opacity,
                        },
                        None,
                    )?;
                    target.FillRectangle(&bounds(a, z), &fill);
                }
                target.DrawRectangle(&bounds(a, z), &brush, width, None::<&ID2D1StrokeStyle>);
            }
            Ellipse => {
                let ellipse = D2D1_ELLIPSE {
                    point: pt((l + r) * 0.5, (t + b) * 0.5),
                    radiusX: ((r - l - width) * 0.5).max(0.5),
                    radiusY: ((b - t - width) * 0.5).max(0.5),
                };
                if object.filled {
                    let [fb, fg, fr, fa] = object.fill_color;
                    let fill = target.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: fr as f32 / 255.0,
                            g: fg as f32 / 255.0,
                            b: fb as f32 / 255.0,
                            a: (fa as f32 / 255.0).clamp(0.05, 1.0) * object.opacity,
                        },
                        None,
                    )?;
                    target.FillEllipse(&ellipse, &fill);
                }
                target.DrawEllipse(&ellipse, &brush, width, None::<&ID2D1StrokeStyle>);
            }
            Line | Arrow => {
                let g = &object.geometry;
                let mut start = pt(g.x0, g.y0);
                let mut end = pt(g.x1, g.y1);
                if object.annotation_type == Line {
                    let width = width.round();
                    let center = |coordinate: f32| {
                        coordinate.floor() + if width as i32 % 2 == 0 { 0.0 } else { 0.5 }
                    };
                    if g.y0 == g.y1 {
                        start.Y = center(start.Y);
                        end.Y = start.Y;
                    }
                    if g.x0 == g.x1 {
                        start.X = center(start.X);
                        end.X = start.X;
                    }
                    target.DrawLine(
                        start,
                        end,
                        &brush,
                        width,
                        self.stroke_style(object.stroke_dash),
                    );
                } else {
                    let dx = end.X - start.X;
                    let dy = end.Y - start.Y;
                    let length = dx.hypot(dy);
                    if length == 0.0 {
                        return Ok(());
                    }
                    let head = (width * 3.6).max(9.0).min(length * 0.45);
                    let (ux, uy) = (dx / length, dy / length);
                    let style = object.arrow_head;
                    let inset = style.shaft_inset() * head;
                    let shifted =
                        |p: Vector2, distance: f32| point(p.X + ux * distance, p.Y + uy * distance);
                    let shaft_start = shifted(start, if object.arrow_double { inset } else { 0.0 });
                    let shaft_end = shifted(end, -inset);
                    let shape = self.d2d.CreatePathGeometry()?;
                    let sink = shape.Open()?;
                    let tip = |tip: Vector2, sign: f32| {
                        let local = |(along, across): (f32, f32)| {
                            point(
                                tip.X + sign * head * (-along * ux - across * uy),
                                tip.Y + sign * head * (-along * uy + across * ux),
                            )
                        };
                        let mut points = style.profile().iter().copied().map(local);
                        sink.BeginFigure(
                            points.next().unwrap(),
                            if style.filled() {
                                D2D1_FIGURE_BEGIN_FILLED
                            } else {
                                D2D1_FIGURE_BEGIN_HOLLOW
                            },
                        );
                        for point in points {
                            sink.AddLine(point);
                        }
                        sink.EndFigure(if style == ArrowHead::Open {
                            D2D1_FIGURE_END_OPEN
                        } else {
                            D2D1_FIGURE_END_CLOSED
                        });
                    };
                    tip(end, 1.0);
                    if object.arrow_double {
                        tip(start, -1.0);
                    }
                    if object.stroke_dash == GeometryDash::Solid && !style.filled() {
                        sink.BeginFigure(shaft_start, D2D1_FIGURE_BEGIN_HOLLOW);
                        sink.AddLine(shaft_end);
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    } else {
                        target.DrawLine(
                            shaft_start,
                            shaft_end,
                            &brush,
                            width,
                            self.stroke_style(object.stroke_dash),
                        );
                    }
                    sink.Close()?;
                    if style.filled() {
                        target.FillGeometry(&shape, &brush, None);
                    } else {
                        target.DrawGeometry(&shape, &brush, width, &self.stroke);
                    }
                }
            }
            Highlighter if object.highlighter_shape == HighlighterShape::Rectangle => {
                target.FillRectangle(&bounds(pt(l, t), pt(r, b)), &brush);
            }
            Highlighter if object.highlighter_shape == HighlighterShape::Line => {
                let g = &object.geometry;
                target.DrawLine(pt(g.x0, g.y0), pt(g.x1, g.y1), &brush, width, &self.stroke);
            }
            Pen | Highlighter => {
                let mut points = object.points.iter().copied().map(|(x, y)| pt(x, y));
                let Some(first) = points.next() else {
                    return Ok(());
                };
                if object.points.len() == 1 {
                    target.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: first,
                            radiusX: width * 0.5,
                            radiusY: width * 0.5,
                        },
                        &brush,
                    );
                    return Ok(());
                }
                let shape = self.d2d.CreatePathGeometry()?;
                let sink = shape.Open()?;
                sink.BeginFigure(first, D2D1_FIGURE_BEGIN_HOLLOW);
                let mut previous = first;
                for current in points {
                    if !object.smooth_pen {
                        sink.AddLine(current);
                    } else if (current.X - previous.X).hypot(current.Y - previous.Y) >= 0.75 {
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: previous,
                            point2: point(
                                (current.X + previous.X) * 0.5,
                                (current.Y + previous.Y) * 0.5,
                            ),
                        });
                        previous = current;
                    }
                }
                if let Some(&(x, y)) = object.points.last().filter(|_| object.smooth_pen) {
                    sink.AddLine(pt(x, y));
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                // A single stroke applies the highlighter's alpha once, including at joins.
                target.DrawGeometry(&shape, &brush, width, self.stroke_style(object.stroke_dash));
            }
            Text => {
                let style = object.text.as_ref().unwrap();
                let layout = self.text_layout(style)?;
                let g = &style.text_bounds;
                let origin = pt(g.x0, g.y0);
                if let Some([b, g, r, a]) = style.background {
                    let mut metrics = DWRITE_TEXT_METRICS::default();
                    layout.GetMetrics(&mut metrics)?;
                    let background = target.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: f32::from(r) / 255.0,
                            g: f32::from(g) / 255.0,
                            b: f32::from(b) / 255.0,
                            a: f32::from(a) / 255.0,
                        },
                        None,
                    )?;
                    target.FillRoundedRectangle(
                        &D2D1_ROUNDED_RECT {
                            rect: D2D_RECT_F {
                                left: origin.X - 5.0,
                                top: origin.Y - 3.0,
                                right: origin.X + metrics.width + 5.0,
                                bottom: origin.Y + metrics.height.min(metrics.layoutHeight) + 3.0,
                            },
                            radiusX: 4.0,
                            radiusY: 4.0,
                        },
                        &background,
                    );
                }
                if style.outline {
                    let [b, g, r, alpha] = style.text_color;
                    let shade = if u32::from(r) * 2126 + u32::from(g) * 7152 + u32::from(b) * 722
                        > 1_450_000
                    {
                        0.08
                    } else {
                        1.0
                    };
                    let edge = target.CreateSolidColorBrush(
                        &D2D1_COLOR_F {
                            r: shade,
                            g: shade,
                            b: shade,
                            a: f32::from(alpha) / 255.0,
                        },
                        None,
                    )?;
                    let radius = (style.font_size * 0.065).clamp(1.0, 3.0);
                    for step in 0..8 {
                        let angle = step as f32 * std::f32::consts::FRAC_PI_4;
                        let (y, x) = angle.sin_cos();
                        target.DrawTextLayout(
                            point(origin.X + x * radius, origin.Y + y * radius),
                            &layout,
                            &edge,
                            D2D1_DRAW_TEXT_OPTIONS_CLIP,
                        );
                    }
                }
                target.DrawTextLayout(origin, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            SolidBlock => {
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                target.FillRectangle(
                    &bounds(pt(l.floor(), t.floor()), pt(r.ceil(), b.ceil())),
                    &brush,
                );
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            Mosaic | Eraser => unreachable!("mosaic must use the committed pixel buffer"),
        }
        Ok(())
    }
}

fn point(x: f32, y: f32) -> Vector2 {
    Vector2 { X: x, Y: y }
}

fn convert_alpha(pixels: &mut [u8], premultiply: bool) {
    for pixel in pixels.chunks_exact_mut(4) {
        let alpha = pixel[3] as u32;
        if alpha == 255 {
            continue;
        }
        for channel in &mut pixel[..3] {
            let value = *channel as u32;
            *channel = match (alpha, premultiply) {
                (0, _) => 0,
                (_, true) => ((value * alpha + 127) / 255) as u8,
                (_, false) => ((value * 255 + alpha / 2) / alpha).min(255) as u8,
            };
        }
    }
}

fn win<T>(stage: &str, call: impl FnOnce() -> windows::core::Result<T>) -> Result<T, String> {
    call().map_err(|error| format!("{stage}: {error}"))
}

#[cfg(test)]
mod geometry_tests {
    use super::*;
    use tacklume_annotations::doc::Geometry;
    use tacklume_output::{
        encode::{encode_to_file, EncodeOptions},
        image::{OwnedImage, SourceType},
    };

    const SIZE: u32 = 256;
    const PAPER: [u8; 4] = [245, 248, 251, 255];
    const FILL: [u8; 4] = [209, 99, 47, 255];

    fn frame(object: AnnotationObject, renderer: &AnnotationRenderer) -> Vec<u8> {
        let mut doc = AnnotationDocument::new(SIZE, SIZE, PAPER.repeat((SIZE * SIZE) as usize));
        doc.annotations.push(object);
        let mut frame = Vec::new();
        renderer.compose(&doc, &mut frame).unwrap();
        frame
    }

    fn shape(kind: AnnotationType, style: GeometryOptions) -> AnnotationObject {
        let mut shape = AnnotationObject::new_shape(
            kind,
            Geometry {
                x0: 32.0,
                y0: 32.0,
                x1: 224.0,
                y1: 224.0,
            },
        );
        shape.geometry_options = Some(style);
        shape.stroke_color = FILL;
        shape
    }

    fn pixel(pixels: &[u8], x: usize, y: usize) -> &[u8] {
        let offset = (y * SIZE as usize + x) * 4;
        &pixels[offset..offset + 4]
    }

    #[test]
    fn eraser_restores_original_pixels_and_keeps_later_annotations() {
        let renderer = AnnotationRenderer::new().unwrap();
        let mut doc = AnnotationDocument::new(SIZE, SIZE, PAPER.repeat((SIZE * SIZE) as usize));
        let line = |y, color| {
            let mut line = AnnotationObject::new_shape(
                AnnotationType::Line,
                Geometry {
                    x0: 15.0,
                    y0: y,
                    x1: 100.0,
                    y1: y,
                },
            );
            line.stroke_color = color;
            line.stroke_width = 6.0;
            line
        };
        let mut brush = AnnotationObject::new_shape(
            AnnotationType::Eraser,
            Geometry {
                x0: 53.0,
                y0: 18.0,
                x1: 53.0,
                y1: 53.0,
            },
        );
        brush.points = vec![(53.0, 18.0), (53.0, 53.0)];
        brush.stroke_width = 12.0;
        brush.z_order = 1;
        let mut later = line(39.0, [20, 160, 80, 255]);
        later.z_order = 2;
        doc.annotations = vec![line(32.0, [30, 35, 220, 255]), brush, later];
        let mut pixels = Vec::new();
        renderer.compose(&doc, &mut pixels).unwrap();
        assert_eq!(pixel(&pixels, 53, 32), PAPER);
        assert_ne!(pixel(&pixels, 38, 32), PAPER);
        assert_eq!(pixel(&pixels, 53, 39), [20, 160, 80, 255]);
        assert!(doc.verify_original_intact());
    }

    #[test]
    fn mosaic_brush_masks_all_effects_and_matches_final_composition() {
        use tacklume_annotations::doc::{MosaicEffect, MosaicProps};
        let renderer = AnnotationRenderer::new().unwrap();
        let mut source = Vec::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                let color = if (x + y) % 2 == 0 { 20 } else { 235 };
                source.extend_from_slice(&[color, color, color, 255]);
            }
        }
        for effect in [MosaicEffect::Pixelate, MosaicEffect::Blur] {
            let region = Geometry {
                x0: 15.0,
                y0: 90.0,
                x1: 240.0,
                y1: 90.0,
            };
            let mut object = AnnotationObject::new_shape(AnnotationType::Mosaic, region.clone());
            object.points = vec![(15.0, 90.0), (240.0, 90.0)];
            object.stroke_width = 16.0;
            object.stroke_color = [2, 3, 4, 0];
            object.mosaic = Some(MosaicProps {
                region,
                block_size: 12,
                blur_radius: 6,
                effect,
            });
            let mut draft = source.clone();
            renderer.draft(&mut draft, SIZE, SIZE, &object).unwrap();
            let mut doc = AnnotationDocument::new(SIZE, SIZE, source.clone());
            doc.annotations.push(object);
            let mut output = Vec::new();
            renderer.compose(&doc, &mut output).unwrap();
            assert_eq!(draft, output);
            for x in 15..240 {
                let covered = pixel(&output, x, 90);
                assert!((124..=132).contains(&covered[0]), "{effect:?}: {covered:?}");
                assert_eq!(pixel(&output, x, 103), pixel(&source, x, 103));
            }
        }
    }

    #[test]
    fn highlighter_multiply_protects_black_and_matches_draft() {
        let renderer = AnnotationRenderer::new().unwrap();
        let mut object = AnnotationObject::new_shape(
            AnnotationType::Highlighter,
            Geometry {
                x0: 10.0,
                y0: 10.0,
                x1: 36.0,
                y1: 36.0,
            },
        );
        object.highlighter_shape = HighlighterShape::Rectangle;
        object.highlighter_multiply = true;
        object.stroke_color = [0, 255, 255, 255];
        object.opacity = 0.75;
        let mut source = PAPER.repeat((SIZE * SIZE) as usize);
        let black = (20 * SIZE as usize + 20) * 4;
        source[black..black + 4].copy_from_slice(&[0, 0, 0, 255]);
        let mut draft = source.clone();
        renderer.draft(&mut draft, SIZE, SIZE, &object).unwrap();
        let mut doc = AnnotationDocument::new(SIZE, SIZE, source);
        doc.annotations.push(object);
        let mut committed = Vec::new();
        renderer.compose(&doc, &mut committed).unwrap();
        assert_eq!(draft, committed);
        assert_eq!(pixel(&committed, 20, 20), [0, 0, 0, 255]);
        assert_eq!(pixel(&committed, 21, 20), [61, 248, 251, 255]);
        assert_eq!(pixel(&committed, 40, 40), PAPER);
    }

    #[test]
    fn geometry_shapes_render_with_expected_fills_and_holes() {
        let renderer = AnnotationRenderer::new().unwrap();
        let base = GeometryOptions {
            paint: GeometryPaint::Fill,
            fill_color: FILL,
            ..Default::default()
        };
        let fixtures = [
            ("rectangle", AnnotationType::Rect, base),
            (
                "rounded-rectangle",
                AnnotationType::Rect,
                GeometryOptions {
                    corner_radius: 36.0,
                    ..base
                },
            ),
            ("ellipse", AnnotationType::Ellipse, base),
            (
                "sector",
                AnnotationType::Ellipse,
                GeometryOptions {
                    sweep_angle: 90.0,
                    ..base
                },
            ),
            (
                "annular-sector",
                AnnotationType::Ellipse,
                GeometryOptions {
                    sweep_angle: 90.0,
                    inner_ratio: 0.45,
                    ..base
                },
            ),
            (
                "ring",
                AnnotationType::Ellipse,
                GeometryOptions {
                    inner_ratio: 0.45,
                    ..base
                },
            ),
        ];
        for (index, (name, kind, style)) in fixtures.into_iter().enumerate() {
            let annotation = shape(kind, style);
            let pixels = frame(annotation.clone(), &renderer);
            assert_eq!(pixel(&pixels, 250, 250), PAPER, "{name}: background");
            assert_eq!(pixel(&pixels, 170, 170), FILL, "{name}: filled interior");
            assert_eq!(
                pixel(&pixels, 127, 127),
                if index >= 3 { &PAPER } else { &FILL },
                "{name}: center"
            );
            assert_eq!(
                pixel(&pixels, 33, 33),
                if index == 0 { &FILL } else { &PAPER },
                "{name}: outer corner"
            );
            let mut draft = PAPER.repeat((SIZE * SIZE) as usize);
            renderer.draft(&mut draft, SIZE, SIZE, &annotation).unwrap();
            let max_error = draft
                .iter()
                .zip(&pixels)
                .map(|(&a, &b)| a.abs_diff(b))
                .max()
                .unwrap();
            assert!(
                max_error <= 1,
                "{name}: draft/export difference {max_error}"
            );
            if let Some(folder) = std::env::var_os("TACKLUME_GEOMETRY_EVIDENCE") {
                let folder = std::path::PathBuf::from(folder);
                std::fs::create_dir_all(&folder).unwrap();
                let image =
                    OwnedImage::from_bgra(SIZE, SIZE, pixels, SourceType::AnnotatedComposite)
                        .unwrap();
                encode_to_file(
                    &image,
                    &folder.join(format!("{name}.png")),
                    &EncodeOptions::default(),
                )
                .unwrap();
            }
        }
    }

    #[test]
    fn geometry_offscreen_render_scaling_sample() {
        use std::time::Instant;
        let renderer = AnnotationRenderer::new().unwrap();
        for count in [100, 500, 1000] {
            let mut doc = AnnotationDocument::new(512, 512, PAPER.repeat(512 * 512));
            for i in 0..count {
                let left = (i % 25) as f32 * 19.0;
                let top = ((i / 25) % 25) as f32 * 19.0;
                let mut object = shape(
                    if i % 2 == 0 {
                        AnnotationType::Rect
                    } else {
                        AnnotationType::Ellipse
                    },
                    GeometryOptions {
                        paint: GeometryPaint::StrokeAndFill,
                        corner_radius: 4.0,
                        rotation: i as f32 % 45.0,
                        inner_ratio: if i % 4 == 1 { 0.4 } else { 0.0 },
                        ..Default::default()
                    },
                );
                object.geometry = Geometry {
                    x0: left,
                    y0: top,
                    x1: left + 24.0,
                    y1: top + 21.0,
                };
                doc.annotations.push(object);
            }
            let mut frame = Vec::new();
            renderer.compose(&doc, &mut frame).unwrap();
            let mut elapsed = Vec::new();
            for _ in 0..20 {
                let start = Instant::now();
                renderer.compose(&doc, &mut frame).unwrap();
                elapsed.push(start.elapsed().as_secs_f64() * 1000.0);
            }
            elapsed.sort_by(f64::total_cmp);
            assert_eq!(frame.len(), 512 * 512 * 4);
            println!(
                "{count} geometry objects: 512x512 WIC compose P95 {:.3} ms (20 samples)",
                elapsed[18]
            );
        }
    }

    #[test]
    fn geometry_dashes_differ_from_solid_and_transparency_preserves_source() {
        let renderer = AnnotationRenderer::new().unwrap();
        let solid = frame(
            shape(AnnotationType::Rect, GeometryOptions::default()),
            &renderer,
        );
        for dash in [
            GeometryDash::Dash,
            GeometryDash::Dot,
            GeometryDash::DashDot,
            GeometryDash::DashDotDot,
        ] {
            let rendered = frame(
                shape(
                    AnnotationType::Rect,
                    GeometryOptions {
                        dash,
                        ..Default::default()
                    },
                ),
                &renderer,
            );
            assert_ne!(rendered, solid, "{dash:?}");
        }
        let transparent = frame(
            shape(
                AnnotationType::Ellipse,
                GeometryOptions {
                    opacity: 0.0,
                    rotation: 27.0,
                    paint: GeometryPaint::StrokeAndFill,
                    ..Default::default()
                },
            ),
            &renderer,
        );
        assert!(transparent.chunks_exact(4).all(|p| p == PAPER));
    }
}
