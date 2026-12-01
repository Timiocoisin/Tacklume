//! WIC PNG / JPEG / BMP encode + PNG decode verify.

use std::fs;
use std::mem::ManuallyDrop;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use windows::core::Interface;
use windows::Win32::Foundation::{GENERIC_WRITE, HGLOBAL};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatBmp, GUID_ContainerFormatJpeg,
    GUID_ContainerFormatPng, GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA,
    IWICBitmapDecoder, IWICBitmapEncoder, IWICBitmapFrameDecode, IWICBitmapFrameEncode,
    IWICImagingFactory, IWICStream, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{
    CreateStreamOnHGlobal, IPropertyBag2, PROPBAG2,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IStream, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, STATFLAG_DEFAULT, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::System::Ole::PROPBAG2_TYPE_DATA;
use windows::Win32::System::Variant::{
    VariantClear, VARENUM, VARIANT, VARIANT_0, VARIANT_0_0, VT_R4,
};

use crate::image::OwnedImage;
use crate::timing::{qpc, qpc_freq, qpc_ms};

pub struct ComGuard {
    need_uninit: bool,
}

impl ComGuard {
    pub fn new() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let need = hr.is_ok();
        Ok(Self { need_uninit: need })
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.need_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Bmp,
}

impl ImageFormat {
    pub fn parse(s: &str) -> Self {
        match s.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Self::Jpeg,
            "bmp" => Self::Bmp,
            _ => Self::Png,
        }
    }

    pub fn ext(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Bmp => "bmp",
        }
    }
}

#[derive(Clone, Debug)]
pub struct EncodeOptions {
    pub format: ImageFormat,
    pub jpeg_quality: f32,
}

impl Default for EncodeOptions {
    fn default() -> Self {
        Self {
            format: ImageFormat::Png,
            jpeg_quality: 0.85,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct EncodeStats {
    pub init_ms: f64,
    pub convert_ms: f64,
    pub encode_ms: f64,
    pub write_ms: f64,
    pub total_ms: f64,
    pub bytes_out: usize,
}

fn factory() -> Result<IWICImagingFactory, String> {
    unsafe {
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(|e| format!("WIC factory: {e}"))
    }
}

fn bgra_to_bgr24(img: &OwnedImage) -> Vec<u8> {
    let mut out = vec![0u8; (img.width * img.height * 3) as usize];
    for y in 0..img.height {
        for x in 0..img.width {
            let si = (y * img.stride + x * 4) as usize;
            let di = ((y * img.width + x) * 3) as usize;
            out[di] = img.pixel_buffer[si];
            out[di + 1] = img.pixel_buffer[si + 1];
            out[di + 2] = img.pixel_buffer[si + 2];
        }
    }
    out
}

fn make_r4_variant(q: f32) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt: VARENUM(VT_R4.0),
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: windows::Win32::System::Variant::VARIANT_0_0_0 { fltVal: q },
            }),
        },
    }
}

fn set_jpeg_quality(bag: &IPropertyBag2, q: f32) -> Result<(), String> {
    unsafe {
        let mut name: Vec<u16> = "ImageQuality"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let prop = PROPBAG2 {
            dwType: PROPBAG2_TYPE_DATA.0 as u32,
            vt: VT_R4,
            pstrName: windows::core::PWSTR(name.as_mut_ptr()),
            ..Default::default()
        };
        let mut var = make_r4_variant(q);
        bag.Write(1, &prop, &var)
            .map_err(|e| format!("ImageQuality: {e}"))?;
        let _ = VariantClear(&mut var);
    }
    Ok(())
}

