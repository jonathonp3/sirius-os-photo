use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use exif::{Context, In, Reader as ExifReader, Tag};
use image::imageops::FilterType;
use image::metadata::Orientation;
use image::{
    DynamicImage, ExtendedColorType, ImageDecoder, ImageFormat, ImageReader, RgbImage, RgbaImage,
};
use little_exif::exif_tag::ExifTag;
use little_exif::ifd::ExifTagGroup;
use little_exif::metadata::Metadata;
use moxcms::{ColorProfile, DataColorSpace, Layout, TransformOptions};

pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "tif", "tiff", "bmp", "gif", "tga", "heic", "heif", "hif",
    "avif", "avis",
];

pub fn supported_image_format(extension: &str) -> Option<&'static str> {
    match extension.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => Some("JPEG"),
        "png" => Some("PNG"),
        "webp" => Some("WebP"),
        "tif" | "tiff" => Some("TIFF"),
        "bmp" => Some("BMP"),
        "gif" => Some("GIF"),
        "tga" => Some("TGA"),
        "heic" | "heif" | "hif" => Some("HEIC/HEIF"),
        "avif" | "avis" => Some("AVIF"),
        _ => None,
    }
}

pub fn is_image_path(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|extension| SUPPORTED_IMAGE_EXTENSIONS.contains(&extension.as_str()))
}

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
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
    pub preserve_metadata: bool,
    pub remove_gps: bool,
    pub crop: Option<CropRect>,
}

#[derive(Clone, Debug)]
pub struct ImageInfo {
    pub format: String,
    pub width: u32,
    pub height: u32,
    pub color: String,
    pub bits_per_pixel: u32,
    pub color_profile: Option<String>,
    pub embedded_icc_profile: Option<bool>,
    pub file_size: u64,
    pub exif: Vec<(String, String)>,
    pub orientation: Option<u8>,
    pub orientation_applied: bool,
    pub gps_present: bool,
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
    let mut decoder = reader
        .into_decoder()
        .map_err(|error| format!("could not create a decoder for {}: {error}", path.display()))?;
    let icc_profile = decoder.icc_profile().ok().flatten();
    let embedded_icc_profile = Some(
        icc_profile
            .as_ref()
            .is_some_and(|profile| !profile.is_empty()),
    );
    let mut image = DynamicImage::from_decoder(decoder)
        .map_err(|error| format!("could not decode {}: {error}", path.display()))?;
    let exif = read_exif_summary(path);
    let orientation =
        Orientation::from_exif(exif.orientation.unwrap_or(1)).unwrap_or(Orientation::NoTransforms);
    let orientation_applied = orientation != Orientation::NoTransforms;
    image.apply_orientation(orientation);
    let (image, color_profile) = apply_embedded_profile(image, icc_profile);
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
        color_profile,
        embedded_icc_profile,
        file_size,
        exif: exif.fields,
        orientation: exif.orientation,
        orientation_applied,
        gps_present: exif.gps_present,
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
    let exif = read_exif_summary(path);
    Ok(LoadedImage {
        image: DynamicImage::ImageRgba8(image),
        info: ImageInfo {
            format: format.to_string(),
            width,
            height,
            color: "Rgba8 (sRGB)".to_string(),
            bits_per_pixel: 32,
            color_profile: Some("decoded to sRGB".to_string()),
            embedded_icc_profile: None,
            file_size,
            exif: exif.fields,
            orientation: exif.orientation,
            orientation_applied: false,
            gps_present: exif.gps_present,
        },
    })
}

fn apply_embedded_profile(
    image: DynamicImage,
    icc_profile: Option<Vec<u8>>,
) -> (DynamicImage, Option<String>) {
    let Some(icc_profile) = icc_profile.filter(|profile| !profile.is_empty()) else {
        return (image, None);
    };
    match convert_icc_to_srgb(&image, &icc_profile) {
        Ok(converted) => (
            converted,
            Some("converted from embedded ICC profile to sRGB".to_string()),
        ),
        Err(error) => (
            image,
            Some(format!(
                "embedded ICC profile could not be converted ({error}); assuming sRGB"
            )),
        ),
    }
}

