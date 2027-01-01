use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

use gtk4::glib::ExitCode;
use serde_json::{Map, Value, json};

use crate::image_ops::{self, CropRect, ExportOptions, FillMode, Filter, ImageInfo, OutputFormat};

const APP_NAME: &str = "auriga";
const JSON_RPC_VERSION: &str = "2.0";
const DEFAULT_PROTOCOL_VERSION: &str = "2025-06-18";
const DEFAULT_FILENAME_PATTERN: &str = "{name}.{ext}";
const DEFAULT_QUALITY: u8 = 90;

pub fn run_mcp() -> ExitCode {
    let stdin = std::io::stdin();
    let mut input = BufReader::new(stdin.lock());
    let stdout = std::io::stdout();
    let mut output = stdout.lock();
    let mut line = String::new();
    loop {
        line.clear();
        match input.read_line(&mut line) {
            Ok(0) => break,
            Ok(_) => {}
            Err(error) => {
                eprintln!("auriga mcp: could not read stdin: {error}");
                return ExitCode::FAILURE;
            }
        }
        if line.trim().is_empty() {
            continue;
        }
        let Some(response) = handle_mcp_line(&line) else {
            continue;
        };
        if writeln!(output, "{response}").is_err() || output.flush().is_err() {
            break;
        }
    }
    ExitCode::SUCCESS
}

fn handle_mcp_line(line: &str) -> Option<String> {
    let request: Value = match serde_json::from_str(line) {
        Ok(request) => request,
        Err(error) => {
            return Some(rpc_error(
                Value::Null,
                -32700,
                format!("parse error: {error}"),
            ));
        }
    };
    let id = request.get("id").cloned()?;
    let method = request.get("method").and_then(Value::as_str);
    let params = request.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        Some("initialize") => {
            let protocol_version = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(DEFAULT_PROTOCOL_VERSION)
                .to_string();
            Ok(json!({
                "protocolVersion": protocol_version,
                "capabilities": {
                    "tools": { "listChanged": false }
                },
                "serverInfo": {
                    "name": APP_NAME,
                    "version": env!("CARGO_PKG_VERSION")
                },
                "instructions": "Auriga's headless image pipeline. inspect_image reads metadata, list_images finds supported files, and process_images crops, resizes, rotates, flips, converts, and batch-exports without opening the GUI. Sources are never modified, existing outputs are never overwritten, and this process does not read or write Auriga's saved settings. It does not control or inspect a running Auriga window."
            }))
        }
        Some("ping") => Ok(json!({})),
        Some("server/discover") => Err((-32601, "Method not found".into())),
        Some("tools/list") => Ok(json!({ "tools": tool_definitions() })),
        Some("tools/call") => Ok(mcp_call_tool(&params)),
        Some(other) => Err((-32601, format!("unknown method `{other}`"))),
        None => Err((-32600, "missing method".into())),
    };
    Some(match result {
        Ok(result) => rpc_result(id, result),
        Err((code, message)) => rpc_error(id, code, message),
    })
}

fn rpc_result(id: Value, result: Value) -> String {
    json!({
        "jsonrpc": JSON_RPC_VERSION,
        "id": id,
        "result": result,
    })
    .to_string()
}

fn rpc_error(id: Value, code: i64, message: String) -> String {
    json!({
        "jsonrpc": JSON_RPC_VERSION,
        "id": id,
        "error": { "code": code, "message": message },
    })
    .to_string()
}

fn mcp_call_tool(params: &Value) -> Value {
    let Some(name) = params.get("name").and_then(Value::as_str) else {
        return tool_error("tools/call requires a tool name".into());
    };
    let arguments = params
        .get("arguments")
        .filter(|arguments| !arguments.is_null())
        .cloned()
        .unwrap_or_else(|| json!({}));
    if !arguments.is_object() {
        return tool_error("tool arguments must be a JSON object".into());
    }
    match call_tool(name, &arguments) {
        Ok(result) => tool_result(result),
        Err(message) => tool_error(message),
    }
}

fn call_tool(name: &str, arguments: &Value) -> Result<Value, String> {
    match name {
        "inspect_image" => tool_inspect_image(arguments),
        "list_images" => tool_list_images(arguments),
        "process_images" => tool_process_images(arguments),
        other => Err(format!("unknown tool `{other}`")),
    }
}

fn tool_result(value: Value) -> Value {
    let text = serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string());
    json!({
        "content": [{ "type": "text", "text": text }],
    })
}

fn tool_error(message: String) -> Value {
    json!({
        "content": [{ "type": "text", "text": message }],
        "isError": true,
    })
}

fn supported_extensions_text() -> String {
    image_ops::SUPPORTED_IMAGE_EXTENSIONS.join(", ")
}

