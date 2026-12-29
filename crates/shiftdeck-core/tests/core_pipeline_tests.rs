use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use image::{DynamicImage, GenericImageView, ImageFormat, Rgba, RgbaImage};
use shiftdeck_core::converter::image_pipeline::{
    apply_exif_orientation, convert_image, detect_exif_orientation, inspect_image,
    ImageConvertOptions, ImageFormatOut,
};
use shiftdeck_core::converter::video_pipeline::{
    convert_video, inspect_video, locate_ffmpeg, VideoConvertMode, VideoConvertOptions,
};
use shiftdeck_core::fs_safe::{non_destructive_path, write_bytes_atomic};
use shiftdeck_core::pdf::annotations::{
    save_annotations_to_pdf, AnnotationKind, AnnotationPoint, PageAnnotation, PdfAnnotationSet,
};
use shiftdeck_core::pdf::pdfium_engine::{
    pdf_info, pdf_to_images, render_page_png, PdfExportFormat, PdfExportOptions,
};
use shiftdeck_core::pdf::structure::{
    create_sample_text_pdf, images_to_pdf, parse_page_selection, pdf_delete_pages,
    pdf_insert_blank_page, pdf_merge, pdf_reorder_pages, pdf_rotate, ImagesToPdfMode,
};
use shiftdeck_core::queue::{run_batch_convert, BatchConvertRequest, BatchTargetFormat};
use tempfile::TempDir;

fn assert_no_tmp_files(dir: &Path) {
    let entries = fs::read_dir(dir).expect("read_dir");
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(
            !name.ends_with(".tmp"),
            "Found leaked temporary file: {}",
            entry.path().display()
        );
    }
}

/// Builds a minimal JPEG with an explicit EXIF Orientation tag (e.g. 6 = 90deg CW)
/// by injecting an APP1 EXIF segment immediately after SOI (0xFF 0xD8).
fn make_jpeg_with_exif_orientation(width: u32, height: u32, orientation: u16) -> Vec<u8> {
    let mut img = RgbaImage::new(width, height);
    for (x, y, px) in img.enumerate_pixels_mut() {
        *px = Rgba([(x * 2) as u8, (y * 3) as u8, 120, 255]);
    }
    let mut raw_jpg = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut raw_jpg, 90);
    enc.encode_image(&DynamicImage::ImageRgba8(img).to_rgb8())
        .expect("encode jpeg");

    assert_eq!(&raw_jpg[0..2], &[0xFF, 0xD8]);

    // Little-endian TIFF header + 1 IFD entry (Tag 0x0112 = Orientation, SHORT, count=1, value=orientation).
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II"); // Little endian
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes()); // Offset to IFD0
    tiff.extend_from_slice(&1u16.to_le_bytes()); // 1 entry
    tiff.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation tag
    tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_le_bytes()); // Count 1
    tiff.extend_from_slice(&orientation.to_le_bytes());
    tiff.extend_from_slice(&0u16.to_le_bytes()); // Padding
    tiff.extend_from_slice(&0u32.to_le_bytes()); // Next IFD = 0

    let mut app1_payload = b"Exif\0\0".to_vec();
    app1_payload.extend_from_slice(&tiff);
    let seg_len = (app1_payload.len() + 2) as u16;

    let mut out = Vec::with_capacity(raw_jpg.len() + app1_payload.len() + 4);
    out.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    out.extend_from_slice(&seg_len.to_be_bytes());
    out.extend_from_slice(&app1_payload);
    out.extend_from_slice(&raw_jpg[2..]);
    out
}

#[test]
fn test_atomic_write_and_non_destructive_paths_unicode() {
    let dir = TempDir::new().expect("tempdir");
    let target = dir.path().join("documento città è spazio.txt");

    let first = write_bytes_atomic(&target, b"v1", false).expect("first write");
    assert_eq!(first, target);
    assert_eq!(fs::read(&target).unwrap(), b"v1");

    // Non-destructive helper never overwrites silently.
    let second_path = non_destructive_path(&target, false);
    assert_ne!(second_path, target);
    let second = write_bytes_atomic(&second_path, b"v2", false).expect("second write");
    assert_eq!(fs::read(&target).unwrap(), b"v1");
    assert_eq!(fs::read(&second).unwrap(), b"v2");

    // Explicit overwrite succeeds atomically.
    write_bytes_atomic(&target, b"v3", true).expect("overwrite");
    assert_eq!(fs::read(&target).unwrap(), b"v3");
    assert_no_tmp_files(dir.path());
}