fn convert_icc_to_srgb(image: &DynamicImage, icc_profile: &[u8]) -> Result<DynamicImage, String> {
    let source = ColorProfile::new_from_slice(icc_profile)
        .map_err(|error| format!("invalid ICC profile: {error}"))?;
    if source.color_space != DataColorSpace::Rgb {
        return Err("unsupported non-RGB ICC color space".to_string());
    }
    let destination = ColorProfile::new_srgb();
    let has_alpha = image.color().has_alpha();
    let (source_layout, destination_layout) = if has_alpha {
        (Layout::Rgba, Layout::Rgba)
    } else {
        (Layout::Rgb, Layout::Rgb)
    };
    let transform = source
        .create_transform_8bit(
            source_layout,
            &destination,
            destination_layout,
            TransformOptions::default(),
        )
        .map_err(|error| format!("could not build color transform: {error}"))?;
    if has_alpha {
        let source_pixels = image.to_rgba8();
        let (width, height) = source_pixels.dimensions();
        let mut destination_pixels = vec![0u8; source_pixels.as_raw().len()];
        transform
            .transform(source_pixels.as_raw(), &mut destination_pixels)
            .map_err(|error| format!("could not convert colors: {error}"))?;
        let converted = RgbaImage::from_raw(width, height, destination_pixels)
            .ok_or_else(|| "converted image has invalid dimensions".to_string())?;
        Ok(DynamicImage::ImageRgba8(converted))
    } else {
        let source_pixels = image.to_rgb8();
        let (width, height) = source_pixels.dimensions();
        let mut destination_pixels = vec![0u8; source_pixels.as_raw().len()];
        transform
            .transform(source_pixels.as_raw(), &mut destination_pixels)
            .map_err(|error| format!("could not convert colors: {error}"))?;
        let converted = RgbImage::from_raw(width, height, destination_pixels)
            .ok_or_else(|| "converted image has invalid dimensions".to_string())?;
        Ok(DynamicImage::ImageRgb8(converted))
    }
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
    let image = prepare_image(source, options)?;
    save_prepared_image(&image, source, target, options)
}

pub fn export_batch_item(
    source: &Path,
    directory: &Path,
    options: &ExportOptions,
    pattern: &str,
    index: usize,
) -> Result<PathBuf, String> {
    let image = prepare_image(source, options)?;
    let name = expand_filename_pattern(
        pattern,
        source,
        image.width(),
        image.height(),
        options.format,
        index,
    );
    let target = unique_path(directory, &name);
    save_prepared_image(&image, source, &target, options)?;
    Ok(target)
}

fn prepare_image(source: &Path, options: &ExportOptions) -> Result<DynamicImage, String> {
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
    if let Some(crop) = options.crop {
        image = apply_crop(&image, crop);
    }
    image = resize_image(image, options);
    Ok(image)
}