fn tool_definitions() -> Value {
    let extensions = supported_extensions_text();
    json!([
        {
            "name": "inspect_image",
            "description": format!(
                "Inspect one or more image files with Auriga's decoder and EXIF reader. For each file, returns the decoded format, oriented width and height, color type, bits per pixel, file size, EXIF camera make/model, lens, date taken, exposure, aperture, ISO and focal length, EXIF orientation handling, GPS presence, and ICC/color-profile handling. Decode or extension failures are reported per file as `ok: false` with `error` instead of aborting the list. Supported extensions: {extensions}."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "paths": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "One or more image files to inspect. Paths may be relative to the MCP process working directory."
                    }
                },
                "required": ["paths"],
                "additionalProperties": false
            }
        },
        {
            "name": "list_images",
            "description": format!(
                "List supported image files under one directory. Non-recursive by default; set `recursive` to true to descend into subdirectories. Directory symlinks are not followed. Returns absolute paths with name, extension, format inferred from the extension, and file size, plus warnings for unreadable nested directories. Supported extensions: {extensions}."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "directory": {
                        "type": "string",
                        "description": "Directory to list. Must exist and be a directory."
                    },
                    "recursive": {
                        "type": "boolean",
                        "default": false,
                        "description": "Descend into subdirectories. Defaults to false."
                    }
                },
                "required": ["directory"],
                "additionalProperties": false
            }
        },
        {
            "name": "process_images",
            "description": format!(
                "Crop, resize, rotate, flip, convert, and batch-export one or more input files and/or directories into an output directory using Auriga's image pipeline. Input directories are non-recursive unless `recursive` is true. Sources are sorted by path and deduplicated; `{{index}}` is 1-based over that order. Sources are never modified and existing outputs are never overwritten (Auriga adds -2, -3, ...). Per-source failures are reported in `results`; exported dimensions and format are read back from each output file. Defaults: format jpeg, quality 90, filter lanczos3, no resize, keep_aspect true, force_exact false, fill_mode stretch, no rotation/flip/crop, preserve_metadata true, remove_gps false, filename_pattern `{{name}}.{{ext}}`. This tool does not read or write Auriga's saved settings and does not control the GUI. Supported input extensions: {extensions}."
            ),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "inputs": {
                        "type": "array",
                        "items": { "type": "string" },
                        "minItems": 1,
                        "description": "One or more image files and/or directories. Directories are expanded to supported image files; explicit files must use a supported extension."
                    },
                    "output_dir": {
                        "type": "string",
                        "description": "Directory to write exported files into. Created if missing. Existing files are never overwritten."
                    },
                    "recursive": {
                        "type": "boolean",
                        "default": false,
                        "description": "Expand input directories recursively. Defaults to false."
                    },
                    "filename_pattern": {
                        "type": "string",
                        "default": DEFAULT_FILENAME_PATTERN,
                        "description": "Output name pattern expanded like Auriga's batch export: {name}, {width}, {height}, {index}, {ext}. Defaults to {name}.{ext}. A known extension in the pattern is kept as written; use {ext} to match the selected format."
                    },
                    "format": {
                        "type": "string",
                        "enum": ["jpeg", "jpg", "png", "webp", "tiff", "tif", "bmp"],
                        "default": "jpeg",
                        "description": "Output format. Defaults to jpeg. WebP output is lossless."
                    },
                    "quality": {
                        "type": "integer",
                        "minimum": 1,
                        "maximum": 100,
                        "default": DEFAULT_QUALITY,
                        "description": "JPEG quality from 1 to 100. Defaults to 90. Ignored for non-JPEG output."
                    },
                    "filter": {
                        "type": "string",
                        "enum": ["nearest", "triangle", "catmull_rom", "lanczos3"],
                        "default": "lanczos3",
                        "description": "Resampling filter. Defaults to lanczos3. Case-insensitive; hyphens and spaces are treated as underscores."
                    },
                    "width": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Output width in pixels. Omit for no width constraint."
                    },
                    "height": {
                        "type": "integer",
                        "minimum": 1,
                        "description": "Output height in pixels. Omit for no height constraint."
                    },
                    "keep_aspect": {
                        "type": "boolean",
                        "default": true,
                        "description": "When width and height are both given and force_exact is false, fit inside the box instead of stretching. Defaults to true."
                    },
                    "force_exact": {
                        "type": "boolean",
                        "default": false,
                        "description": "When true and both width and height are given, output exactly width x height using fill_mode. Defaults to false; it has no effect without both dimensions."
                    },
                    "fill_mode": {
                        "type": "string",
                        "enum": ["stretch", "blurred_background", "crop", "black", "white"],
                        "default": "stretch",
                        "description": "Exact-size fill mode used when force_exact is true and both dimensions are given: stretch, blurred_background, crop (crop to fill), black (fit + black background), or white (fit + white background). Defaults to stretch. Case-insensitive; hyphens and spaces are treated as underscores."
                    },
                    "crop": {
                        "type": "object",
                        "properties": {
                            "x": { "type": "integer", "minimum": 0, "default": 0 },
                            "y": { "type": "integer", "minimum": 0, "default": 0 },
                            "width": { "type": "integer", "minimum": 1 },
                            "height": { "type": "integer", "minimum": 1 }
                        },
                        "required": ["width", "height"],
                        "additionalProperties": false,
                        "description": "Crop rectangle in pixels, applied after rotation and flips and before resize. x and y default to 0. Out-of-bounds values are clamped to the image."
                    },
                    "rotate_90": {
                        "type": "integer",
                        "minimum": 0,
                        "maximum": 3,
                        "default": 0,
                        "description": "Number of clockwise 90-degree rotations (0-3). Defaults to 0."
                    },
                    "flip_h": {
                        "type": "boolean",
                        "default": false,
                        "description": "Flip horizontally after rotation. Defaults to false."
                    },
                    "flip_v": {
                        "type": "boolean",
                        "default": false,
                        "description": "Flip vertically after rotation. Defaults to false."
                    },
                    "preserve_metadata": {
                        "type": "boolean",
                        "default": true,
                        "description": "Preserve EXIF metadata in JPEG, PNG, WebP, and TIFF outputs. BMP cannot carry EXIF. Defaults to true."
                    },
                    "remove_gps": {
                        "type": "boolean",
                        "default": false,
                        "description": "Remove GPS EXIF fields. Only has an effect when preserve_metadata is true. Defaults to false."
                    }
                },
                "required": ["inputs", "output_dir"],
                "additionalProperties": false
            }
        }
    ])
}

fn reject_unknown_keys(
    object: &Map<String, Value>,
    allowed: &[&str],
    context: &str,
) -> Result<(), String> {
    if let Some(key) = object.keys().find(|key| !allowed.contains(&key.as_str())) {
        return Err(format!("unknown argument `{key}` in {context}"));
    }
    Ok(())
}

fn optional_string(object: &Map<String, Value>, name: &str) -> Result<Option<String>, String> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) => Ok(Some(value.clone())),
        Some(_) => Err(format!("`{name}` must be a string")),
    }
}

fn required_nonempty_string(object: &Map<String, Value>, name: &str) -> Result<String, String> {
    let value = optional_string(object, name)?.ok_or_else(|| format!("`{name}` is required"))?;
    if value.trim().is_empty() {
        return Err(format!("`{name}` must not be empty"));
    }
    Ok(value)
}

fn optional_bool(object: &Map<String, Value>, name: &str, default: bool) -> Result<bool, String> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Bool(value)) => Ok(*value),
        Some(_) => Err(format!("`{name}` must be a boolean")),
    }
}

fn optional_integer(object: &Map<String, Value>, name: &str) -> Result<Option<u64>, String> {
    optional_integer_named(object, name, name)
}

fn optional_integer_named(
    object: &Map<String, Value>,
    name: &str,
    label: &str,
) -> Result<Option<u64>, String> {
    match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => value
            .as_u64()
            .map(Some)
            .ok_or_else(|| format!("`{label}` must be a non-negative integer")),
    }
}

fn string_array(object: &Map<String, Value>, name: &str) -> Result<Vec<String>, String> {
    let Some(value) = object.get(name) else {
        return Err(format!("`{name}` is required"));
    };
    let Value::Array(items) = value else {
        return Err(format!("`{name}` must be an array of strings"));
    };
    if items.is_empty() {
        return Err(format!("`{name}` must contain at least one path"));
    }
    let mut result = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        let Some(text) = item.as_str() else {
            return Err(format!("`{name}[{index}]` must be a string"));
        };
        if text.trim().is_empty() {
            return Err(format!("`{name}[{index}]` must not be empty"));
        }
        result.push(text.to_string());
    }
    Ok(result)
}

fn parse_dimension(object: &Map<String, Value>, name: &str) -> Result<Option<u32>, String> {
    match optional_integer(object, name)? {
        None => Ok(None),
        Some(value) => {
            if value == 0 {
                return Err(format!("`{name}` must be at least 1"));
            }
            u32::try_from(value)
                .map(Some)
                .map_err(|_| format!("`{name}` is too large"))
        }
    }
}

fn parse_filter(value: &str) -> Result<Filter, String> {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "nearest" => Ok(Filter::Nearest),
        "triangle" => Ok(Filter::Triangle),
        "catmull_rom" | "catmullrom" => Ok(Filter::CatmullRom),
        "lanczos3" => Ok(Filter::Lanczos3),
        _ => Err(format!(
            "unsupported filter `{value}`; use nearest, triangle, catmull_rom, or lanczos3"
        )),
    }
}