fn encode_to_stream(
    img: &OwnedImage,
    opts: &EncodeOptions,
    stream: &IStream,
    stats: &mut EncodeStats,
) -> Result<(), String> {
    let t0 = qpc();
    let factory = factory()?;
    stats.init_ms += qpc_ms(t0, qpc(), qpc_freq());

    let container = match opts.format {
        ImageFormat::Png => GUID_ContainerFormatPng,
        ImageFormat::Jpeg => GUID_ContainerFormatJpeg,
        ImageFormat::Bmp => GUID_ContainerFormatBmp,
    };

    let t_enc = qpc();
    let encoder: IWICBitmapEncoder = unsafe {
        factory
            .CreateEncoder(&container, ptr::null())
            .map_err(|e| format!("CreateEncoder: {e}"))?
    };
    unsafe {
        encoder
            .Initialize(stream, WICBitmapEncoderNoCache)
            .map_err(|e| e.to_string())?;
    }

    let mut frame: Option<IWICBitmapFrameEncode> = None;
    let mut bag: Option<IPropertyBag2> = None;
    unsafe {
        encoder
            .CreateNewFrame(&mut frame, &mut bag)
            .map_err(|e| e.to_string())?;
    }
    let frame = frame.ok_or("null frame")?;

    if opts.format == ImageFormat::Jpeg {
        if let Some(ref bag) = bag {
            let _ = set_jpeg_quality(bag, opts.jpeg_quality.clamp(0.05, 1.0));
        }
        unsafe {
            frame.Initialize(bag.as_ref()).map_err(|e| e.to_string())?;
        }
    } else {
        unsafe {
            frame.Initialize(None).map_err(|e| e.to_string())?;
        }
    }

    unsafe {
        frame
            .SetSize(img.width, img.height)
            .map_err(|e| e.to_string())?;
    }

    let t_cv = qpc();
    let (pixels, stride, mut pf) = match opts.format {
        ImageFormat::Jpeg => {
            let flat = img.flatten_on_bg([255, 255, 255]);
            let bgr = bgra_to_bgr24(&flat);
            (bgr, img.width * 3, GUID_WICPixelFormat24bppBGR)
        }
        ImageFormat::Bmp | ImageFormat::Png => (
            img.pixel_buffer.clone(),
            img.stride,
            GUID_WICPixelFormat32bppBGRA,
        ),
    };
    stats.convert_ms += qpc_ms(t_cv, qpc(), qpc_freq());

    unsafe {
        frame.SetPixelFormat(&mut pf).map_err(|e| e.to_string())?;
        frame
            .WritePixels(img.height, stride, &pixels)
            .map_err(|e| format!("WritePixels: {e}"))?;
        frame.Commit().map_err(|e| e.to_string())?;
        encoder.Commit().map_err(|e| e.to_string())?;
    }
    stats.encode_ms += qpc_ms(t_enc, qpc(), qpc_freq());
    Ok(())
}

pub fn encode_bytes(
    img: &OwnedImage,
    opts: &EncodeOptions,
) -> Result<(Vec<u8>, EncodeStats), String> {
    let _com = ComGuard::new()?;
    let mut stats = EncodeStats::default();
    let t_all = qpc();
    let stream: IStream = unsafe {
        CreateStreamOnHGlobal(HGLOBAL::default(), true)
            .map_err(|e| format!("CreateStreamOnHGlobal: {e}"))?
    };
    encode_to_stream(img, opts, &stream, &mut stats)?;
    let mut stat = STATSTG::default();
    unsafe {
        stream
            .Stat(&mut stat, STATFLAG_DEFAULT)
            .map_err(|e| e.to_string())?;
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(|e| e.to_string())?;
    }
    let size = stat.cbSize as usize;
    let mut buf = vec![0u8; size];
    let mut read = 0u32;
    unsafe {
        stream
            .Read(
                buf.as_mut_ptr() as *mut _,
                buf.len() as u32,
                Some(&mut read),
            )
            .ok()
            .map_err(|e| format!("Read: {e}"))?;
    }
    buf.truncate(read as usize);
    stats.bytes_out = buf.len();
    stats.total_ms = qpc_ms(t_all, qpc(), qpc_freq());
    Ok((buf, stats))
}