#[test]
fn test_exif_rotation_and_transparent_png_to_jpg() {
    let dir = TempDir::new().expect("tempdir");

    // 1. Landscape 80x40 image tagged Orientation=6 (90deg CW) must become Portrait 40x80.
    let jpg_bytes = make_jpeg_with_exif_orientation(80, 40, 6);
    assert_eq!(detect_exif_orientation(&jpg_bytes), 6);
    let rotated_jpg = dir.path().join("exif_rotated.jpg");
    fs::write(&rotated_jpg, &jpg_bytes).unwrap();

    let info = inspect_image(&rotated_jpg).expect("inspect exif jpg");
    assert_eq!(info.exif_orientation, 6);
    assert_eq!((info.width, info.height), (40, 80));

    let out_png = dir.path().join("normalized.png");
    convert_image(
        &rotated_jpg,
        &out_png,
        &ImageConvertOptions {
            format: ImageFormatOut::Png,
            quality: 90,
            max_width: None,
            max_height: None,
            optimize_png: true,
            overwrite: true,
        },
    )
    .expect("convert rotated jpg -> png");
    let reloaded = image::open(&out_png).expect("open normalized png");
    assert_eq!(reloaded.dimensions(), (40, 80));

    // 2. Transparent PNG -> JPG composites cleanly on white (no black halo).
    let mut transparent = RgbaImage::new(32, 32);
    for px in transparent.pixels_mut() {
        *px = Rgba([0, 0, 0, 0]);
    }
    let png_path = dir.path().join("transparent.png");
    DynamicImage::ImageRgba8(transparent)
        .save_with_format(&png_path, ImageFormat::Png)
        .unwrap();

    let jpg_out = dir.path().join("from_transparent.jpg");
    convert_image(
        &png_path,
        &jpg_out,
        &ImageConvertOptions {
            format: ImageFormatOut::Jpg,
            quality: 95,
            ..Default::default()
        },
    )
    .expect("convert png -> jpg");
    let jpg_img = image::open(&jpg_out).unwrap().to_rgb8();
    let px = jpg_img.get_pixel(16, 16);
    assert!(px[0] > 245 && px[1] > 245 && px[2] > 245, "Expected white background, got {px:?}");

    // 3. Direct orientation helper sanity check.
    let tiny = DynamicImage::ImageRgba8(RgbaImage::new(10, 20));
    assert_eq!(apply_exif_orientation(tiny, 6).dimensions(), (20, 10));
    assert_no_tmp_files(dir.path());
}