fn parse_fill_mode(value: &str) -> Result<FillMode, String> {
    match value
        .trim()
        .to_ascii_lowercase()
        .replace(['-', ' '], "_")
        .as_str()
    {
        "stretch" => Ok(FillMode::Stretch),
        "blurred_background" => Ok(FillMode::BlurredBackground),
        "crop" | "crop_to_fill" => Ok(FillMode::Crop),
        "black" => Ok(FillMode::Black),
        "white" => Ok(FillMode::White),
        _ => Err(format!(
            "unsupported fill_mode `{value}`; use stretch, blurred_background, crop, black, or white"
        )),
    }
}

fn parse_format(value: &str) -> Result<OutputFormat, String> {
    OutputFormat::from_extension(value.trim()).ok_or_else(|| {
        format!("unsupported output format `{value}`; use jpeg, png, webp, tiff, or bmp")
    })
}

fn parse_crop(object: &Map<String, Value>) -> Result<Option<CropRect>, String> {
    match object.get("crop") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(crop)) => {
            reject_unknown_keys(crop, &["x", "y", "width", "height"], "crop")?;
            let x = optional_integer_named(crop, "x", "crop.x")?
                .map(|value| u32::try_from(value).map_err(|_| "`crop.x` is too large".to_string()))
                .transpose()?
                .unwrap_or(0);
            let y = optional_integer_named(crop, "y", "crop.y")?
                .map(|value| u32::try_from(value).map_err(|_| "`crop.y` is too large".to_string()))
                .transpose()?
                .unwrap_or(0);
            let width = optional_integer_named(crop, "width", "crop.width")?
                .ok_or_else(|| "`crop.width` is required".to_string())?;
            let height = optional_integer_named(crop, "height", "crop.height")?
                .ok_or_else(|| "`crop.height` is required".to_string())?;
            if width == 0 || height == 0 {
                return Err("`crop.width` and `crop.height` must be at least 1".into());
            }
            Ok(Some(CropRect {
                x,
                y,
                width: u32::try_from(width).map_err(|_| "`crop.width` is too large".to_string())?,
                height: u32::try_from(height)
                    .map_err(|_| "`crop.height` is too large".to_string())?,
            }))
        }
        Some(_) => Err("`crop` must be an object with x, y, width, and height".into()),
    }
}

fn parse_export_options(object: &Map<String, Value>) -> Result<ExportOptions, String> {
    let format = match optional_string(object, "format")? {
        Some(value) => parse_format(&value)?,
        None => OutputFormat::Jpeg,
    };
    let quality = match optional_integer(object, "quality")? {
        None => DEFAULT_QUALITY,
        Some(value) if (1..=100).contains(&value) => value as u8,
        Some(_) => return Err("`quality` must be between 1 and 100".into()),
    };
    let filter = match optional_string(object, "filter")? {
        Some(value) => parse_filter(&value)?,
        None => Filter::Lanczos3,
    };
    let fill_mode = match optional_string(object, "fill_mode")? {
        Some(value) => parse_fill_mode(&value)?,
        None => FillMode::Stretch,
    };
    let rotate_90 = match optional_integer(object, "rotate_90")? {
        None => 0,
        Some(value) if value <= 3 => value as u8,
        Some(_) => return Err("`rotate_90` must be between 0 and 3".into()),
    };
    Ok(ExportOptions {
        width: parse_dimension(object, "width")?,
        height: parse_dimension(object, "height")?,
        keep_aspect: optional_bool(object, "keep_aspect", true)?,
        force_exact: optional_bool(object, "force_exact", false)?,
        fill_mode,
        filter,
        rotate_90,
        flip_h: optional_bool(object, "flip_h", false)?,
        flip_v: optional_bool(object, "flip_v", false)?,
        format,
        quality,
        preserve_metadata: optional_bool(object, "preserve_metadata", true)?,
        remove_gps: optional_bool(object, "remove_gps", false)?,
        crop: parse_crop(object)?,
    })
}

#[derive(Debug)]
struct ProcessRequest {
    inputs: Vec<PathBuf>,
    output_dir: PathBuf,
    recursive: bool,
    filename_pattern: String,
    options: ExportOptions,
}

fn parse_process_request(arguments: &Value) -> Result<ProcessRequest, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "tool arguments must be a JSON object".to_string())?;
    reject_unknown_keys(
        object,
        &[
            "inputs",
            "output_dir",
            "recursive",
            "filename_pattern",
            "format",
            "quality",
            "filter",
            "width",
            "height",
            "keep_aspect",
            "force_exact",
            "fill_mode",
            "crop",
            "rotate_90",
            "flip_h",
            "flip_v",
            "preserve_metadata",
            "remove_gps",
        ],
        "process_images",
    )?;
    let inputs = string_array(object, "inputs")?
        .into_iter()
        .map(PathBuf::from)
        .collect();
    let output_dir = PathBuf::from(required_nonempty_string(object, "output_dir")?);
    let recursive = optional_bool(object, "recursive", false)?;
    let filename_pattern = match optional_string(object, "filename_pattern")? {
        Some(pattern) if !pattern.trim().is_empty() => pattern,
        _ => DEFAULT_FILENAME_PATTERN.to_string(),
    };
    let options = parse_export_options(object)?;
    Ok(ProcessRequest {
        inputs,
        output_dir,
        recursive,
        filename_pattern,
        options,
    })
}

fn parse_inspect_request(arguments: &Value) -> Result<Vec<PathBuf>, String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "tool arguments must be a JSON object".to_string())?;
    reject_unknown_keys(object, &["paths"], "inspect_image")?;
    Ok(string_array(object, "paths")?
        .into_iter()
        .map(PathBuf::from)
        .collect())
}

fn parse_list_request(arguments: &Value) -> Result<(PathBuf, bool), String> {
    let object = arguments
        .as_object()
        .ok_or_else(|| "tool arguments must be a JSON object".to_string())?;
    reject_unknown_keys(object, &["directory", "recursive"], "list_images")?;
    let directory = PathBuf::from(required_nonempty_string(object, "directory")?);
    let recursive = optional_bool(object, "recursive", false)?;
    Ok((directory, recursive))
}

fn format_name(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Jpeg => "jpeg",
        OutputFormat::Png => "png",
        OutputFormat::WebP => "webp",
        OutputFormat::Tiff => "tiff",
        OutputFormat::Bmp => "bmp",
    }
}

fn filter_name(filter: Filter) -> &'static str {
    match filter {
        Filter::Nearest => "nearest",
        Filter::Triangle => "triangle",
        Filter::CatmullRom => "catmull_rom",
        Filter::Lanczos3 => "lanczos3",
    }
}

fn fill_mode_name(fill_mode: FillMode) -> &'static str {
    match fill_mode {
        FillMode::Stretch => "stretch",
        FillMode::BlurredBackground => "blurred_background",
        FillMode::Crop => "crop",
        FillMode::Black => "black",
        FillMode::White => "white",
    }
}