/// Convenience when only bytes needed (clipboard PNG).
pub fn encode_png_bytes_only(img: &OwnedImage) -> Result<Vec<u8>, String> {
    encode_bytes(
        img,
        &EncodeOptions {
            format: ImageFormat::Png,
            ..Default::default()
        },
    )
    .map(|(b, _)| b)
}

pub fn encode_to_file(
    img: &OwnedImage,
    path: &Path,
    opts: &EncodeOptions,
) -> Result<EncodeStats, String> {
    let _com = ComGuard::new()?;
    let mut stats = EncodeStats::default();
    let t_all = qpc();

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() && !parent.exists() {
            return Err(format!("directory does not exist: {}", parent.display()));
        }
    }
    if path.exists() {
        return Err(format!("refusing to overwrite: {}", path.display()));
    }

    let tmp = path.with_extension(format!("{}.partial", opts.format.ext()));
    let wide: Vec<u16> = tmp
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    let t_w = qpc();
    let factory = factory()?;
    stats.init_ms += qpc_ms(t_w, qpc(), qpc_freq());
    let wic_stream: IWICStream = unsafe { factory.CreateStream().map_err(|e| e.to_string())? };
    unsafe {
        wic_stream
            .InitializeFromFilename(windows::core::PCWSTR(wide.as_ptr()), GENERIC_WRITE.0)
            .map_err(|e| format!("InitializeFromFilename: {e}"))?;
    }
    let istream: IStream = wic_stream.cast().map_err(|e| e.to_string())?;
    if let Err(e) = encode_to_stream(img, opts, &istream, &mut stats) {
        drop(istream);
        drop(wic_stream);
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    drop(istream);
    drop(wic_stream);
    let t_wr = qpc();
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("rename: {e}")
    })?;
    stats.write_ms = qpc_ms(t_wr, qpc(), qpc_freq());
    stats.bytes_out = fs::metadata(path).map(|m| m.len() as usize).unwrap_or(0);
    stats.total_ms = qpc_ms(t_all, qpc(), qpc_freq());
    Ok(stats)
}

pub fn decode_png_wh_pixels(png: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let _com = ComGuard::new()?;
    let factory = factory()?;
    let stream: IStream =
        unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true).map_err(|e| e.to_string())? };
    let mut written = 0u32;
    unsafe {
        stream
            .Write(
                png.as_ptr() as *const _,
                png.len() as u32,
                Some(&mut written),
            )
            .ok()
            .map_err(|e| e.to_string())?;
        stream
            .Seek(0, STREAM_SEEK_SET, None)
            .map_err(|e| e.to_string())?;
    }
    let decoder: IWICBitmapDecoder = unsafe {
        factory
            .CreateDecoderFromStream(&stream, ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(|e| format!("CreateDecoderFromStream: {e}"))?
    };
    let frame: IWICBitmapFrameDecode = unsafe { decoder.GetFrame(0).map_err(|e| e.to_string())? };
    let mut w = 0u32;
    let mut h = 0u32;
    unsafe {
        frame.GetSize(&mut w, &mut h).map_err(|e| e.to_string())?;
    }
    let converter = unsafe { factory.CreateFormatConverter().map_err(|e| e.to_string())? };
    unsafe {
        converter
            .Initialize(
                &frame,
                &GUID_WICPixelFormat32bppBGRA,
                WICBitmapDitherTypeNone,
                None,
                0.0,
                WICBitmapPaletteTypeCustom,
            )
            .map_err(|e| e.to_string())?;
    }
    let stride = w.checked_mul(4).ok_or("image stride overflow")?;
    let length = stride.checked_mul(h).ok_or("image buffer overflow")?;
    if length == 0 || length > 128 * 1024 * 1024 {
        return Err("decoded image exceeds the supported size".into());
    }
    let mut pixels = vec![0u8; length as usize];
    unsafe {
        converter
            .CopyPixels(ptr::null(), stride, &mut pixels)
            .map_err(|e| e.to_string())?;
    }
    Ok((w, h, pixels))
}
