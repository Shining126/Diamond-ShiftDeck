use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use shiftdeck_core::converter::{
    convert_image, convert_video, inspect_video, ImageConvertOptions, ImageFormatOut,
    VideoConvertMode, VideoConvertOptions,
};
use shiftdeck_core::pdf::{
    images_to_pdf, pdf_info, pdf_merge, pdf_rotate, pdf_split_pages, pdf_to_images,
    save_annotations_to_pdf, ImagesToPdfMode, PdfAnnotationSet, PdfExportFormat, PdfExportOptions,
};

#[derive(Parser)]
#[command(
    name = "shiftdeck-cli",
    version,
    about = "Diamond ShiftDeck offline PDF, image, and video processing CLI"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliImageFormat {
    Png,
    Jpg,
    Webp,
    Bmp,
    Tiff,
    Ico,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliPdfImgFormat {
    Png,
    Jpg,
    Webp,
}

#[derive(Copy, Clone, ValueEnum)]
enum CliVideoMode {
    Gif,
    PngFrames,
    JpgFrames,
}

#[derive(Subcommand)]
enum Commands {
    /// Inspect PDF metadata and page geometry as JSON
    PdfInfo {
        input: PathBuf,
    },
    /// Merge multiple PDFs structurally (preserving text and vectors)
    PdfMerge {
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        overwrite: bool,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// Split a multi-page PDF into separate single-page PDFs (preserving text and vectors)
    PdfSplit {
        input: PathBuf,
        #[arg(short, long)]
        output_dir: PathBuf,
        #[arg(long)]
        overwrite: bool,
    },
    /// Rotate pages of a PDF structurally (90, 180, 270, -90)
    PdfRotate {
        input: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(short, long, allow_hyphen_values = true)]
        degrees: i32,
        /// Optional comma-separated 1-based page numbers (e.g. 1,3,5)
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        overwrite: bool,
    },
    /// Export PDF pages to PNG/JPG/WebP using PDFium
    PdfToPng {
        input: PathBuf,
        #[arg(short, long)]
        output_dir: PathBuf,
        #[arg(long, default_value_t = 150)]
        dpi: u32,
        #[arg(long, value_enum, default_value_t = CliPdfImgFormat::Png)]
        format: CliPdfImgFormat,
        #[arg(long, default_value_t = 90)]
        quality: u8,
        #[arg(long)]
        pages: Option<String>,
        #[arg(long)]
        overwrite: bool,
    },
    /// Convert an image with EXIF normalization and optional resize/optimization
    ImgConvert {
        input: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_enum, default_value_t = CliImageFormat::Png)]
        format: CliImageFormat,
        #[arg(long, default_value_t = 90)]
        quality: u8,
        #[arg(long)]
        max_width: Option<u32>,
        #[arg(long)]
        max_height: Option<u32>,
        #[arg(long)]
        optimize_png: bool,
        #[arg(long)]
        overwrite: bool,
    },
    /// Convert one or more images into a single PDF or separate PDFs
    ImgToPdf {
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        separate: bool,
        #[arg(long, default_value_t = 90)]
        quality: u8,
        #[arg(long)]
        overwrite: bool,
        #[arg(required = true)]
        inputs: Vec<PathBuf>,
    },
    /// Convert a video to an optimized GIF or PNG/JPG frames via FFmpeg
    VideoConvert {
        input: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long, value_enum, default_value_t = CliVideoMode::Gif)]
        mode: CliVideoMode,
        #[arg(long, default_value_t = 10.0)]
        fps: f32,
        #[arg(long)]
        max_width: Option<u32>,
        #[arg(long, default_value_t = 90)]
        quality: u8,
        #[arg(long)]
        start: Option<f64>,
        #[arg(long)]
        duration: Option<f64>,
        #[arg(long)]
        overwrite: bool,
    },
    /// Inspect video duration, dimensions, and safety warnings
    VideoInfo {
        input: PathBuf,
        #[arg(long, default_value_t = 10.0)]
        fps: f32,
    },
    /// Apply JSON vector annotations to a PDF
    PdfAnnotate {
        input: PathBuf,
        #[arg(short, long)]
        output: PathBuf,
        #[arg(long)]
        annotations_json: PathBuf,
        #[arg(long)]
        overwrite: bool,
    },
}

/// Reads the list of pages given on the command line.
fn parse_pages_arg(raw: Option<String>) -> Result<Option<Vec<u32>>, String> {
    match raw {
        None => Ok(None),
        Some(s) => {
            let mut out = Vec::new();
            for token in s.split(',') {
                let t = token.trim();
                if t.is_empty() {
                    continue;
                }
                let n: u32 = t
                    .parse()
                    .map_err(|_| format!("Numero pagina non valido: '{t}'"))?;
                out.push(n);
            }
            Ok(Some(out))
        }
    }
}