fn export_options_json(options: &ExportOptions) -> Value {
    json!({
        "format": format_name(options.format),
        "quality": options.quality,
        "filter": filter_name(options.filter),
        "width": options.width,
        "height": options.height,
        "keep_aspect": options.keep_aspect,
        "force_exact": options.force_exact,
        "fill_mode": fill_mode_name(options.fill_mode),
        "crop": options.crop.map(|crop| json!({
            "x": crop.x,
            "y": crop.y,
            "width": crop.width,
            "height": crop.height,
        })),
        "rotate_90": options.rotate_90,
        "flip_h": options.flip_h,
        "flip_v": options.flip_v,
        "preserve_metadata": options.preserve_metadata,
        "remove_gps": options.remove_gps,
    })
}

fn absolute_path(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .unwrap_or_else(|_| std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()))
}

fn display_path(path: &Path) -> String {
    absolute_path(path).display().to_string()
}

fn orientation_transform(value: u8) -> Option<&'static str> {
    match value {
        1 => Some("none"),
        2 => Some("flip horizontally"),
        3 => Some("rotate 180 degrees"),
        4 => Some("flip vertically"),
        5 => Some("rotate 90 degrees clockwise and flip horizontally"),
        6 => Some("rotate 90 degrees clockwise"),
        7 => Some("rotate 270 degrees clockwise and flip horizontally"),
        8 => Some("rotate 270 degrees clockwise"),
        _ => None,
    }
}

fn exif_field(info: &ImageInfo, label: &str) -> Value {
    info.exif
        .iter()
        .find(|(name, _)| name == label)
        .map(|(_, value)| Value::String(value.clone()))
        .unwrap_or(Value::Null)
}

fn inspect_one(path: &Path) -> Result<Value, String> {
    let metadata = fs::metadata(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("{} is not a regular file", path.display()));
    }
    if !image_ops::is_image_path(path) {
        return Err(format!(
            "unsupported image extension for {}; supported extensions: {}",
            path.display(),
            supported_extensions_text()
        ));
    }
    let info = image_ops::load_image(path)?.info;
    let exif = json!({
        "camera_make": exif_field(&info, "Camera make"),
        "camera_model": exif_field(&info, "Camera model"),
        "lens": exif_field(&info, "Lens"),
        "date_taken": exif_field(&info, "Date taken"),
        "exposure": exif_field(&info, "Exposure"),
        "aperture": exif_field(&info, "Aperture"),
        "iso": exif_field(&info, "ISO"),
        "focal_length": exif_field(&info, "Focal length"),
    });
    let transform = info.orientation.and_then(orientation_transform);
    Ok(json!({
        "path": display_path(path),
        "ok": true,
        "format": info.format,
        "width": info.width,
        "height": info.height,
        "color_type": info.color,
        "bits_per_pixel": info.bits_per_pixel,
        "file_size_bytes": info.file_size,
        "exif": exif,
        "orientation": {
            "exif_value": info.orientation,
            "transform": transform,
            "applied": info.orientation_applied,
        },
        "gps_present": info.gps_present,
        "color_profile": {
            "embedded_icc_profile": info.embedded_icc_profile,
            "handling": info.color_profile,
        },
    }))
}

fn tool_inspect_image(arguments: &Value) -> Result<Value, String> {
    let paths = parse_inspect_request(arguments)?;
    let mut images = Vec::with_capacity(paths.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    for path in &paths {
        match inspect_one(path) {
            Ok(value) => {
                succeeded += 1;
                images.push(value);
            }
            Err(error) => {
                failed += 1;
                images.push(json!({
                    "path": display_path(path),
                    "ok": false,
                    "error": error,
                }));
            }
        }
    }
    Ok(json!({
        "images": images,
        "total": paths.len(),
        "succeeded": succeeded,
        "failed": failed,
    }))
}

#[derive(Debug, Default)]
struct DirectoryScan {
    images: Vec<PathBuf>,
    warnings: Vec<String>,
}

fn scan_directory(directory: &Path, recursive: bool) -> Result<DirectoryScan, String> {
    let mut scan = DirectoryScan::default();
    scan_directory_into(directory, recursive, &mut scan, true)?;
    scan.images.sort();
    Ok(scan)
}

fn scan_directory_into(
    directory: &Path,
    recursive: bool,
    scan: &mut DirectoryScan,
    root: bool,
) -> Result<(), String> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            let message = format!("could not read directory {}: {error}", directory.display());
            if root {
                return Err(message);
            }
            scan.warnings.push(message);
            return Ok(());
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                scan.warnings.push(format!(
                    "could not read an entry in {}: {error}",
                    directory.display()
                ));
                continue;
            }
        };
        let path = entry.path();
        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                scan.warnings
                    .push(format!("could not inspect {}: {error}", path.display()));
                continue;
            }
        };
        if file_type.is_dir() {
            if recursive {
                if let Err(error) = scan_directory_into(&path, recursive, scan, false) {
                    scan.warnings.push(error);
                }
            }
        } else if (file_type.is_file() || file_type.is_symlink()) && image_ops::is_image_path(&path)
        {
            match fs::metadata(&path) {
                Ok(metadata) if metadata.is_file() => scan.images.push(path),
                Ok(_) => {}
                Err(error) => scan.warnings.push(format!(
                    "could not read metadata for {}: {error}",
                    path.display()
                )),
            }
        }
    }
    Ok(())
}

fn tool_list_images(arguments: &Value) -> Result<Value, String> {
    let (directory, recursive) = parse_list_request(arguments)?;
    let metadata = fs::metadata(&directory)
        .map_err(|error| format!("could not read {}: {error}", directory.display()))?;
    if !metadata.is_dir() {
        return Err(format!("{} is not a directory", directory.display()));
    }
    let root = absolute_path(&directory);
    let scan = scan_directory(&root, recursive)?;
    let mut warnings = scan.warnings;
    let mut images = Vec::with_capacity(scan.images.len());
    for path in scan.images {
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => {
                warnings.push(format!(
                    "could not read metadata for {}: {error}",
                    path.display()
                ));
                continue;
            }
        };
        let extension = path
            .extension()
            .and_then(|extension| extension.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        let format = image_ops::supported_image_format(&extension).unwrap_or("Image");
        images.push(json!({
            "path": path.display().to_string(),
            "name": path.file_name().and_then(|name| name.to_str()).unwrap_or(""),
            "extension": extension,
            "format": format,
            "file_size_bytes": metadata.len(),
        }));
    }
    Ok(json!({
        "directory": root.display().to_string(),
        "recursive": recursive,
        "count": images.len(),
        "images": images,
        "warnings": warnings,
        "supported_extensions": image_ops::SUPPORTED_IMAGE_EXTENSIONS,
    }))
}

#[derive(Debug)]
struct InputIssue {
    input: String,
    error: String,
}

#[derive(Debug)]
struct ResolvedInputs {
    sources: Vec<PathBuf>,
    input_errors: Vec<InputIssue>,
    warnings: Vec<String>,
}

