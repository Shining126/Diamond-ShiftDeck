//! Tests for the single-pass save used by the viewer.

use std::fs;
use std::path::Path;

use lopdf::{dictionary, Document, Object, Stream};
use shiftdeck_core::pdf::annotations::{
    AnnotationKind, AnnotationPoint, PageAnnotation, PdfAnnotationSet,
};
use shiftdeck_core::pdf::structure::create_sample_text_pdf;
use shiftdeck_core::pdf::{
    load_picture, pdf_apply_edits, pdf_edited_bytes, pdf_info, pdf_open, pdf_reorder_pages,
    print_close, print_open, print_page, render_page_png, PagePlan, PdfEdits,
};
use tempfile::TempDir;

fn keep(source: u32, rotate: i32) -> PagePlan {
    PagePlan { source: Some(source), rotate, width_pt: 0.0, height_pt: 0.0 }
}

fn edits(pages: Vec<PagePlan>, annotations: Vec<PageAnnotation>, flatten: bool) -> PdfEdits {
    PdfEdits { pages, annotations: PdfAnnotationSet { annotations, flatten } }
}

fn annotation(kind: AnnotationKind, page_number: u32, points: &[(f32, f32)]) -> PageAnnotation {
    PageAnnotation {
        id: "a".into(),
        page_number,
        kind,
        color: "#FF0000".into(),
        opacity: 1.0,
        stroke_width: 0.004,
        points: points.iter().map(|&(x, y)| AnnotationPoint { x, y }).collect(),
        text: Some("HHHHHHHH".into()),
        font_size_pt: Some(40.0),
        rotation: 0,
        image: None,
    }
}

fn render(path: &Path, page: u32) -> image::RgbaImage {
    let png = render_page_png(path, page, 72).unwrap().png_bytes;
    image::load_from_memory(&png).unwrap().to_rgba8()
}

/// Bounding box, in 0..1 page units, of the pixels accepted by `matches`.
fn bounds(img: &image::RgbaImage, matches: fn(&image::Rgba<u8>) -> bool) -> Option<[f32; 4]> {
    let (w, h) = (img.width() as f32, img.height() as f32);
    img.enumerate_pixels()
        .filter(|(_, _, px)| matches(px))
        .map(|(x, y, _)| [x as f32 / w, y as f32 / h, (x + 1) as f32 / w, (y + 1) as f32 / h])
        .reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
}

fn red(px: &image::Rgba<u8>) -> bool {
    px[0] > 200 && px[1] < 80 && px[2] < 80
}

fn dark(px: &image::Rgba<u8>) -> bool {
    px[0] < 100 && px[1] < 100 && px[2] < 100
}

/// Two pages below an intermediate node that owns their font, size, crop box and rotation.
fn write_nested_pdf(path: &Path) {
    let mut doc = Document::with_version("1.7");
    let (root, node) = (doc.new_object_id(), doc.new_object_id());
    let font = doc.add_object(dictionary! {
        "Type" => "Font", "Subtype" => "Type1", "BaseFont" => "Helvetica",
    });
    let fonts = doc.add_object(dictionary! { "F1" => font });
    let kids: Vec<Object> = (0..2)
        .map(|_| {
            let body = b"BT /F1 40 Tf 150 300 Td (HHHH) Tj ET".to_vec();
            let content = doc.add_object(Stream::new(dictionary! {}, body));
            doc.add_object(dictionary! {
                "Type" => "Page", "Parent" => node, "Contents" => content,
            })
            .into()
        })
        .collect();
    doc.objects.insert(
        node,
        dictionary! {
            "Type" => "Pages", "Parent" => root, "Kids" => kids, "Count" => 2, "Rotate" => 90,
            "Resources" => dictionary! { "Font" => fonts },
            "MediaBox" => vec![0.into(), 0.into(), 500.into(), 700.into()],
            "CropBox" => vec![100.into(), 200.into(), 400.into(), 600.into()],
        }
        .into(),
    );
    doc.objects.insert(
        root,
        dictionary! { "Type" => "Pages", "Kids" => vec![node.into()], "Count" => 2 }.into(),
    );
    let catalog = doc.add_object(dictionary! { "Type" => "Catalog", "Pages" => root });
    doc.trailer.set("Root", catalog);
    doc.save(path).unwrap();
}