fn save_prepared_image(
    image: &DynamicImage,
    source: &Path,
    target: &Path,
    options: &ExportOptions,
) -> Result<(), String> {
    let temp = temp_path(target);
    let result = save_image(image, &temp, options.format, options.quality);
    if result.is_ok() && options.preserve_metadata && supports_metadata_output(options.format) {
        if let Err(error) = preserve_exif(source, &temp, options.remove_gps) {
            let _ = std::fs::remove_file(&temp);
            return Err(error);
        }
    }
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

pub fn expand_filename_pattern(
    pattern: &str,
    source: &Path,
    width: u32,
    height: u32,
    format: OutputFormat,
    index: usize,
) -> String {
    let stem = source
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("image");
    let extension = format.extension();
    let pattern = pattern.trim();
    let mut name = if pattern.is_empty() {
        format!("{stem}.{extension}")
    } else {
        pattern.to_string()
    };
    name = name
        .replace("{name}", stem)
        .replace("{width}", &width.to_string())
        .replace("{height}", &height.to_string())
        .replace("{index}", &(index + 1).to_string())
        .replace("{ext}", extension)
        .replace(['/', '\\'], "-");
    let known_extension = Path::new(&name)
        .extension()
        .and_then(|extension| extension.to_str())
        .and_then(OutputFormat::from_extension)
        .is_some();
    if !known_extension {
        name.push('.');
        name.push_str(extension);
    }
    name
}

pub fn unique_path(directory: &Path, name: &str) -> PathBuf {
    let candidate = directory.join(name);
    if candidate.symlink_metadata().is_err() {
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
        if candidate.symlink_metadata().is_err() {
            return candidate;
        }
        index += 1;
    }
}

pub fn apply_crop(image: &DynamicImage, crop: CropRect) -> DynamicImage {
    if crop.width == 0 || crop.height == 0 {
        return image.clone();
    }
    let x = crop.x.min(image.width().saturating_sub(1));
    let y = crop.y.min(image.height().saturating_sub(1));
    let width = crop.width.min(image.width() - x).max(1);
    let height = crop.height.min(image.height() - y).max(1);
    image.crop_imm(x, y, width, height)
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
    let extension = target
        .extension()
        .and_then(|extension| extension.to_str())
        .unwrap_or("img");
    let stem = target
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(name);
    target.with_file_name(format!(
        ".{stem}.auriga-tmp-{}.{extension}",
        std::process::id()
    ))
}

fn supports_metadata_output(format: OutputFormat) -> bool {
    !matches!(format, OutputFormat::Bmp)
}

fn preserve_exif(source: &Path, target: &Path, remove_gps: bool) -> Result<(), String> {
    let mut metadata = match Metadata::new_from_path(source) {
        Ok(metadata) => metadata,
        Err(_) => return Ok(()),
    };
    if metadata
        .get_ifds()
        .iter()
        .all(|ifd| ifd.get_tags().is_empty())
    {
        return Ok(());
    }
    metadata.set_tag(ExifTag::Orientation(vec![1]));
    if remove_gps {
        remove_gps_tags(&mut metadata);
    }
    metadata.write_to_file(target).map_err(|error| {
        format!(
            "could not preserve metadata on {}: {error}",
            target.display()
        )
    })
}

fn remove_gps_tags(metadata: &mut Metadata) {
    let gps_tags: Vec<u16> = metadata
        .get_ifds()
        .iter()
        .filter(|ifd| ifd.get_ifd_type() == ExifTagGroup::GPS)
        .flat_map(|ifd| ifd.get_tags().iter().map(ExifTag::as_u16))
        .collect();
    for tag in gps_tags {
        metadata.remove_tag_by_hex_group(tag, ExifTagGroup::GPS);
    }
    metadata.remove_tag_by_hex_group(0x8825, ExifTagGroup::GENERIC);
}

#[derive(Default)]
struct ExifSummary {
    orientation: Option<u8>,
    fields: Vec<(String, String)>,
    gps_present: bool,
}

fn read_exif_summary(path: &Path) -> ExifSummary {
    let Ok(file) = File::open(path) else {
        return ExifSummary::default();
    };
    let mut reader = BufReader::new(file);
    let Ok(exif) = ExifReader::new().read_from_container(&mut reader) else {
        return ExifSummary::default();
    };
    let orientation = exif
        .get_field(Tag::Orientation, In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        .and_then(|value| u8::try_from(value).ok());
    let gps_present = exif
        .fields()
        .any(|field| field.tag.context() == Context::Gps);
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
    let fields = tags
        .into_iter()
        .filter_map(|(tag, label)| {
            let field = exif.get_field(tag, In::PRIMARY)?;
            let value = clean_exif_text(field.display_value().with_unit(&exif).to_string());
            (!value.trim().is_empty()).then(|| (label.to_string(), value))
        })
        .collect();
    ExifSummary {
        orientation,
        fields,
        gps_present,
    }
}

fn clean_exif_text(value: String) -> String {
    let trimmed = value.trim();
    if trimmed.len() >= 2 && trimmed.starts_with('"') && trimmed.ends_with('"') {
        trimmed[1..trimmed.len() - 1].to_string()
    } else {
        value
    }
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
            preserve_metadata: false,
            remove_gps: false,
            crop: None,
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
            preserve_metadata: false,
            remove_gps: false,
            crop: None,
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
            preserve_metadata: false,
            remove_gps: false,
            crop: None,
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
            preserve_metadata: false,
            remove_gps: false,
            crop: None,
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

    #[cfg(unix)]
    #[test]
    fn unique_names_avoid_existing_symlinks() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-symlink-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        std::os::unix::fs::symlink("missing.jpg", directory.join("photo.jpg")).unwrap();
        assert_eq!(
            unique_path(&directory, "photo.jpg"),
            directory.join("photo-2.jpg")
        );
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn preserves_exif_and_resets_orientation() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-exif-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.jpg");
        let target = directory.join("output.png");
        image::RgbImage::from_pixel(80, 40, image::Rgb([10, 20, 30]))
            .save(&source)
            .unwrap();
        let mut metadata = Metadata::new();
        metadata.set_tag(ExifTag::ImageDescription(
            "Auriga metadata test".to_string(),
        ));
        metadata.set_tag(ExifTag::Orientation(vec![6]));
        metadata.write_to_file(&source).unwrap();

        let options = ExportOptions {
            width: None,
            height: None,
            keep_aspect: true,
            force_exact: false,
            fill_mode: FillMode::Stretch,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
            preserve_metadata: true,
            remove_gps: false,
            crop: None,
        };
        export_image(&source, &target, &options).unwrap();
        let metadata = Metadata::new_from_path(&target).unwrap();
        let tags: Vec<&ExifTag> = metadata
            .get_ifds()
            .iter()
            .flat_map(|ifd| ifd.get_tags().iter())
            .collect();
        assert!(tags.iter().any(|tag| {
            matches!(tag, ExifTag::ImageDescription(value) if value == "Auriga metadata test")
        }));
        assert!(
            tags.iter()
                .any(|tag| { matches!(tag, ExifTag::Orientation(value) if value == &vec![1]) })
        );

        let stripped = directory.join("stripped.png");
        let options = ExportOptions {
            preserve_metadata: false,
            ..options
        };
        export_image(&source, &stripped, &options).unwrap();
        if let Ok(stripped_metadata) = Metadata::new_from_path(&stripped) {
            assert!(
                stripped_metadata
                    .get_ifds()
                    .iter()
                    .all(|ifd| ifd.get_tags().is_empty())
            );
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn crop_limits_output_dimensions() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-crop-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        let target = directory.join("cropped.png");
        image::RgbImage::from_pixel(100, 50, image::Rgb([30, 60, 90]))
            .save(&source)
            .unwrap();
        let options = ExportOptions {
            width: None,
            height: None,
            keep_aspect: true,
            force_exact: false,
            fill_mode: FillMode::Stretch,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
            preserve_metadata: false,
            remove_gps: false,
            crop: Some(CropRect {
                x: 10,
                y: 5,
                width: 40,
                height: 20,
            }),
        };
        export_image(&source, &target, &options).unwrap();
        let exported = image::open(&target).unwrap();
        assert_eq!((exported.width(), exported.height()), (40, 20));
        let _ = std::fs::remove_dir_all(directory);
    }

    #[test]
    fn expands_batch_filename_patterns() {
        assert_eq!(
            expand_filename_pattern(
                "{name}-{width}x{height}-{index}.{ext}",
                Path::new("/tmp/photo.jpg"),
                500,
                375,
                OutputFormat::Jpeg,
                1,
            ),
            "photo-500x375-2.jpg"
        );
        assert_eq!(
            expand_filename_pattern(
                "{name}",
                Path::new("/tmp/photo.jpg"),
                500,
                375,
                OutputFormat::Png,
                0,
            ),
            "photo.png"
        );
        assert_eq!(
            expand_filename_pattern(
                "../{name}",
                Path::new("/tmp/photo.jpg"),
                500,
                375,
                OutputFormat::Jpeg,
                0,
            ),
            "..-photo.jpg"
        );
    }

    #[test]
    fn batch_export_uses_the_filename_pattern() {
        let directory = std::env::temp_dir().join(format!(
            "auriga-pattern-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&directory).unwrap();
        let source = directory.join("source.png");
        image::RgbImage::from_pixel(100, 50, image::Rgb([30, 60, 90]))
            .save(&source)
            .unwrap();
        let options = ExportOptions {
            width: Some(50),
            height: Some(50),
            keep_aspect: true,
            force_exact: true,
            fill_mode: FillMode::White,
            filter: Filter::Lanczos3,
            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            format: OutputFormat::Png,
            quality: 90,
            preserve_metadata: false,
            remove_gps: false,
            crop: None,
        };
        let target = export_batch_item(
            &source,
            &directory,
            &options,
            "{name}-{width}x{height}.{ext}",
            0,
        )
        .unwrap();
        assert_eq!(target.file_name().unwrap(), "source-50x50.png");
        assert!(target.is_file());
        let _ = std::fs::remove_dir_all(directory);
    }
}