fn resolve_inputs(inputs: &[PathBuf], recursive: bool) -> ResolvedInputs {
    let mut sources = Vec::new();
    let mut input_errors = Vec::new();
    let mut warnings = Vec::new();
    for input in inputs {
        let display = input.display().to_string();
        let metadata = match fs::metadata(input) {
            Ok(metadata) => metadata,
            Err(error) => {
                input_errors.push(InputIssue {
                    input: display,
                    error: format!("could not read input: {error}"),
                });
                continue;
            }
        };
        if metadata.is_dir() {
            let root = absolute_path(input);
            match scan_directory(&root, recursive) {
                Ok(mut scan) => {
                    sources.append(&mut scan.images);
                    warnings.append(&mut scan.warnings);
                }
                Err(error) => input_errors.push(InputIssue {
                    input: display,
                    error,
                }),
            }
        } else if metadata.is_file() {
            if image_ops::is_image_path(input) {
                sources.push(absolute_path(input));
            } else {
                input_errors.push(InputIssue {
                    input: display,
                    error: format!(
                        "unsupported image extension; supported extensions: {}",
                        supported_extensions_text()
                    ),
                });
            }
        } else {
            input_errors.push(InputIssue {
                input: display,
                error: "input is not a regular file or directory".into(),
            });
        }
    }
    sources.sort();
    let mut seen = HashSet::new();
    sources.retain(|source| {
        let identity = fs::canonicalize(source).unwrap_or_else(|_| source.clone());
        seen.insert(identity)
    });
    ResolvedInputs {
        sources,
        input_errors,
        warnings,
    }
}

fn prepare_output_directory(path: &Path) -> Result<PathBuf, String> {
    match fs::metadata(path) {
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!("output path {} is not a directory", path.display()));
        }
        Ok(_) => {}
        Err(_) => {
            fs::create_dir_all(path).map_err(|error| {
                format!(
                    "could not create output directory {}: {error}",
                    path.display()
                )
            })?;
        }
    }
    fs::canonicalize(path).map_err(|error| {
        format!(
            "could not resolve output directory {}: {error}",
            path.display()
        )
    })
}

