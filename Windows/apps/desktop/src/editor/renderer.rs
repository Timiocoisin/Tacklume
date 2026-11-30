use tacklume_annotations::composite::composite_preview_object;
use tacklume_annotations::doc::{AnnotationDocument, AnnotationObject, AnnotationType};
use tacklume_output::encode::ComGuard;
use windows::core::{w, PCWSTR};
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
use windows_numerics::Vector2;

pub struct AnnotationRenderer {
    d2d: ID2D1Factory,
    text: IDWriteFactory,
    wic: IWICImagingFactory,
    stroke: ID2D1StrokeStyle,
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
            Ok(Self {
                d2d,
                text,
                wic,
                stroke,
                _apartment: apartment,
            })
        })
    }

    pub fn compose(&self, doc: &AnnotationDocument, pixels: &mut Vec<u8>) -> Result<(), String> {
        pixels.clone_from(&doc.original_image);
        let mut ordered: Vec<_> = doc.annotations.iter().collect();
        ordered.sort_by_key(|object| object.z_order);
        let mut start = 0;
        for (i, object) in ordered.iter().enumerate() {
            if object.annotation_type == AnnotationType::Mosaic {
                self.rasterize(
                    pixels,
                    doc.image_width,
                    doc.image_height,
                    point(0.0, 0.0),
                    &ordered[start..i],
                )?;
                composite_preview_object(pixels, doc.image_width, doc.image_height, object);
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
        self.rasterize(
            &mut patch,
            (x1 - x0) as u32,
            (y1 - y0) as u32,
            point(x0 as f32, y0 as f32),
            &[object],
        )?;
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
    unsafe fn draw(
        &self,
        target: &ID2D1RenderTarget,
        object: &AnnotationObject,
        offset: Vector2,
    ) -> windows::core::Result<()> {
        use AnnotationType::*;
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
            Highlighter => (alpha as f32 / 255.0) * 0.30 * object.opacity,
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
            Rect => {
                let width = width.round().min((r - l).min(b - t)).max(1.0);
                let half = width / 2.0;
                let a = pt(l.round() + half, t.round() + half);
                let z = pt(r.round() - half, b.round() - half);
                target.DrawRectangle(&bounds(a, z), &brush, width, None::<&ID2D1StrokeStyle>);
            }
            Ellipse => target.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt((l + r) * 0.5, (t + b) * 0.5),
                    radiusX: ((r - l - width) * 0.5).max(0.5),
                    radiusY: ((b - t - width) * 0.5).max(0.5),
                },
                &brush,
                width,
                None::<&ID2D1StrokeStyle>,
            ),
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
                    target.DrawLine(start, end, &brush, width, &self.stroke);
                } else {
                    let dx = end.X - start.X;
                    let dy = end.Y - start.Y;
                    let length = dx.hypot(dy);
                    if length == 0.0 {
                        return Ok(());
                    }
                    let head = (width * 3.6).max(9.0).min(length * 0.75);
                    let (ux, uy) = (dx / length, dy / length);
                    let base = point(end.X - head * ux, end.Y - head * uy);
                    let side = head * 0.48;
                    let shape = self.d2d.CreatePathGeometry()?;
                    let sink = shape.Open()?;
                    sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
                    sink.AddLine(end);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.BeginFigure(
                        point(base.X - uy * side, base.Y + ux * side),
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddLine(end);
                    sink.AddLine(point(base.X + uy * side, base.Y - ux * side));
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.Close()?;
                    target.DrawGeometry(&shape, &brush, width, &self.stroke);
                }
            }
            Pen | Highlighter => {
                let mut points = object.points.iter().copied().map(|(x, y)| pt(x, y));
                let Some(first) = points.next() else {
                    return Ok(());
                };
                let shape = self.d2d.CreatePathGeometry()?;
                let sink = shape.Open()?;
                sink.BeginFigure(first, D2D1_FIGURE_BEGIN_HOLLOW);
                let mut previous = first;
                for current in points {
                    if (current.X - previous.X).hypot(current.Y - previous.Y) >= 0.75 {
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
                if let Some(&(x, y)) = object.points.last() {
                    sink.AddLine(pt(x, y));
                }
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                // A single stroke applies the highlighter's alpha once, including at joins.
                target.DrawGeometry(&shape, &brush, width, &self.stroke);
            }
            Text => {
                let style = object.text.as_ref().unwrap();
                let family = crate::platform::tray::to_wide(&style.font_family);
                let format = self.text.CreateTextFormat(
                    PCWSTR(family.as_ptr()),
                    None,
                    DWRITE_FONT_WEIGHT(style.font_weight as i32),
                    DWRITE_FONT_STYLE_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    style.font_size,
                    w!("zh-CN"),
                )?;
                let g = &style.text_bounds;
                let utf16: Vec<_> = style.text.encode_utf16().collect();
                let layout = self.text.CreateTextLayout(
                    &utf16,
                    &format,
                    (g.x1 - g.x0).max(1.0),
                    (g.y1 - g.y0).max(1.0),
                )?;
                target.DrawTextLayout(pt(g.x0, g.y0), &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_CLIP);
            }
            SolidBlock => {
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
                target.FillRectangle(
                    &bounds(pt(l.floor(), t.floor()), pt(r.ceil(), b.ceil())),
                    &brush,
                );
                target.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            }
            Mosaic => unreachable!("mosaic must use the committed pixel buffer"),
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
