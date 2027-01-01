# Agent support

Auriga can run as a headless Model Context Protocol (MCP) stdio server. The
`auriga --mcp` mode uses the same decoder, ICC handling, EXIF reader, transforms,
filename expansion, and safe output naming as the GUI, without opening a window.

This first release is file-oriented. It does not inspect or control a running
Auriga window, and it exposes no control socket. A live-control bridge (for
example, a `SIRIUS_AGENT_SOCKET`-style endpoint) could later let agents inspect
the open image and change viewer controls; that is a follow-up, not part of this
release.

## Requirements

- A built or installed `auriga` executable. No display server is needed for
  `--mcp`; it exits before GTK application startup.
- Read access to the input images and write access to the output directory.
- The agent and Auriga run as the same user. This is a local stdio server, not a
  network service.
- No running Auriga window is required. Conversely, `--mcp` does not open,
  inspect, or synchronize with a GUI window.

## MCP server

Run Auriga in MCP mode instead of opening the window:

```bash
auriga --mcp
```

For an AppImage installation:

```bash
/path/to/Auriga-<version>.AppImage --mcp
```

Configure the Auriga executable with the single argument `--mcp` as a stdio MCP
server. The MCP server name is `auriga`; tools appear as
`mcp__auriga__<tool>` in hosts that use that convention.

The process uses newline-delimited JSON-RPC 2.0 on standard input/output:

- `initialize` echoes the requested `protocolVersion`, advertises
  `capabilities.tools`, and reports `serverInfo.name` as `auriga`.
- `tools/list` returns `{ "tools": [...] }` with explicit input schemas.
- `tools/call` returns a text content block containing pretty-printed JSON.
  Argument and runtime errors use `isError: true` with a readable message.