#[test]
fn annotations_stay_where_they_were_drawn_on_rotated_pages() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("in.pdf");
    create_sample_text_pdf(&input, &["x"], true).unwrap();
    let expected = [0.2, 0.5, 0.6, 0.6];

    for rotate in [0, 90, 180, 270] {
        for flatten in [false, true] {
            let out = dir.path().join(format!("{rotate}_{flatten}.pdf"));
            let mark = annotation(AnnotationKind::Highlight, 1, &[(0.2, 0.5), (0.6, 0.6)]);
            pdf_apply_edits(&input, &out, &edits(vec![keep(1, rotate)], vec![mark], flatten), true)
                .unwrap();
            let got = bounds(&render(&out, 1), red).expect("highlight visible");
            for (g, e) in got.iter().zip(expected) {
                assert!((g - e).abs() < 0.01, "rotate {rotate} flatten {flatten}: {got:?}");
            }

            // Text reads left to right on the displayed page, starting at the clicked point.
            let note = annotation(AnnotationKind::Text, 1, &[(0.3, 0.5)]);
            pdf_apply_edits(&input, &out, &edits(vec![keep(1, rotate)], vec![note], flatten), true)
                .unwrap();
            let img = render(&out, 1);
            let got = bounds(&img, red).expect("text visible");
            let width = (got[2] - got[0]) * img.width() as f32;
            let height = (got[3] - got[1]) * img.height() as f32;
            assert!(width > height * 4.0, "rotate {rotate} flatten {flatten}: {got:?}");
            assert!((got[0] - 0.3).abs() < 0.02 && (got[3] - 0.5).abs() < 0.02, "{got:?}");

            // Text written before a clockwise turn reads top to bottom.
            let mut turned = annotation(AnnotationKind::Text, 1, &[(0.5, 0.2)]);
            turned.rotation = 90;
            pdf_apply_edits(&input, &out, &edits(vec![keep(1, rotate)], vec![turned], flatten), true)
                .unwrap();
            let img = render(&out, 1);
            let got = bounds(&img, red).expect("turned text visible");
            let width = (got[2] - got[0]) * img.width() as f32;
            let height = (got[3] - got[1]) * img.height() as f32;
            assert!(height > width * 4.0, "rotate {rotate} flatten {flatten}: {got:?}");
            assert!((got[0] - 0.5).abs() < 0.02 && (got[1] - 0.2).abs() < 0.02, "{got:?}");
        }
    }
}

#[test]
fn pictures_keep_position_orientation_and_transparency() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("in.pdf");
    create_sample_text_pdf(&input, &["x"], true).unwrap();
    // Left half red, right half blue; bottom half transparent in the PNG.
    for (file, bottom_alpha) in [("p.png", 0), ("p.jpg", 255)] {
        let pixels = image::RgbaImage::from_fn(80, 40, |x, y| {
            let alpha = if y < 20 { 255 } else { bottom_alpha };
            if x < 40 { image::Rgba([255, 0, 0, alpha]) } else { image::Rgba([0, 0, 255, alpha]) }
        });
        let file = dir.path().join(file);
        let img = image::DynamicImage::ImageRgba8(pixels);
        if bottom_alpha == 0 { img.save(&file) } else { img.to_rgb8().save(&file) }.unwrap();
        let picture = load_picture(&file).unwrap();
        assert_eq!((picture.width, picture.height), (80, 40));

        for rotate in [0, 90, 180, 270] {
            for turned in [0, 90, 180, 270] {
                for flatten in [false, true] {
                    let out = dir.path().join("out.pdf");
                    let mut mark = annotation(AnnotationKind::Image, 1, &[(0.2, 0.4), (0.6, 0.6)]);
                    mark.image = Some(picture.data_url.clone());
                    mark.rotation = turned;
                    let plan = edits(vec![keep(1, rotate)], vec![mark], flatten);
                    pdf_apply_edits(&input, &out, &plan, true).unwrap();
                    let img = render(&out, 1);
                    // Point (u, v) of the picture, as displayed after turning it clockwise.
                    let at = |u: f32, v: f32| {
                        let (x, y) = match turned {
                            90 => (1.0 - v, u),
                            180 => (1.0 - u, 1.0 - v),
                            270 => (v, 1.0 - u),
                            _ => (u, v),
                        };
                        let px = (0.2 + 0.4 * x) * img.width() as f32;
                        let py = (0.4 + 0.2 * y) * img.height() as f32;
                        *img.get_pixel(px as u32, py as u32)
                    };
                    let case = format!("rotate {rotate} turned {turned} flatten {flatten}");
                    assert!(red(&at(0.25, 0.25)), "{case}");
                    assert!(at(0.75, 0.25)[2] > 200 && at(0.75, 0.25)[0] < 80, "{case}");
                    let below = at(0.25, 0.75);
                    assert_eq!(red(&below), bottom_alpha == 255, "{case}");
                    assert_eq!(below[1] > 200, bottom_alpha == 0, "{case}");
                }
            }
        }
    }
}