/// Runs the requested command.
fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    match cli.command {
        Commands::PdfInfo { input } => {
            let info = pdf_info(&input)?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Commands::PdfMerge {
            output,
            overwrite,
            inputs,
        } => {
            let written = pdf_merge(&inputs, &output, overwrite)?;
            println!("{}", written.display());
        }
        Commands::PdfSplit {
            input,
            output_dir,
            overwrite,
        } => {
            let written = pdf_split_pages(&input, &output_dir, None, overwrite)?;
            for path in written {
                println!("{}", path.display());
            }
        }
        Commands::PdfRotate {
            input,
            output,
            degrees,
            pages,
            overwrite,
        } => {
            let pages_vec = parse_pages_arg(pages)?;
            let written = pdf_rotate(&input, &output, degrees, pages_vec.as_deref(), overwrite)?;
            println!("{}", written.display());
        }
        Commands::PdfToPng {
            input,
            output_dir,
            dpi,
            format,
            quality,
            pages,
            overwrite,
        } => {
            let pages_vec = parse_pages_arg(pages)?;
            let fmt = match format {
                CliPdfImgFormat::Png => PdfExportFormat::Png,
                CliPdfImgFormat::Jpg => PdfExportFormat::Jpg,
                CliPdfImgFormat::Webp => PdfExportFormat::Webp,
            };
            let written = pdf_to_images(
                &input,
                &output_dir,
                &PdfExportOptions {
                    dpi,
                    format: fmt,
                    quality,
                    pages: pages_vec,
                    overwrite,
                },
                None,
            )?;
            for path in written {
                println!("{}", path.display());
            }
        }
        Commands::ImgConvert {
            input,
            output,
            format,
            quality,
            max_width,
            max_height,
            optimize_png,
            overwrite,
        } => {
            let fmt = match format {
                CliImageFormat::Png => ImageFormatOut::Png,
                CliImageFormat::Jpg => ImageFormatOut::Jpg,
                CliImageFormat::Webp => ImageFormatOut::Webp,
                CliImageFormat::Bmp => ImageFormatOut::Bmp,
                CliImageFormat::Tiff => ImageFormatOut::Tiff,
                CliImageFormat::Ico => ImageFormatOut::Ico,
            };
            let written = convert_image(
                &input,
                &output,
                &ImageConvertOptions {
                    format: fmt,
                    quality,
                    max_width,
                    max_height,
                    optimize_png,
                    overwrite,
                },
            )?;
            println!("{}", written.display());
        }
        Commands::ImgToPdf {
            output,
            separate,
            quality,
            overwrite,
            inputs,
        } => {
            let mode = if separate {
                ImagesToPdfMode::SeparatePdfs
            } else {
                ImagesToPdfMode::SinglePdf
            };
            let written = images_to_pdf(&inputs, &output, mode, quality, overwrite)?;
            for path in written {
                println!("{}", path.display());
            }
        }
        Commands::VideoConvert {
            input,
            output,
            mode,
            fps,
            max_width,
            quality,
            start,
            duration,
            overwrite,
        } => {
            let vmode = match mode {
                CliVideoMode::Gif => VideoConvertMode::Gif,
                CliVideoMode::PngFrames => VideoConvertMode::PngFrames,
                CliVideoMode::JpgFrames => VideoConvertMode::JpgFrames,
            };
            let written = convert_video(
                &input,
                &output,
                &VideoConvertOptions {
                    mode: vmode,
                    fps,
                    max_width,
                    quality,
                    start_seconds: start,
                    duration_seconds: duration,
                    max_frames: Some(500),
                    overwrite,
                },
                None,
            )?;
            for path in written {
                println!("{}", path.display());
            }
        }
        Commands::VideoInfo { input, fps } => {
            let info = inspect_video(&input, fps)?;
            println!("{}", serde_json::to_string_pretty(&info)?);
        }
        Commands::PdfAnnotate {
            input,
            output,
            annotations_json,
            overwrite,
        } => {
            let raw = std::fs::read(&annotations_json)?;
            let set: PdfAnnotationSet = serde_json::from_slice(&raw)?;
            let written = save_annotations_to_pdf(&input, &output, &set, overwrite)?;
            println!("{}", written.display());
        }
    }
    Ok(())
}

/// Prints errors and turns them into an exit code.
fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Errore: {err}");
            ExitCode::FAILURE
        }
    }
}