fn tool_process_images(arguments: &Value) -> Result<Value, String> {
    let request = parse_process_request(arguments)?;
    let resolved = resolve_inputs(&request.inputs, request.recursive);
    if resolved.sources.is_empty() {
        let mut message = String::from("no processable images were found");
        if !resolved.input_errors.is_empty() {
            message.push_str(": ");
            message.push_str(
                &resolved
                    .input_errors
                    .iter()
                    .map(|issue| format!("{} ({})", issue.input, issue.error))
                    .collect::<Vec<_>>()
                    .join("; "),
            );
        }
        for warning in &resolved.warnings {
            message.push_str("; ");
            message.push_str(warning);
        }
        return Err(message);
    }
    let output_dir = prepare_output_directory(&request.output_dir)?;
    let mut results = Vec::with_capacity(resolved.sources.len());
    let mut succeeded = 0usize;
    let mut failed = 0usize;
    for (index, source) in resolved.sources.iter().enumerate() {
        let source_display = display_path(source);
        match image_ops::export_batch_item(
            source,
            &output_dir,
            &request.options,
            &request.filename_pattern,
            index,
        ) {
            Ok(target) => match image_ops::load_image(&target) {
                Ok(loaded) => {
                    succeeded += 1;
                    results.push(json!({
                        "index": index + 1,
                        "source": source_display,
                        "output": target.display().to_string(),
                        "width": loaded.info.width,
                        "height": loaded.info.height,
                        "format": loaded.info.format,
                    }));
                }
                Err(error) => {
                    failed += 1;
                    results.push(json!({
                        "index": index + 1,
                        "source": source_display,
                        "output": target.display().to_string(),
                        "error": format!("exported but could not read back the output: {error}"),
                    }));
                }
            },
            Err(error) => {
                failed += 1;
                results.push(json!({
                    "index": index + 1,
                    "source": source_display,
                    "error": error,
                }));
            }
        }
    }
    let input_errors = resolved
        .input_errors
        .iter()
        .map(|issue| json!({ "input": issue.input, "error": issue.error }))
        .collect::<Vec<_>>();
    Ok(json!({
        "output_dir": output_dir.display().to_string(),
        "filename_pattern": request.filename_pattern,
        "options": export_options_json(&request.options),
        "recursive": request.recursive,
        "total": resolved.sources.len(),
        "succeeded": succeeded,
        "failed": failed,
        "results": results,
        "input_errors": input_errors,
        "warnings": resolved.warnings,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "auriga-agent-{tag}-{}-{}",
                std::process::id(),
                TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mcp_request(method: &str, params: Value) -> Value {
        let request = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params,
        })
        .to_string();
        serde_json::from_str(&handle_mcp_line(&request).unwrap()).unwrap()
    }

    fn call_tool(name: &str, arguments: Value) -> Value {
        mcp_request(
            "tools/call",
            json!({ "name": name, "arguments": arguments }),
        )["result"]
            .clone()
    }

    fn tool_payload(result: &Value) -> Value {
        let text = result["content"][0]["text"].as_str().unwrap();
        serde_json::from_str(text).unwrap()
    }

    fn write_png(path: &Path, width: u32, height: u32) {
        image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x * 5) as u8, (y * 7) as u8, 64])
        })
        .save(path)
        .unwrap();
    }

    #[test]
    fn mcp_initialize_echoes_the_requested_protocol_version() {
        let response = mcp_request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "test", "version": "1" }
            }),
        );
        assert_eq!(response["result"]["protocolVersion"], "2025-11-25");
        assert_eq!(
            response["result"]["capabilities"]["tools"]["listChanged"],
            false
        );
        assert_eq!(response["result"]["serverInfo"]["name"], "auriga");
        assert!(
            response["result"]["instructions"]
                .as_str()
                .unwrap()
                .contains("headless")
        );
    }

    #[test]
    fn mcp_discover_probe_is_rejected_with_method_not_found() {
        let response = mcp_request("server/discover", json!({}));
        assert_eq!(response["error"]["code"], -32601);
        assert_eq!(response["id"], 1);
        assert!(response.get("result").is_none());
    }

    #[test]
    fn mcp_tools_list_has_explicit_schemas_and_no_output_schema() {
        let response = mcp_request("tools/list", json!({}));
        let tools = response["result"]["tools"].as_array().unwrap();
        let names = tools
            .iter()
            .filter_map(|tool| tool.get("name").and_then(Value::as_str))
            .collect::<Vec<_>>();
        for expected in ["inspect_image", "list_images", "process_images"] {
            assert!(names.contains(&expected), "missing tool {expected}");
        }
        for tool in tools {
            assert!(tool.get("outputSchema").is_none());
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["inputSchema"]["additionalProperties"], false);
            assert!(tool["inputSchema"]["properties"].is_object());
        }
        let process = tools
            .iter()
            .find(|tool| tool["name"] == "process_images")
            .unwrap();
        let required = process["inputSchema"]["required"].as_array().unwrap();
        assert!(required.iter().any(|value| value == "inputs"));
        assert!(required.iter().any(|value| value == "output_dir"));
        assert!(
            process["inputSchema"]["properties"]["format"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .any(|value| value == "jpeg")
        );
    }

    #[test]
    fn mcp_tool_errors_use_is_error_content() {
        let unknown = call_tool("missing_tool", json!({}));
        assert_eq!(unknown["isError"], true);
        assert_eq!(unknown["content"][0]["type"], "text");
        let invalid = call_tool("process_images", json!({ "inputs": [] }));
        assert_eq!(invalid["isError"], true);
        assert!(
            invalid["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("inputs")
        );
        let no_images = call_tool(
            "process_images",
            json!({ "inputs": ["/auriga/does/not/exist.png"], "output_dir": "/tmp" }),
        );
        assert_eq!(no_images["isError"], true);
        assert!(
            no_images["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("no processable images")
        );
    }

    #[test]
    fn mcp_notifications_are_ignored_and_bad_json_is_a_parse_error() {
        assert!(
            handle_mcp_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none()
        );
        let response: Value = serde_json::from_str(&handle_mcp_line("{").unwrap()).unwrap();
        assert_eq!(response["error"]["code"], -32700);
        assert!(response["id"].is_null());
    }

    #[test]
    fn process_request_defaults_match_auriga_defaults() {
        let request = parse_process_request(&json!({
            "inputs": ["photo.jpg"],
            "output_dir": "out"
        }))
        .unwrap();
        assert_eq!(request.filename_pattern, "{name}.{ext}");
        assert!(!request.recursive);
        assert_eq!(request.options.format, OutputFormat::Jpeg);
        assert_eq!(request.options.quality, DEFAULT_QUALITY);
        assert_eq!(request.options.filter, Filter::Lanczos3);
        assert_eq!(request.options.fill_mode, FillMode::Stretch);
        assert_eq!(request.options.width, None);
        assert_eq!(request.options.height, None);
        assert!(request.options.keep_aspect);
        assert!(!request.options.force_exact);
        assert_eq!(request.options.rotate_90, 0);
        assert!(!request.options.flip_h);
        assert!(!request.options.flip_v);
        assert!(request.options.preserve_metadata);
        assert!(!request.options.remove_gps);
        assert!(request.options.crop.is_none());
    }

    #[test]
    fn process_request_maps_every_option_to_export_options() {
        let request = parse_process_request(&json!({
            "inputs": ["photo.jpg"],
            "output_dir": "out",
            "recursive": true,
            "filename_pattern": "{name}-{index}.{ext}",
            "format": "png",
            "quality": 75,
            "filter": "catmull-rom",
            "width": 640,
            "height": 480,
            "keep_aspect": false,
            "force_exact": true,
            "fill_mode": "blurred-background",
            "crop": { "x": 1, "y": 2, "width": 30, "height": 40 },
            "rotate_90": 3,
            "flip_h": true,
            "flip_v": true,
            "preserve_metadata": false,
            "remove_gps": true
        }))
        .unwrap();
        assert!(request.recursive);
        assert_eq!(request.filename_pattern, "{name}-{index}.{ext}");
        assert_eq!(request.options.format, OutputFormat::Png);
        assert_eq!(request.options.quality, 75);
        assert_eq!(request.options.filter, Filter::CatmullRom);
        assert_eq!(request.options.width, Some(640));
        assert_eq!(request.options.height, Some(480));
        assert!(!request.options.keep_aspect);
        assert!(request.options.force_exact);
        assert_eq!(request.options.fill_mode, FillMode::BlurredBackground);
        assert_eq!(
            request.options.crop,
            Some(CropRect {
                x: 1,
                y: 2,
                width: 30,
                height: 40
            })
        );
        assert_eq!(request.options.rotate_90, 3);
        assert!(request.options.flip_h);
        assert!(request.options.flip_v);
        assert!(!request.options.preserve_metadata);
        assert!(request.options.remove_gps);
    }

    #[test]
    fn process_request_rejects_invalid_arguments() {
        let cases = [
            (json!({}), "inputs"),
            (json!({ "inputs": [], "output_dir": "out" }), "inputs"),
            (json!({ "inputs": ["a.png"] }), "output_dir"),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "unknown": true }),
                "unknown argument",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "format": "gif" }),
                "unsupported output format",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "quality": 0 }),
                "quality",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "quality": 101 }),
                "quality",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "filter": "cubic" }),
                "unsupported filter",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "fill_mode": "mirror" }),
                "unsupported fill_mode",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "rotate_90": 4 }),
                "rotate_90",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "width": 0 }),
                "width",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "keep_aspect": "yes" }),
                "keep_aspect",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "filename_pattern": 4 }),
                "filename_pattern",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "crop": { "width": 0, "height": 4 } }),
                "crop.width",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "crop": { "width": 4 } }),
                "crop.height",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "crop": { "width": 4, "height": 4, "z": 1 } }),
                "unknown argument",
            ),
            (
                json!({ "inputs": ["a.png"], "output_dir": "out", "crop": { "width": 4, "height": 4, "x": -1 } }),
                "crop.x",
            ),
        ];
        for (arguments, expected) in cases {
            let error = parse_process_request(&arguments).unwrap_err();
            assert!(
                error.contains(expected),
                "expected {expected:?} in error {error:?}"
            );
        }
    }

    #[test]
    fn filename_patterns_use_the_app_expansion() {
        let request = parse_process_request(&json!({
            "inputs": ["photo.jpg"],
            "output_dir": "out",
            "format": "jpeg",
            "filename_pattern": "{name}-{width}x{height}-{index}.{ext}"
        }))
        .unwrap();
        assert_eq!(
            image_ops::expand_filename_pattern(
                &request.filename_pattern,
                Path::new("/tmp/photo.png"),
                500,
                375,
                request.options.format,
                1
            ),
            "photo-500x375-2.jpg"
        );
    }

    #[test]
    fn supported_extensions_match_the_image_pipeline() {
        for extension in image_ops::SUPPORTED_IMAGE_EXTENSIONS {
            let path = PathBuf::from(format!("image.{extension}"));
            assert!(
                image_ops::is_image_path(&path),
                "{extension} should be supported"
            );
            assert!(image_ops::supported_image_format(extension).is_some());
        }
        assert!(image_ops::is_image_path(Path::new("IMAGE.JPEG")));
        assert!(!image_ops::is_image_path(Path::new("notes.txt")));
        assert!(!image_ops::is_image_path(Path::new("image")));
        assert_eq!(image_ops::supported_image_format("heic"), Some("HEIC/HEIF"));
        assert_eq!(image_ops::supported_image_format("AVIF"), Some("AVIF"));
        assert_eq!(image_ops::supported_image_format("txt"), None);
    }

    #[test]
    fn resolve_inputs_groups_files_and_directories() {
        let temp = TempDir::new("group");
        fs::write(temp.path().join("a.png"), b"a").unwrap();
        fs::write(temp.path().join("d.webp"), b"d").unwrap();
        fs::create_dir(temp.path().join("sub")).unwrap();
        fs::write(temp.path().join("sub/b.jpg"), b"b").unwrap();
        fs::write(temp.path().join("sub/notes.txt"), b"notes").unwrap();
        let root = fs::canonicalize(temp.path()).unwrap();

        let flat = resolve_inputs(&[temp.path().to_path_buf()], false);
        assert_eq!(flat.sources, vec![root.join("a.png"), root.join("d.webp")]);
        assert!(flat.input_errors.is_empty());

        let recursive = resolve_inputs(&[temp.path().to_path_buf()], true);
        assert_eq!(
            recursive.sources,
            vec![
                root.join("a.png"),
                root.join("d.webp"),
                root.join("sub/b.jpg")
            ]
        );

        let deduplicated = resolve_inputs(
            &[
                temp.path().join("a.png"),
                temp.path().to_path_buf(),
                temp.path().join("a.png"),
            ],
            false,
        );
        assert_eq!(
            deduplicated.sources,
            vec![root.join("a.png"), root.join("d.webp")]
        );

        let unsupported = resolve_inputs(&[temp.path().join("sub/notes.txt")], false);
        assert!(unsupported.sources.is_empty());
        assert_eq!(unsupported.input_errors.len(), 1);
        assert!(
            unsupported.input_errors[0]
                .error
                .contains("unsupported image extension")
        );

        let missing = resolve_inputs(&[temp.path().join("missing.png")], false);
        assert!(missing.sources.is_empty());
        assert_eq!(missing.input_errors.len(), 1);
    }

    #[test]
    fn list_images_reports_supported_files_and_metadata() {
        let temp = TempDir::new("list");
        fs::write(temp.path().join("a.png"), b"1234").unwrap();
        fs::write(temp.path().join("b.txt"), b"ignored").unwrap();
        fs::create_dir(temp.path().join("sub")).unwrap();
        fs::write(temp.path().join("sub/c.jpg"), b"123456").unwrap();

        let flat = tool_payload(&call_tool(
            "list_images",
            json!({ "directory": temp.path().to_string_lossy() }),
        ));
        assert_eq!(flat["count"], 1);
        assert_eq!(flat["recursive"], false);
        let first = &flat["images"][0];
        assert_eq!(first["name"], "a.png");
        assert_eq!(first["extension"], "png");
        assert_eq!(first["format"], "PNG");
        assert_eq!(first["file_size_bytes"], 4);
        assert!(first["path"].as_str().unwrap().ends_with("a.png"));
        assert!(flat["warnings"].as_array().unwrap().is_empty());

        let recursive = tool_payload(&call_tool(
            "list_images",
            json!({ "directory": temp.path().to_string_lossy(), "recursive": true }),
        ));
        assert_eq!(recursive["count"], 2);
        let names = recursive["images"]
            .as_array()
            .unwrap()
            .iter()
            .map(|image| image["name"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(names, vec!["a.png", "c.jpg"]);
    }

    #[test]
    fn inspect_image_reports_metadata_and_per_file_errors() {
        let temp = TempDir::new("inspect");
        let source = temp.path().join("source.png");
        write_png(&source, 40, 20);
        let broken = temp.path().join("broken.png");
        fs::write(&broken, b"not an image").unwrap();
        let missing = temp.path().join("missing.png");

        let result = call_tool(
            "inspect_image",
            json!({
                "paths": [
                    source.to_string_lossy(),
                    broken.to_string_lossy(),
                    missing.to_string_lossy()
                ]
            }),
        );
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["total"], 3);
        assert_eq!(payload["succeeded"], 1);
        assert_eq!(payload["failed"], 2);
        let image = &payload["images"][0];
        assert_eq!(image["ok"], true);
        assert_eq!(image["format"], "PNG");
        assert_eq!(image["width"], 40);
        assert_eq!(image["height"], 20);
        assert_eq!(image["color_type"], "Rgb8");
        assert_eq!(image["bits_per_pixel"], 24);
        assert_eq!(
            image["file_size_bytes"],
            fs::metadata(&source).unwrap().len()
        );
        assert_eq!(image["gps_present"], false);
        assert!(image["orientation"]["exif_value"].is_null());
        assert!(image["orientation"]["transform"].is_null());
        assert_eq!(image["orientation"]["applied"], false);
        assert!(image["exif"]["camera_make"].is_null());
        assert!(image["exif"]["lens"].is_null());
        assert_eq!(image["color_profile"]["embedded_icc_profile"], false);
        assert!(image["color_profile"]["handling"].is_null());
        assert_eq!(payload["images"][1]["ok"], false);
        assert!(!payload["images"][1]["error"].as_str().unwrap().is_empty());
        assert_eq!(payload["images"][2]["ok"], false);
        assert!(
            payload["images"][2]["error"]
                .as_str()
                .unwrap()
                .contains("could not read")
        );
    }

    #[test]
    fn inspect_image_reports_exif_orientation_and_gps() {
        let temp = TempDir::new("exif");
        let source = temp.path().join("rotated.jpg");
        image::RgbImage::from_pixel(80, 40, image::Rgb([10, 20, 30]))
            .save(&source)
            .unwrap();
        let mut metadata = little_exif::metadata::Metadata::new();
        metadata.set_tag(little_exif::exif_tag::ExifTag::Orientation(vec![6]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::Make("TestCam".to_string()));
        metadata.set_tag(little_exif::exif_tag::ExifTag::Model("Model X".to_string()));
        metadata.set_tag(little_exif::exif_tag::ExifTag::LensModel(
            "Lens Y".to_string(),
        ));
        metadata.set_tag(little_exif::exif_tag::ExifTag::DateTimeOriginal(
            "2024:01:02 03:04:05".to_string(),
        ));
        metadata.set_tag(little_exif::exif_tag::ExifTag::ExposureTime(vec![
            little_exif::rational::uR64 {
                nominator: 1,
                denominator: 125,
            },
        ]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::FNumber(vec![
            little_exif::rational::uR64 {
                nominator: 28,
                denominator: 10,
            },
        ]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::ISO(vec![200]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::FocalLength(vec![
            little_exif::rational::uR64 {
                nominator: 50,
                denominator: 1,
            },
        ]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::GPSLatitude(vec![
            little_exif::rational::uR64::from(10u32),
            little_exif::rational::uR64::from(0u32),
            little_exif::rational::uR64::from(0u32),
        ]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::GPSLatitudeRef(
            "N".to_string(),
        ));
        metadata.write_to_file(&source).unwrap();

        let result = call_tool(
            "inspect_image",
            json!({ "paths": [source.to_string_lossy()] }),
        );
        let payload = tool_payload(&result);
        let image = &payload["images"][0];
        assert_eq!(image["ok"], true);
        assert_eq!(image["width"], 40);
        assert_eq!(image["height"], 80);
        assert_eq!(image["orientation"]["exif_value"], 6);
        assert_eq!(
            image["orientation"]["transform"],
            "rotate 90 degrees clockwise"
        );
        assert_eq!(image["orientation"]["applied"], true);
        assert_eq!(image["gps_present"], true);
        assert_eq!(image["exif"]["camera_make"], "TestCam");
        assert_eq!(image["exif"]["camera_model"], "Model X");
        assert_eq!(image["exif"]["lens"], "Lens Y");
        assert!(
            image["exif"]["date_taken"]
                .as_str()
                .unwrap()
                .contains("2024-01-02")
        );
        assert!(
            image["exif"]["exposure"]
                .as_str()
                .unwrap()
                .contains("1/125")
        );
        assert!(image["exif"]["aperture"].as_str().unwrap().contains("2.8"));
        assert_eq!(image["exif"]["iso"], "200");
        assert!(
            image["exif"]["focal_length"]
                .as_str()
                .unwrap()
                .contains("50")
        );
    }

    #[test]
    fn process_images_preserves_exif_and_can_remove_gps() {
        let temp = TempDir::new("metadata");
        let source = temp.path().join("gps.jpg");
        image::RgbImage::from_pixel(80, 40, image::Rgb([10, 20, 30]))
            .save(&source)
            .unwrap();
        let mut metadata = little_exif::metadata::Metadata::new();
        metadata.set_tag(little_exif::exif_tag::ExifTag::Orientation(vec![6]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::Make("TestCam".to_string()));
        metadata.set_tag(little_exif::exif_tag::ExifTag::GPSLatitude(vec![
            little_exif::rational::uR64::from(10u32),
            little_exif::rational::uR64::from(0u32),
            little_exif::rational::uR64::from(0u32),
        ]));
        metadata.set_tag(little_exif::exif_tag::ExifTag::GPSLatitudeRef(
            "N".to_string(),
        ));
        metadata.write_to_file(&source).unwrap();

        let result = call_tool(
            "process_images",
            json!({
                "inputs": [source.to_string_lossy()],
                "output_dir": temp.path().join("out").to_string_lossy(),
                "format": "jpeg",
                "filename_pattern": "clean.{ext}",
                "preserve_metadata": true,
                "remove_gps": true
            }),
        );
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["succeeded"], 1);
        let output = PathBuf::from(payload["results"][0]["output"].as_str().unwrap());
        assert_eq!(output.file_name().unwrap().to_str().unwrap(), "clean.jpg");
        let info = image_ops::load_image(&output).unwrap().info;
        assert!(!info.gps_present);
        assert_eq!(
            info.exif
                .iter()
                .find(|(label, _)| label == "Camera make")
                .map(|(_, value)| value.as_str()),
            Some("TestCam")
        );
        assert_eq!(info.orientation, Some(1));
        assert_eq!((info.width, info.height), (40, 80));
    }

    #[test]
    fn process_images_exports_generated_images_without_overwriting_sources() {
        let temp = TempDir::new("process");
        let source = temp.path().join("source.png");
        write_png(&source, 40, 20);
        let original = fs::read(&source).unwrap();
        let arguments = json!({
            "inputs": [source.to_string_lossy()],
            "output_dir": temp.path().join("out").to_string_lossy(),
            "format": "png",
            "width": 20,
            "height": 20,
            "force_exact": true,
            "fill_mode": "white",
            "filename_pattern": "{name}-{width}x{height}-{index}.{ext}",
            "preserve_metadata": false
        });
        let result = call_tool("process_images", arguments.clone());
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["total"], 1);
        assert_eq!(payload["succeeded"], 1);
        assert_eq!(payload["failed"], 0);
        assert_eq!(payload["options"]["format"], "png");
        assert_eq!(payload["options"]["fill_mode"], "white");
        let first = &payload["results"][0];
        assert_eq!(first["index"], 1);
        assert_eq!(first["width"], 20);
        assert_eq!(first["height"], 20);
        assert_eq!(first["format"], "PNG");
        let first_output = PathBuf::from(first["output"].as_str().unwrap());
        assert_eq!(
            first_output.file_name().unwrap().to_str().unwrap(),
            "source-20x20-1.png"
        );
        assert!(first_output.is_file());
        assert_eq!(fs::read(&source).unwrap(), original);
        let first_bytes = fs::read(&first_output).unwrap();

        let second = tool_payload(&call_tool("process_images", arguments));
        let second_output = PathBuf::from(second["results"][0]["output"].as_str().unwrap());
        assert_ne!(first_output, second_output);
        assert_eq!(
            second_output.file_name().unwrap().to_str().unwrap(),
            "source-20x20-1-2.png"
        );
        assert_eq!(fs::read(&first_output).unwrap(), first_bytes);
        assert_eq!(fs::read(&source).unwrap(), original);
    }

    #[test]
    fn process_images_applies_rotation_and_crop() {
        let temp = TempDir::new("transform");
        let source = temp.path().join("source.png");
        write_png(&source, 40, 20);
        let result = call_tool(
            "process_images",
            json!({
                "inputs": [source.to_string_lossy()],
                "output_dir": temp.path().join("out").to_string_lossy(),
                "format": "png",
                "rotate_90": 1,
                "crop": { "x": 2, "y": 4, "width": 10, "height": 15 },
                "preserve_metadata": false
            }),
        );
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["succeeded"], 1);
        assert_eq!(payload["results"][0]["width"], 10);
        assert_eq!(payload["results"][0]["height"], 15);
        let output = PathBuf::from(payload["results"][0]["output"].as_str().unwrap());
        assert_eq!(output.file_name().unwrap().to_str().unwrap(), "source.png");
    }

    #[test]
    fn process_images_does_not_overwrite_a_source_in_the_output_directory() {
        let temp = TempDir::new("same-dir");
        let source = temp.path().join("source.png");
        write_png(&source, 24, 16);
        let original = fs::read(&source).unwrap();
        let result = call_tool(
            "process_images",
            json!({
                "inputs": [source.to_string_lossy()],
                "output_dir": temp.path().to_string_lossy(),
                "format": "png",
                "preserve_metadata": false
            }),
        );
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["succeeded"], 1);
        let output = PathBuf::from(payload["results"][0]["output"].as_str().unwrap());
        assert_eq!(
            output.file_name().unwrap().to_str().unwrap(),
            "source-2.png"
        );
        assert_eq!(fs::read(&source).unwrap(), original);
    }

    #[test]
    fn process_images_reports_per_item_errors_and_continues() {
        let temp = TempDir::new("partial");
        let good = temp.path().join("good.png");
        write_png(&good, 12, 8);
        let bad = temp.path().join("bad.png");
        fs::write(&bad, b"not an image").unwrap();
        let result = call_tool(
            "process_images",
            json!({
                "inputs": [good.to_string_lossy(), bad.to_string_lossy()],
                "output_dir": temp.path().join("out").to_string_lossy(),
                "format": "png",
                "preserve_metadata": false
            }),
        );
        assert!(result.get("isError").is_none());
        let payload = tool_payload(&result);
        assert_eq!(payload["total"], 2);
        assert_eq!(payload["succeeded"], 1);
        assert_eq!(payload["failed"], 1);
        assert_eq!(
            payload["results"][0]["source"]
                .as_str()
                .unwrap()
                .ends_with("bad.png"),
            true
        );
        assert!(payload["results"][0]["error"].as_str().is_some());
        assert_eq!(
            payload["results"][1]["source"]
                .as_str()
                .unwrap()
                .ends_with("good.png"),
            true
        );
        assert!(payload["results"][1]["output"].as_str().is_some());
    }
}