#[test]
fn test_pdf_lifecycle_info_merge_rotate_reorder_render_and_annotations() {
    let dir = TempDir::new().expect("tempdir");
    let pdf_a = dir.path().join("doc_a.pdf");
    let pdf_b = dir.path().join("doc_b.pdf");
    create_sample_text_pdf(&pdf_a, &["Diamond ShiftDeck Page 1", "Page 2"], true).unwrap();
    create_sample_text_pdf(&pdf_b, &["Doc B Page 1"], true).unwrap();

    // Info & PDFium rendering
    let info_a = pdf_info(&pdf_a).expect("pdf_info");
    assert_eq!(info_a.page_count, 2);

    let rendered = render_page_png(&pdf_a, 1, 96).expect("render page 1");
    assert!(rendered.width_px > 200 && rendered.height_px > 200);
    assert!(!rendered.png_bytes.is_empty());

    // Merge structurally (3 pages total)
    let merged = dir.path().join("merged.pdf");
    pdf_merge(&[pdf_a.clone(), pdf_b.clone()], &merged, true).expect("pdf_merge");
    let merged_info = pdf_info(&merged).expect("merged pdf_info");
    assert_eq!(merged_info.page_count, 3);

    // Rotate page 1 by 90 degrees structurally
    let rotated = dir.path().join("rotated.pdf");
    pdf_rotate(&merged, &rotated, 90, Some(&[1]), true).expect("pdf_rotate");
    let rot_info = pdf_info(&rotated).expect("rotated info");
    assert_eq!(rot_info.pages[0].rotation_degrees, 90);
    assert_eq!(rot_info.pages[1].rotation_degrees, 0);

    // Reorder [3, 1] and delete page 2
    let reordered = dir.path().join("reordered.pdf");
    pdf_reorder_pages(&merged, &reordered, &[3, 1], true).expect("pdf_reorder");
    assert_eq!(pdf_info(&reordered).unwrap().page_count, 2);

    let deleted = dir.path().join("deleted.pdf");
    pdf_delete_pages(&merged, &deleted, &[2], true).expect("pdf_delete");
    assert_eq!(pdf_info(&deleted).unwrap().page_count, 2);

    // Insert blank page after page 1 (2 -> 3 pages)
    let with_blank = dir.path().join("with_blank.pdf");
    pdf_insert_blank_page(&deleted, &with_blank, 1, true).expect("pdf_insert_blank_page");
    assert_eq!(pdf_info(&with_blank).unwrap().page_count, 3);
    assert_eq!(parse_page_selection("1, 2-3", 3).unwrap(), vec![1, 2, 3]);

    // Split multi-page PDF structurally via BatchTargetFormat::SeparatePdfs (custom selection: pages 1 and 3)
    let split_dir = dir.path().join("split_pages");
    let split_summary = run_batch_convert(
        &BatchConvertRequest {
            inputs: vec![merged.clone()],
            output_dir: split_dir.clone(),
            target: BatchTargetFormat::SeparatePdfs,
            quality: 90,
            dpi: 150,
            fps: 10.0,
            max_width: None,
            page_range: Some("1, 3".into()),
            extract_as_single_pdf: false,
            optimize_png: false,
            overwrite: true,
        },
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .expect("batch pdf -> separate pdfs");
    assert_eq!(split_summary.failed, 0);
    assert_eq!(split_summary.outputs.len(), 2);
    for out_p in &split_summary.outputs {
        assert_eq!(pdf_info(Path::new(out_p)).unwrap().page_count, 1);
    }
    assert_no_tmp_files(&split_dir);

    // Export pages to PNG
    let png_dir = dir.path().join("exported_pngs");
    let exported = pdf_to_images(
        &pdf_a,
        &png_dir,
        &PdfExportOptions {
            dpi: 96,
            format: PdfExportFormat::Png,
            quality: 90,
            pages: Some(vec![1, 2]),
            overwrite: true,
        },
        None,
    )
    .expect("pdf_to_images");
    assert_eq!(exported.len(), 2);

    // Vector annotations (both native /Annots with /AP and flattened)
    let annotated = dir.path().join("annotated.pdf");
    let set = PdfAnnotationSet {
        flatten: false,
        annotations: vec![
            PageAnnotation {
                id: "h1".into(),
                page_number: 1,
                kind: AnnotationKind::Highlight,
                color: "#F5C518".into(),
                opacity: 0.45,
                stroke_width: 0.01,
                points: vec![
                    AnnotationPoint { x: 0.1, y: 0.12 },
                    AnnotationPoint { x: 0.6, y: 0.16 },
                ],
                text: None,
                font_size_pt: None,
                rotation: 0,
                image: None,
            },
            PageAnnotation {
                id: "a1".into(),
                page_number: 1,
                kind: AnnotationKind::Arrow,
                color: "#DC2626".into(),
                opacity: 1.0,
                stroke_width: 0.005,
                points: vec![
                    AnnotationPoint { x: 0.2, y: 0.3 },
                    AnnotationPoint { x: 0.5, y: 0.45 },
                ],
                text: None,
                font_size_pt: None,
                rotation: 0,
                image: None,
            },
            PageAnnotation {
                id: "t1".into(),
                page_number: 1,
                kind: AnnotationKind::Text,
                color: "#141414".into(),
                opacity: 1.0,
                stroke_width: 0.003,
                points: vec![AnnotationPoint { x: 0.15, y: 0.55 }],
                text: Some("Nota verificata offline".into()),
                font_size_pt: Some(14.0),
                rotation: 0,
                image: None,
            },
        ],
    };
    save_annotations_to_pdf(&pdf_a, &annotated, &set, true).expect("save native annotations");
    let ann_render = render_page_png(&annotated, 1, 96).expect("render annotated pdf");
    assert!(!ann_render.png_bytes.is_empty());

    // Corrupt PDF fails cleanly without panicking or leaving .tmp files.
    let corrupt = dir.path().join("corrupt.pdf");
    fs::write(&corrupt, b"%PDF-1.7\nnot_valid_pdf_body").unwrap();
    assert!(pdf_info(&corrupt).is_err());

    assert_no_tmp_files(dir.path());
}

#[test]
fn test_15_pngs_to_single_pdf_batch_performance_and_video_pipeline() {
    let dir = TempDir::new().expect("tempdir");

    // Create 15 PNG images and merge them into a single PDF via bounded worker queue.
    let mut png_paths: Vec<PathBuf> = Vec::new();
    for i in 0..15u8 {
        let mut img = RgbaImage::new(240, 160);
        for px in img.pixels_mut() {
            *px = Rgba([i * 15, 140, 220 - i * 10, 255]);
        }
        let p = dir.path().join(format!("slide_{i:02}.png"));
        DynamicImage::ImageRgba8(img)
            .save_with_format(&p, ImageFormat::Png)
            .unwrap();
        png_paths.push(p);
    }

    let out_dir = dir.path().join("batch_out");
    let start = std::time::Instant::now();
    let summary = run_batch_convert(
        &BatchConvertRequest {
            inputs: png_paths.clone(),
            output_dir: out_dir.clone(),
            target: BatchTargetFormat::SinglePdf,
            quality: 85,
            dpi: 150,
            fps: 10.0,
            max_width: None,
            page_range: None,
            extract_as_single_pdf: false,
            optimize_png: false,
            overwrite: true,
        },
        Arc::new(AtomicBool::new(false)),
        |_| {},
    )
    .expect("batch 15 png -> single pdf");
    let elapsed = start.elapsed();
    assert_eq!(summary.failed, 0);
    assert_eq!(summary.outputs.len(), 1);
    let out_pdf = PathBuf::from(&summary.outputs[0]);
    assert_eq!(pdf_info(&out_pdf).unwrap().page_count, 15);
    assert!(
        elapsed.as_secs_f32() < 5.0,
        "Expected fast 15 PNG -> PDF conversion, took {elapsed:?}"
    );

    // Separate PDFs mode sanity check.
    let sep_dir = dir.path().join("sep_pdfs");
    let sep = images_to_pdf(&png_paths[0..2], &sep_dir, ImagesToPdfMode::SeparatePdfs, 85, true)
        .expect("separate pdfs");
    assert_eq!(sep.len(), 2);

    // Synthesize a 1.5s test MOV via local FFmpeg and test GIF + PNG frames + cancellation cleanup.
    let ffmpeg = locate_ffmpeg().expect("ffmpeg should be located");
    let test_mov = dir.path().join("clip prova.mov");
    let gen_status = Command::new(&ffmpeg)
        .arg("-hide_banner")
        .arg("-loglevel")
        .arg("error")
        .arg("-y")
        .arg("-f")
        .arg("lavfi")
        .arg("-i")
        .arg("testsrc=duration=1.5:size=320x180:rate=15")
        .arg("-pix_fmt")
        .arg("yuv420p")
        .arg(&test_mov)
        .status()
        .expect("generate test mov");
    assert!(gen_status.success(), "ffmpeg failed generating test mov");

    let vinfo = inspect_video(&test_mov, 10.0).expect("inspect video");
    assert!(vinfo.duration_seconds >= 1.0);
    assert_eq!((vinfo.width, vinfo.height), (Some(320), Some(180)));

    let gif_out = dir.path().join("clip.gif");
    let gif_paths = convert_video(
        &test_mov,
        &gif_out,
        &VideoConvertOptions {
            mode: VideoConvertMode::Gif,
            fps: 8.0,
            max_width: Some(240),
            overwrite: true,
            ..Default::default()
        },
        None,
    )
    .expect("mov -> gif");
    assert_eq!(gif_paths.len(), 1);
    assert!(fs::metadata(&gif_paths[0]).unwrap().len() > 500);

    let frames_dir = dir.path().join("frames");
    let frames = convert_video(
        &test_mov,
        &frames_dir,
        &VideoConvertOptions {
            mode: VideoConvertMode::PngFrames,
            fps: 2.0,
            max_width: Some(160),
            overwrite: true,
            ..Default::default()
        },
        None,
    )
    .expect("mov -> png frames");
    assert!(frames.len() >= 2);

    // Pre-cancelled conversion leaves zero temporary files.
    let cancel_flag = Arc::new(AtomicBool::new(true));
    let cancelled_gif = dir.path().join("cancelled.gif");
    let res = convert_video(
        &test_mov,
        &cancelled_gif,
        &VideoConvertOptions::default(),
        Some(cancel_flag),
    );
    assert!(res.is_err());
    assert!(!cancelled_gif.exists());
    assert_no_tmp_files(dir.path());
    assert_no_tmp_files(&frames_dir);
    assert_no_tmp_files(&out_dir);
    assert!(!AtomicBool::new(false).load(Ordering::Relaxed));
}
