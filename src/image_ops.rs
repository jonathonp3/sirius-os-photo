use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use exif::{In, Reader as ExifReader, Tag};
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{DynamicImage, ExtendedColorType, ImageFormat, ImageReader};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutputFormat {
    Jpeg,
    Png,
    WebP,
    Tiff,
    Bmp,
}

impl OutputFormat {
    pub const ALL: [Self; 5] = [Self::Jpeg, Self::Png, Self::WebP, Self::Tiff, Self::Bmp];

    pub fn label(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::Png => "PNG",
            Self::WebP => "WebP",
            Self::Tiff => "TIFF",
            Self::Bmp => "BMP",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::WebP => "webp",
            Self::Tiff => "tiff",
            Self::Bmp => "bmp",
        }
    }

    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "png" => Some(Self::Png),
            "webp" => Some(Self::WebP),
            "tif" | "tiff" => Some(Self::Tiff),
            "bmp" => Some(Self::Bmp),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Nearest,
    Triangle,
    CatmullRom,
    Lanczos3,
}

impl Filter {
    pub const ALL: [Self; 4] = [
        Self::Nearest,
        Self::Triangle,
        Self::CatmullRom,
        Self::Lanczos3,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Nearest => "Nearest",
            Self::Triangle => "Triangle",
            Self::CatmullRom => "Catmull-Rom",
            Self::Lanczos3 => "Lanczos3",
        }
    }

    fn image_filter(self) -> FilterType {
        match self {
            Self::Nearest => FilterType::Nearest,
            Self::Triangle => FilterType::Triangle,
            Self::CatmullRom => FilterType::CatmullRom,
            Self::Lanczos3 => FilterType::Lanczos3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillMode {
    Stretch,
    BlurredBackground,
    Crop,
    Black,
    White,
}

impl FillMode {
    pub const ALL: [Self; 5] = [
        Self::Stretch,
        Self::BlurredBackground,
        Self::Crop,
        Self::Black,
        Self::White,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Stretch => "Scale (stretch)",
            Self::BlurredBackground => "Blurred background",
            Self::Crop => "Crop to fill",
            Self::Black => "Fit + black background",
            Self::White => "Fit + white background",
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExportOptions {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub keep_aspect: bool,
    pub force_exact: bool,
    pub fill_mode: FillMode,
    pub filter: Filter,
    pub rotate_90: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    pub format: OutputFormat,
    pub quality: u8,
}

#[derive(Clone, Debug)]
pub struct ImageInfo {
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub color: String,
    pub bits_per_pixel: u32,
    pub file_size: u64,
    pub exif: Vec<(String, String)>,
}

pub struct LoadedImage {
    pub image: DynamicImage,
    pub info: ImageInfo,
}

pub fn load_image(path: &Path) -> Result<LoadedImage, String> {
    if is_heif_path(path) {
        return load_heif_image(path);
    }
    let reader = ImageReader::open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?
        .with_guessed_format()
        .map_err(|error| format!("could not detect the format of {}: {error}", path.display()))?;
    let format = reader
        .format()
        .map(format_label)
        .unwrap_or("Unknown")
        .to_string();
    let mut image = reader
        .decode()
        .map_err(|error| format!("could not decode {}: {error}", path.display()))?;
    let orientation = read_orientation(path);
    image.apply_orientation(orientation);
    let color = image.color();
    let file_size = std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    let info = ImageInfo {
        format,
        width: image.width(),
        height: image.height(),
        color: format!("{color:?}"),
        bits_per_pixel: u32::from(color.bytes_per_pixel()) * 8,
        file_size,
        exif: read_exif(path),
    };
    Ok(LoadedImage { image, info })
}

fn load_heif_image(path: &Path) -> Result<LoadedImage, String> {
    let bytes = std::fs::read(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let decoded = heifer::decode_srgb_rgba8(&bytes, &heifer::Options::default())
        .map_err(|error| format!("could not decode {}: {error}", path.display()))?;
    let width = decoded.width;
    let height = decoded.height;
    let rgba = decoded.data;
    let image = image::RgbaImage::from_raw(width, height, rgba).ok_or_else(|| {
        format!(
            "decoded image buffer for {} has unexpected dimensions",
            path.display()
        )
    })?;
    let format = if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| matches!(extension.to_ascii_lowercase().as_str(), "avif" | "avis"))
    {
        "AVIF"
    } else {
        "HEIC/HEIF"
    };
    let file_size = std::fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    Ok(LoadedImage {
        image: DynamicImage::ImageRgba8(image),
        info: ImageInfo {
            format: format.to_string(),
            width,
            height,
            color: "Rgba8 (sRGB)".to_string(),
            bits_per_pixel: 32,
            file_size,
            exif: Vec::new(),
        },
    })
}

fn is_heif_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|extension| {
            matches!(
                extension.as_str(),
                "heic" | "heif" | "hif" | "avif" | "avis"
            )
        })
}

pub fn export_image(source: &Path, target: &Path, options: &ExportOptions) -> Result<(), String> {
    let mut image = load_image(source)?.image;
    for _ in 0..(options.rotate_90 % 4) {
        image = image.rotate90();
    }
    if options.flip_h {
        image = image.fliph();
    }
    if options.flip_v {
        image = image.flipv();
    }
    image = resize_image(image, options);

    let temp = temp_path(target);
    let result = save_image(&image, &temp, options.format, options.quality);
    match result {
        Ok(()) => {
            std::fs::rename(&temp, target).map_err(|error| {
                let _ = std::fs::remove_file(&temp);
                format!("could not finish writing {}: {error}", target.display())
            })?;
            Ok(())
        }
        Err(error) => {
            let _ = std::fs::remove_file(&temp);
            Err(error)
        }
    }
}

pub fn unique_path(directory: &Path, name: &str) -> PathBuf {
    let candidate = directory.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    let extension = path.extension().and_then(|extension| extension.to_str());
    let mut index = 2u32;
    loop {
        let file_name = match extension {
            Some(extension) => format!("{stem}-{index}.{extension}"),
            None => format!("{stem}-{index}"),
        };
        let candidate = directory.join(file_name);
        if !candidate.exists() {
            return candidate;
        }
        index += 1;
    }
}

pub fn output_path(source: &Path, directory: &Path, format: OutputFormat) -> PathBuf {
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    unique_path(directory, &format!("{stem}.{}", format.extension()))
}

fn resize_image(image: DynamicImage, options: &ExportOptions) -> DynamicImage {
    let filter = options.filter.image_filter();
    match (options.width, options.height) {
        (Some(width), Some(height)) if width > 0 && height > 0 => {
            if options.force_exact {
                return match options.fill_mode {
                    FillMode::Stretch => image.resize_exact(width, height, filter),
                    FillMode::BlurredBackground => blur_fill(&image, width, height, filter),
                    FillMode::Crop => image.resize_to_fill(width, height, filter),
                    FillMode::Black => {
                        pad_fill(&image, width, height, filter, image::Rgba([0, 0, 0, 255]))
                    }
                    FillMode::White => pad_fill(
                        &image,
                        width,
                        height,
                        filter,
                        image::Rgba([255, 255, 255, 255]),
                    ),
                };
            }
            if options.keep_aspect {
                image.resize(width, height, filter)
            } else {
                image.resize_exact(width, height, filter)
            }
        }
        (Some(width), None) if width > 0 => {
            let height = ((width as f64) * image.height() as f64 / image.width().max(1) as f64)
                .round()
                .max(1.0) as u32;
            image.resize_exact(width, height, filter)
        }
        (None, Some(height)) if height > 0 => {
            let width = ((height as f64) * image.width() as f64 / image.height().max(1) as f64)
                .round()
                .max(1.0) as u32;
            image.resize_exact(width, height, filter)
        }
        _ => image,
    }
}

fn blur_fill(image: &DynamicImage, width: u32, height: u32, filter: FilterType) -> DynamicImage {
    let small = image.thumbnail(96, 96).to_rgb8();
    let background_source = DynamicImage::ImageRgb8(small).blur(12.0);
    let mut background = background_source
        .resize_to_fill(width, height, filter)
        .to_rgba8();
    let foreground = image.resize(width, height, filter).to_rgba8();
    let x = (i64::from(width) - i64::from(foreground.width())) / 2;
    let y = (i64::from(height) - i64::from(foreground.height())) / 2;
    image::imageops::overlay(&mut background, &foreground, x, y);
    DynamicImage::ImageRgba8(background)
}

fn pad_fill(
    image: &DynamicImage,
    width: u32,
    height: u32,
    filter: FilterType,
    color: image::Rgba<u8>,
) -> DynamicImage {
    let mut background = image::RgbaImage::from_pixel(width, height, color);
    let foreground = image.resize(width, height, filter).to_rgba8();
    let x = (i64::from(width) - i64::from(foreground.width())) / 2;
    let y = (i64::from(height) - i64::from(foreground.height())) / 2;
    image::imageops::overlay(&mut background, &foreground, x, y);
    DynamicImage::ImageRgba8(background)
}

fn save_image(
    image: &DynamicImage,
    path: &Path,
    format: OutputFormat,
    quality: u8,
) -> Result<(), String> {
    let result = match format {
        OutputFormat::Jpeg => {
            let mut file = File::create(path)
                .map_err(|error| format!("could not create {}: {error}", path.display()))?;
            let rgb = image.to_rgb8();
            let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(
                &mut file,
                quality.clamp(1, 100),
            );
            encoder.encode_image(&rgb)
        }
        OutputFormat::WebP => {
            let mut file = File::create(path)
                .map_err(|error| format!("could not create {}: {error}", path.display()))?;
            let rgba = image.to_rgba8();
            let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut file);
            encoder.encode(&rgba, rgba.width(), rgba.height(), ExtendedColorType::Rgba8)
        }
        OutputFormat::Png => image.save_with_format(path, ImageFormat::Png),
        OutputFormat::Tiff => image.save_with_format(path, ImageFormat::Tiff),
        OutputFormat::Bmp => image.save_with_format(path, ImageFormat::Bmp),
    };
    result.map_err(|error| format!("could not write {}: {error}", path.display()))
}

fn temp_path(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("image");
    target.with_file_name(format!(".{name}.auriga-tmp-{}", std::process::id()))
}

fn read_orientation(path: &Path) -> Orientation {
    let Ok(file) = File::open(path) else {
        return Orientation::NoTransforms;
    };
    let mut reader = BufReader::new(file);
    let Ok(exif) = ExifReader::new().read_from_container(&mut reader) else {
        return Orientation::NoTransforms;
    };
    let value = exif
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .unwrap_or(1) as u8;
    Orientation::from_exif(value).unwrap_or(Orientation::NoTransforms)
}

fn read_exif(path: &Path) -> Vec<(String, String)> {
    let Ok(file) = File::open(path) else {
        return Vec::new();
    };
    let mut reader = BufReader::new(file);
    let Ok(exif) = ExifReader::new().read_from_container(&mut reader) else {
        return Vec::new();
    };
    let tags = [
        (Tag::Make, "Camera make"),
        (Tag::Model, "Camera model"),
        (Tag::DateTimeOriginal, "Date taken"),
        (Tag::ExposureTime, "Exposure"),
        (Tag::FNumber, "Aperture"),
        (Tag::PhotographicSensitivity, "ISO"),
        (Tag::FocalLength, "Focal length"),
        (Tag::LensModel, "Lens"),
    ];
    tags.into_iter()
        .filter_map(|(tag, label)| {
            let field = exif.get_field(tag, In::PRIMARY)?;
            let value = field.display_value().with_unit(&exif).to_string();
            (!value.trim().is_empty()).then(|| (label.to_string(), value))
        })
        .collect()
}

fn format_label(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Png => "PNG",
        ImageFormat::WebP => "WebP",
        ImageFormat::Tiff => "TIFF",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Gif => "GIF",
        ImageFormat::Tga => "TGA",
        _ => "Image",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn output_formats_have_extensions() {
        assert_eq!(OutputFormat::Jpeg.extension(), "jpg");
        assert_eq!(OutputFormat::Png.extension(), "png");
        assert_eq!(OutputFormat::WebP.extension(), "webp");
        assert_eq!(OutputFormat::Tiff.extension(), "tiff");
        assert_eq!(OutputFormat::Bmp.extension(), "bmp");
        assert_eq!(
            OutputFormat::from_extension("JPG"),
            Some(OutputFormat::Jpeg)
        );
        assert_eq!(
            OutputFormat::from_extension("tif"),
            Some(OutputFormat::Tiff)
        );
        assert_eq!(OutputFormat::from_extension("nope"), None);
    }

    #[test]
    fn resizes_and_exports_an_image() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let target = directory.join("output.webp");
        let image = image::RgbImage::from_fn(40, 20, |x, y| {
            image::Rgb([(x * 6) as u8, (y * 12) as u8, 128])
        });
        image.save(&source).unwrap();

        let options = ExportOptions {
            width: Some(20),
            height: Some(20),
            keep_aspect: true,
            force_exact: false,
            fill_mode: FillMode::BlurredBackground,
            filter: Filter::Lanczos3,
            rotate_90: 1,
            flip_h: true,
            flip_v: false,
            format: OutputFormat::WebP,
            quality: 90,
        };
        export_image(&source, &target, &options).unwrap();
        let exported = image::open(&target).unwrap();
        assert_eq!((exported.width(), exported.height()), (10, 20));

        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn force_exact_blurred_output_is_canvas_sized() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-exact-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let target = directory.join("output.png");
        image::RgbImage::from_fn(100, 50, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 4) as u8, 90])
        })
        .save(&source)
        .unwrap();
        let options = ExportOptions {
            width: Some(64),
            height: Some(64),
            keep_aspect: true,
            force_exact: true,
            fill_mode: FillMode::BlurredBackground,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
        };
        export_image(&source, &target, &options).unwrap();
        let exported = image::open(&target).unwrap();
        assert_eq!((exported.width(), exported.height()), (64, 64));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn force_exact_stretch_output_is_canvas_sized() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-stretch-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let target = directory.join("output.png");
        image::RgbImage::from_fn(100, 50, |x, y| {
            image::Rgb([(x * 2) as u8, (y * 4) as u8, 90])
        })
        .save(&source)
        .unwrap();
        let options = ExportOptions {
            width: Some(64),
            height: Some(64),
            keep_aspect: true,
            force_exact: true,
            fill_mode: FillMode::Stretch,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
        };
        export_image(&source, &target, &options).unwrap();
        let exported = image::open(&target).unwrap();
        assert_eq!((exported.width(), exported.height()), (64, 64));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn white_padding_matches_the_album_art_workflow() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-pad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let target = directory.join("output.png");
        image::RgbImage::from_pixel(100, 50, image::Rgb([20, 40, 60]))
            .save(&source)
            .unwrap();
        let options = ExportOptions {
            width: Some(64),
            height: Some(64),
            keep_aspect: true,
            force_exact: true,
            fill_mode: FillMode::White,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
        };
        export_image(&source, &target, &options).unwrap();
        let exported = image::open(&target).unwrap().to_rgb8();
        assert_eq!((exported.width(), exported.height()), (64, 64));
        assert_eq!(exported.get_pixel(0, 0).0, [255, 255, 255]);
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn unique_names_avoid_collisions() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-unique-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(directory.join("photo.jpg"), b"first").unwrap();
        assert_eq!(
            unique_path(&directory, "photo.jpg"),
            directory.join("photo-2.jpg")
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
