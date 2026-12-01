use std::{collections::HashMap, path::Path};
use tacklume_annotations::doc::{
    AnnotationDocument, AnnotationObject, AnnotationType as Tool, Geometry, MosaicProps, TextProps,
};
use tacklume_output::encode::{encode_to_file, EncodeOptions};
use tacklume_output::image::{OwnedImage, SourceType};

use crate::editor::renderer::AnnotationRenderer;

pub fn write_fixture(out: &Path, args: &HashMap<String, String>) -> Result<(), String> {
    let parse = |key: &str, fallback| {
        args.get(key)
            .and_then(|value| value.parse::<u32>().ok())
            .unwrap_or(fallback)
    };
    let (width, height) = (parse("width", 256), parse("height", 256));
    if !matches!(
        (width, height),
        (256, 256) | (1920, 1080) | (3840, 2560) | (7680, 2560)
    ) {
        return Err("fixture size must be 256×256, 1920×1080, 3840×2560 or 7680×2560".into());
    }
    let background = args
        .get("background")
        .map(String::as_str)
        .unwrap_or("white");
    let mut base = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        for x in 0..width {
            let bgra = match background {
                "white" => [250, 250, 250, 255],
                "black" => [18, 16, 14, 255],
                "gray" => [120, 120, 120, 255],
                "pattern" => {
                    let cell = if (x / 8 + y / 8) % 2 == 0 { 60 } else { 130 };
                    [
                        ((x * 3) % 160) as u8 + 40,
                        cell,
                        ((y * 2) % 160) as u8 + 40,
                        255,
                    ]
                }
                _ => return Err("background must be white, black, gray or pattern".into()),
            };
            base.extend_from_slice(&bgra);
        }
    }
    let mut doc = AnnotationDocument::new(width, height, base);
    for (index, (dx, dy)) in [
        (42.0, 0.0),
        (0.0, 42.0),
        (40.0, 10.72),
        (40.0, 23.09),
        (32.0, 32.0),
        (22.0, 38.11),
    ]
    .into_iter()
    .enumerate()
    {
        let x = 10.0 + (index % 3) as f32 * 58.0;
        let y = 15.0 + (index / 3) as f32 * 52.0;
        doc.annotations
            .push(shape(Tool::Line, x, y, x + dx, y + dy));
    }
    for object in [
        shape(Tool::Rect, 181.0, 9.0, 242.0, 37.0),
        shape(Tool::Ellipse, 182.0, 45.0, 209.0, 72.0),
        shape(Tool::Ellipse, 212.0, 46.0, 249.0, 70.0),
        shape(Tool::Arrow, 14.0, 132.0, 73.0, 107.0),
        shape(Tool::Arrow, 143.0, 109.0, 87.0, 136.0),
    ] {
        doc.annotations.push(object);
    }
    for (tool, y) in [(Tool::Pen, 153.0), (Tool::Highlighter, 172.0)] {
        let mut object = shape(tool, 12.0, y, 132.0, y);
        object.points = (0..=32)
            .map(|i| (12.0 + i as f32 * 3.75, y + (i as f32 * 0.22).sin() * 8.0))
            .collect();
        if tool == Tool::Highlighter {
            object.stroke_width = 11.0;
            object.stroke_color = [30, 210, 255, 255];
        }
        doc.annotations.push(object);
    }
    for (label, font_size, x, y, right, bottom) in [
        ("中文标注 Aa 123", 12.0, 10.0, 189.0, 156.0, 208.0),
        ("清晰字形\nMixed 中英", 18.0, 10.0, 211.0, 152.0, 256.0),
    ] {
        let mut object = shape(Tool::Text, x, y, right, bottom);
        object.text = Some(TextProps {
            text: label.into(),
            font_family: "Microsoft YaHei UI".into(),
            font_size,
            font_weight: 400,
            italic: false,
            outline: false,
            background: None,
            text_color: [20, 55, 230, 220],
            text_bounds: object.geometry.clone(),
        });
        doc.annotations.push(object);
    }

    let mut mosaic = shape(Tool::Mosaic, 166.0, 180.0, 211.0, 228.0);
    mosaic.mosaic = Some(MosaicProps {
        region: mosaic.geometry.clone(),
        block_size: 8,
        effect: Default::default(),
        blur_radius: 8,
    });
    doc.annotations.push(mosaic);
    let mut block = shape(Tool::SolidBlock, 218.0, 180.0, 248.0, 228.0);
    block.fill_color = [40, 36, 33, 255];
    doc.annotations.push(block);

    let renderer = AnnotationRenderer::new()?;
    let mut composed = Vec::new();
    renderer.compose(&doc, &mut composed)?;
    std::fs::create_dir_all(out).map_err(|error| error.to_string())?;
    let legacy = tacklume_annotations::composite::composite_cpu(&doc)?.0;
    for (name, pixels) in [
        ("fixture-base", doc.original_image),
        ("fixture-r1-reference", legacy.pixels),
        ("fixture-hq", composed),
    ] {
        let image = OwnedImage::from_bgra(width, height, pixels, SourceType::AnnotatedComposite)?;
        encode_to_file(
            &image,
            &out.join(format!("{name}.png")),
            &EncodeOptions::default(),
        )?;
        for (region, top) in [("geometry", 0), ("text", 128)] {
            let mut zoom = Vec::with_capacity(512 * 512 * 4);
            for y in 0..512 {
                for x in 0..512 {
                    let source = (((top + y / 4) * width + x / 4) * 4) as usize;
                    zoom.extend_from_slice(&image.pixel_buffer[source..source + 4]);
                }
            }
            let zoom = OwnedImage::from_bgra(512, 512, zoom, SourceType::AnnotatedComposite)?;
            encode_to_file(
                &zoom,
                &out.join(format!("{name}-{region}-400.png")),
                &EncodeOptions::default(),
            )?;
        }
    }
    Ok(())
}

fn shape(kind: Tool, x0: f32, y0: f32, x1: f32, y1: f32) -> AnnotationObject {
    AnnotationObject::new_shape(kind, Geometry { x0, y0, x1, y1 })
}