- `server/discover` is answered with JSON-RPC error `-32601` ("Method not
  found"), so clients such as DeepSeek Harness fall back promptly to the classic
  handshake.
- Tool definitions do not include `outputSchema`.
- Standard output is protocol traffic only. Diagnostics go to standard error.

The MCP process does not read or write `~/.config/auriga/state.json` or any other
persistent Auriga setting. Tool defaults are self-contained and match Auriga's
fresh defaults.

## Dependency on `image_ops`

The MCP mode lives in `src/agent.rs` and is only a protocol, validation, and
reporting layer. Decoding, EXIF reading, ICC conversion, transforms, resizing,
encoding, metadata preservation, filename pattern expansion, and safe unique
naming all come from `image_ops`. The MCP code calls `load_image`,
`export_batch_item`, `expand_filename_pattern`, `unique_path`, and the shared
supported-extension helpers directly instead of maintaining a second image
pipeline. Changes to Auriga's export semantics therefore apply to agent exports
as well.

## Supported files

Input extensions, shared by all tools and by Auriga's GUI file handling:

```text
jpg, jpeg, png, webp, tif, tiff, bmp, gif, tga, heic, heif, hif, avif, avis
```

HEIC/HEIF and AVIF inputs are decoded to sRGB by Auriga's HEIF loader. Output
formats are JPEG, PNG, WebP (lossless), TIFF, and BMP. GIF and TGA are input-only.
Explicit input files and `inspect_image` paths must use one of the input
extensions above, matching Auriga's own file filter.

## Tools

| Tool | Purpose |
| --- | --- |
| `inspect_image` | Decode one or more images and return dimensions, color, file, EXIF, orientation, GPS, and ICC status. |
| `list_images` | List supported image files under a directory, optionally recursively. |
| `process_images` | Crop, resize, rotate, flip, convert, and batch-export files and/or directories. |

A single-image conversion is just `process_images` with one input.

### `inspect_image`

Arguments:

| Argument | Type | Default | Behavior |
| --- | --- | --- | --- |
| `paths` | array of strings, at least one | required | Image files to inspect. Relative paths resolve against the MCP process working directory. |

Each file produces one entry. A successful entry contains:

| Field | Meaning |
| --- | --- |
| `path` | Absolute path (canonical when possible). |
| `ok` | `true` for a successful inspection. |
| `format` | Decoded format: JPEG, PNG, WebP, TIFF, BMP, GIF, TGA, HEIC/HEIF, or AVIF. |
| `width`, `height` | Image dimensions after EXIF orientation handling. |
| `color_type` | Decoded color type, for example `Rgb8` or `Rgba8`. |
| `bits_per_pixel` | Bits per pixel for the decoded color type. |
| `file_size_bytes` | Source file size. |
| `exif` | Object with `camera_make`, `camera_model`, `lens`, `date_taken`, `exposure`, `aperture`, `iso`, and `focal_length`. Missing fields are `null`. |
| `orientation` | `exif_value` (raw EXIF Orientation or `null`), `transform` (description or `null`), and `applied` (whether Auriga applied it while loading). |
| `gps_present` | `true` when EXIF contains any GPS-context fields. Coordinates are not returned. |
| `color_profile` | `embedded_icc_profile` (`true`, `false`, or `null` when the loader does not expose it) and `handling` (Auriga's ICC/sRGB handling message, or `null`). |

Orientation notes:

- Standard formats have their EXIF orientation applied by `load_image`, so
  `width` and `height` are the dimensions the GUI would show.
- HEIC/HEIF and AVIF pixels are already upright after the HEIF loader's
  container transforms. Any EXIF orientation value is reported, but `applied`
  is `false` because the loader does not rotate those pixels again.
- Invalid orientation values are reported in `exif_value` but do not produce a
  transform.

Inspection decodes the full image through Auriga's existing loader. Decode,
extension, and path failures are reported per file as
`{ "path": ..., "ok": false, "error": ... }`; they do not abort the other files.
The top level contains `images`, `total`, `succeeded`, and `failed`. Argument
shape errors use `tools/call`'s `isError`.

### `list_images`

Arguments:

| Argument | Type | Default | Behavior |
| --- | --- | --- | --- |
| `directory` | string | required | Existing directory to list. |
| `recursive` | boolean | `false` | Descend into subdirectories. |

The result contains `directory`, `recursive`, `count`, `images`, `warnings`, and
`supported_extensions`. Each `images` entry has `path`, `name`, `extension`
(lowercase), `format` inferred from the extension, and `file_size_bytes`.

Listing filters by the supported extension list and does not decode pixels.
Returned paths are absolute. Actual directory symlinks are not followed, so
recursive listing cannot loop; a symlink to an image file is included when it
resolves to a regular file. An unreadable root directory is a tool error.
Unreadable nested directories and unreadable entries are reported in `warnings`
while the rest of the listing continues.

### `process_images`

Arguments:

| Argument | Type | Default | Maps to |
| --- | --- | --- | --- |
| `inputs` | array of strings, at least one | required | Files and/or directories to process. |
| `output_dir` | string | required | Directory for exported files; created if missing. |
| `recursive` | boolean | `false` | Expand input directories recursively. |
| `filename_pattern` | string | `{name}.{ext}` | Batch filename pattern. |
| `format` | string | `jpeg` | `ExportOptions.format` (`jpeg`/`jpg`, `png`, `webp`, `tiff`/`tif`, `bmp`). |
| `quality` | integer 1-100 | `90` | `ExportOptions.quality`; JPEG only. |
| `filter` | string | `lanczos3` | `ExportOptions.filter` (`nearest`, `triangle`, `catmull_rom`, `lanczos3`). |
| `width` | integer >= 1 | unset | `ExportOptions.width`. |
| `height` | integer >= 1 | unset | `ExportOptions.height`. |
| `keep_aspect` | boolean | `true` | `ExportOptions.keep_aspect`. |
| `force_exact` | boolean | `false` | `ExportOptions.force_exact`. |
| `fill_mode` | string | `stretch` | `ExportOptions.fill_mode` (`stretch`, `blurred_background`, `crop`, `black`, `white`). |
| `crop` | object | unset | `ExportOptions.crop`; `width` and `height` are required, `x` and `y` default to 0. |
| `rotate_90` | integer 0-3 | `0` | `ExportOptions.rotate_90`; clockwise quarter turns. |
| `flip_h` | boolean | `false` | `ExportOptions.flip_h`. |
| `flip_v` | boolean | `false` | `ExportOptions.flip_v`. |
| `preserve_metadata` | boolean | `true` | `ExportOptions.preserve_metadata`. |
| `remove_gps` | boolean | `false` | `ExportOptions.remove_gps`. |

Filter and fill-mode names are case-insensitive; hyphens and spaces are treated
as underscores. `catmullrom` and `crop_to_fill` are also accepted.

The pipeline order is the same as the GUI export:

1. Load the source, apply EXIF orientation, and convert an embedded RGB ICC
   profile to sRGB.
2. Rotate by `rotate_90` clockwise quarter turns.
3. Flip horizontally, then vertically.
4. Apply `crop`, clamped to the rotated/flipped image bounds.
5. Resize.
6. Encode with the selected format and quality.
7. Preserve EXIF when requested, resetting the orientation tag to 1 and
   optionally removing GPS fields.

Resize behavior is exactly Auriga's `ExportOptions` behavior:

- Both dimensions and `force_exact: true`: output is exactly `width x height`
  using `fill_mode`.
- Both dimensions and `force_exact: false`: `keep_aspect: true` fits inside the
  box; `keep_aspect: false` stretches to the exact size.
- One dimension: the other is derived from the source aspect ratio.
- Neither dimension: no resize.

Fill modes apply only when `force_exact` is true and both dimensions are given:
`stretch` scales to the exact canvas, `blurred_background` places a fit image
over a blurred fill, `crop` crops to fill, and `black`/`white` center a fit image
on a solid canvas.

Metadata notes:

- `preserve_metadata` can carry EXIF into JPEG, PNG, WebP, and TIFF outputs. BMP
  cannot carry EXIF.
- `remove_gps` only has an effect when metadata is preserved.
- Orientation is reset to 1 on preserved metadata because Auriga has already
  applied it to the pixels.

Input handling:

- Explicit files must use a supported input extension.
- Directories are expanded non-recursively unless `recursive` is true.
- Sources are made absolute, sorted by path, and deduplicated by canonical
  identity before processing. `{index}` is 1-based in that final order.
- Input problems that prevent all processing are returned as a tool error. When
  at least one source is processable, input problems are listed in
  `input_errors` and the valid sources are still processed.
- Expansion completes before any output is written.

Output handling is sequential and continues after per-item failures. The result
contains `output_dir`, `filename_pattern`, an `options` echo, `recursive`,
`total`, `succeeded`, `failed`, `results`, `input_errors`, and `warnings`. Each
successful `results` entry has `index`, `source`, `output`, `width`, `height`,
and `format`; `width`, `height`, and `format` are read back from the exported
file. Failed entries have `index`, `source`, and `error`, plus `output` when a
file was written but could not be read back.

### Filename patterns and overwrite safety

Patterns use Auriga's existing batch expansion:

```text
{name}    source filename without extension
{width}   output width after crop/resize
{height}  output height after crop/resize
{index}   batch position starting at 1
{ext}     selected output extension
```

`/` and `\` in the pattern become `-`, so a pattern cannot create
subdirectories or escape `output_dir`. If the expanded name does not end in a
known output extension, the selected format's extension is appended. If it
already ends in a known extension, that extension is kept even when it differs
from `format`; use `{ext}` (the default) to keep them consistent.

Existing files are never overwritten. Auriga's `unique_path` adds `-2`, `-3`,
and so on; the check also treats a dangling symlink as an existing name.
Sources are read only and are never rewritten. Processing is sequential, so two
items in the same batch cannot claim the same output name. Do not run multiple
`process_images` calls against the same output directory concurrently if unique
names must be guaranteed under a race.

If `output_dir` already exists inside an input directory and recursive expansion
is enabled, existing files there are discovered as inputs because expansion
happens first. Prefer a separate output directory, or use non-recursive input
expansion.

## Direct protocol and GUI control

The stdio MCP server is the only agent interface in this release. It is
deliberately headless and stateless with respect to the GUI: it does not read
the current selection, transforms, or preview from a running window, and it does
not provide GUI automation or a control socket.

A future live-control endpoint (for example, `SIRIUS_AGENT_SOCKET`) would add
real value by exposing the open window's current image and controls. It is not
implemented here.