#[test]
fn printing_includes_unsaved_edits_and_leaves_the_file_alone() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("in.pdf");
    create_sample_text_pdf(&input, &["one", "two"], true).unwrap();
    let before = fs::read(&input).unwrap();
    let mark = annotation(AnnotationKind::Highlight, 1, &[(0.2, 0.5), (0.6, 0.6)]);
    let plan = edits(vec![keep(2, 90)], vec![mark], false);

    assert_eq!(print_open(pdf_edited_bytes(&input, &plan).unwrap()).unwrap(), 1);
    let page = image::load_from_memory(&print_page(1, 72).unwrap()).unwrap().to_rgba8();
    assert_eq!(page.dimensions(), (842, 595));
    assert!(bounds(&page, red).is_some());
    print_close().unwrap();
    assert!(print_page(1, 72).is_err());
    assert_eq!(fs::read(&input).unwrap(), before);
}

#[test]
fn page_plan_reorders_deletes_and_adds_blank_pages_without_touching_the_input() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("in.pdf");
    let out = dir.path().join("out.pdf");
    create_sample_text_pdf(&input, &["one", "two", "three"], true).unwrap();
    let before = fs::read(&input).unwrap();

    let blank = PagePlan { source: None, rotate: 0, width_pt: 300.0, height_pt: 200.0 };
    let mark = annotation(AnnotationKind::Highlight, 2, &[(0.2, 0.5), (0.6, 0.6)]);
    let plan = edits(vec![keep(3, 90), blank, keep(1, 0)], vec![mark], false);
    pdf_apply_edits(&input, &out, &plan, true).unwrap();

    let pages = pdf_info(&out).unwrap().pages;
    let sizes: Vec<_> = pages.iter().map(|p| (p.width_pt as i32, p.height_pt as i32)).collect();
    assert_eq!(sizes, [(842, 595), (300, 200), (595, 842)]);
    assert!(bounds(&render(&out, 1), dark).is_some());
    assert!(bounds(&render(&out, 2), dark).is_none());
    assert!(bounds(&render(&out, 2), red).is_some());
    assert_eq!(fs::read(&input).unwrap(), before);

    for bad in [vec![], vec![keep(4, 0)], vec![keep(1, 0), keep(1, 0)], vec![keep(1, 45)]] {
        assert!(pdf_apply_edits(&input, &input, &edits(bad, vec![], false), true).is_err());
    }
    assert_eq!(fs::read(&input).unwrap(), before);
}

#[test]
fn inherited_page_attributes_survive_edits() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("nested.pdf");
    write_nested_pdf(&input);
    let original = pdf_info(&input).unwrap().pages[0].clone();
    assert_eq!((original.width_pt, original.height_pt), (400.0, 300.0));
    let text = bounds(&render(&input, 1), dark).expect("text visible");

    let reordered = dir.path().join("reordered.pdf");
    pdf_reorder_pages(&input, &reordered, &[2, 1], true).unwrap();
    assert_eq!(bounds(&render(&reordered, 1), dark), Some(text));

    for flatten in [false, true] {
        let out = dir.path().join(format!("{flatten}.pdf"));
        let mark = annotation(AnnotationKind::Highlight, 1, &[(0.0, 0.8), (0.1, 0.9)]);
        let plan = edits(vec![keep(2, 0), keep(1, 0)], vec![mark], flatten);
        pdf_apply_edits(&input, &out, &plan, true).unwrap();
        let img = render(&out, 1);
        assert_eq!(bounds(&img, dark), Some(text), "flatten {flatten}");
        let got = bounds(&img, red).expect("highlight visible");
        assert!(got[0] < 0.01 && (got[1] - 0.8).abs() < 0.01, "{got:?}");
    }
}

#[test]
fn open_document_is_refreshed_after_a_save_and_never_locked() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("doc.pdf");
    create_sample_text_pdf(&path, &["one", "two"], true).unwrap();
    assert_eq!(pdf_open(&path).unwrap().page_count, 2);
    render_page_png(&path, 2, 72).unwrap();

    pdf_apply_edits(&path, &path, &edits(vec![keep(2, 90)], vec![], false), true).unwrap();
    assert_eq!(render_page_png(&path, 1, 72).unwrap().width_px, 842);
    assert!(render_page_png(&path, 2, 72).is_err());
    fs::remove_file(&path).expect("no file lock");
}
