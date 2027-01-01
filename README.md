# Sirius OS Photo — Auriga

**Auriga** is the native photo utility for Sirius OS. It previews and crops
photos, shows image and EXIF metadata, resizes and transforms images, and
converts batches to common output formats.

Auriga is a Rust GTK4 and libadwaita application, using the `image` crate for
decoding and encoding and `kamadak-exif` for camera metadata.

## Features

- Open single images, multiple images, or image folders
- Open Apple HEIC/HEIF and AVIF photos and convert them to other formats
- Preview the selected image with transparency support
- GNOME-style icon header, native main menu, and a Loupe-style empty state for opening or dropping photos
- Show format, dimensions, color type, bits per pixel, file size, and EXIF
  fields such as camera, lens, date, exposure, aperture, ISO, and focal length
- Convert embedded RGB ICC profiles to sRGB for consistent display and export
- Resize to explicit dimensions with optional aspect-ratio preservation
- Force exact output dimensions for album art with Scale (stretch), crop,
  blurred background, black, or white fill modes
- Choose Nearest, Triangle, Catmull-Rom, or Lanczos3 resampling
- Rotate 90° left/right or 180°, flip horizontally/vertically, and reset
- Crop by pixel coordinates or drag on the photo, with live preview and reset
- Batch export all loaded images in the background
- Batch progress bar and Cancel button
- Batch filename patterns with `{name}`, `{width}`, `{height}`, `{index}`, and
  `{ext}` placeholders
- Headless agent support through a stdio MCP server for inspecting, listing,
  converting, and batch-exporting images without opening a window
- Single-image export opens a Save dialog so the filename can be changed, for
  example to `folder.jpg`
- Remembers the last open and export folders in `~/.config/auriga/state.json`
- Remembers window size across launches
- Recent files and folders in the **Recent** menu
- Drag and drop images or folders onto the window
- Preserve EXIF metadata or strip it; optionally remove GPS location
- Settings window with persistent export defaults, theme, fullscreen behavior, and default image viewer control
- Custom GTK4 CSS theme file picker with persistent selection
- Native GNOME About window with version and project information
- Export to JPEG, PNG, WebP, TIFF, or BMP
- JPEG quality control
- Safe output naming: existing files are never overwritten
- EXIF orientation is applied when opening an image
- Hide all panels for a clean picture-only view
- Fullscreen mode with F11 and Escape
- Previous/next image navigation, Fit/100% zoom, and Ctrl+scroll zoom
- Print the current transformed/cropped image from the main menu or Ctrl+P

## Viewer mode

- **Hide panels** (header button, `F10`, or `H`) hides the header bar, image
  list, controls, and status bar so only the photo remains.
- Double-click the photo to hide or restore panels.
- **Fullscreen** or `F11` toggles fullscreen.
- `Escape` leaves fullscreen, or restores hidden panels when not fullscreen.
- **Left/Right** navigate between images while panels are hidden or in
  fullscreen. Header arrow buttons work at any time.
- The zoom-out, **Fit**, **100%**, and zoom-in buttons change zoom; **Ctrl+scroll** zooms in or out.

## Metadata and color

- **Preserve EXIF metadata** is enabled by default. JPEG, PNG, WebP, and TIFF
  outputs can carry EXIF metadata.
- **Remove GPS location** strips GPS EXIF fields from the exported file.
- BMP output cannot carry EXIF metadata.
- Embedded RGB ICC profiles are converted to sRGB on load.
- HEIC/HEIF and AVIF images are decoded to sRGB.

## Settings and About

Open the header menu to reach **Settings** and **About Auriga**.

Settings persist in `~/.config/auriga/state.json` and include:

- Default export format
- Default JPEG quality
- Default resampling filter
- Default exact-size mode
- Default batch filename pattern
- Preserve EXIF metadata default
- Remove GPS location default
- Theme: System / Light / Dark
- Automatic Sweet and Space-dark libadwaita overlays under Window theme System when no custom CSS theme is set
- Custom GTK4 CSS theme file (Choose / Clear)
- Hide panels when entering fullscreen
- Default image viewer (Set as Default)

The window size is remembered automatically. The header menu also includes a
**Keyboard shortcuts** reference.

The custom theme picker loads a GTK4 CSS file and applies it above the normal
application styles. While a custom CSS theme is set, it also overrides the
automatic Sweet/Space overlay. Use **Clear** to return to the built-in
System / Light / Dark theme and automatic matching when System is active.

## Theme integration

Auriga follows GNOME's GTK theme and light/dark color scheme and includes
bundled libadwaita overlays for the Sweet family and Space-dark. Automatic
matching applies when **Window theme → System** and no custom CSS theme is
selected. Selecting one of those themes with the Quick Theme Switcher
extension—or changing `gtk-theme` or `color-scheme` another way—updates the
open window without a restart. There is no per-app switch to enable.

Themes without a bundled overlay use their own libadwaita CSS when present,
otherwise libadwaita's default colors. Per-user overrides live at
`~/.local/share/themes/<gtk-theme>/libadwaita/{light,dark}.css`.

See [App theme integration](https://github.com/jonathonp3/sirius-os-themes/blob/main/docs/app-theme-integration.md)
for the switch flow, bundled variants, and resolution order.

## Making 500×500 album art

1. Click **Album art 500×500**. This enables resize, sets `500×500`, turns on
   **Force exact size**, selects **Fit + white background**, and selects
   JPEG.
2. Choose the output folder.
3. Click **Export all**.

With one image loaded, **Export all** opens a Save dialog instead of writing
directly to the output folder, so you can rename the result to `folder.jpg`.

This reproduces the GIMP workflow: scale the image to fit inside `500×500`
(for example `500×375`), place it centered on a `500×500` white canvas, and
export a non-progressive JPEG.

Auriga's JPEG output is baseline/non-progressive. To use a different canvas
fill, change **Exact-size mode** before exporting.

## Batch filename patterns

The batch filename pattern is configured under **Settings → Export defaults**.
The default is:

```text
{name}.{ext}
```

Supported placeholders:

```text
{name}    source filename without extension
{width}   output width after crop/resize
{height}  output height after crop/resize
{index}   batch position starting at 1
{ext}     selected output extension
```

Example:

```text
{name}-{width}x{height}.{ext}
```

Existing files are never overwritten; Auriga adds a numeric suffix if needed.

## Agent support

Auriga can run as a headless stdio MCP server:

```bash
auriga --mcp
```

For an AppImage installation, use:

```bash
/path/to/Auriga-<version>.AppImage --mcp
```

The MCP process uses the same image decoder, EXIF handling, export pipeline,
filename patterns, and safe output naming as the app. It exposes three tools:
`inspect_image`, `list_images`, and `process_images`. Agents can read image and
EXIF metadata, discover supported files, and crop, resize, rotate, flip,
convert, and batch-export images without opening a GUI window. Sources are never
modified, existing files are never overwritten, and the MCP process does not
read or write Auriga's saved settings. This is a headless file pipeline; it does
not control or inspect a running Auriga window.

See [docs/AGENT.md](docs/AGENT.md) for the protocol details, tool schemas,
option mapping, safety guarantees, and limitations.

## Supported formats

Input:

```text
JPEG, PNG, WebP, TIFF, BMP, GIF, TGA, HEIC, HEIF, AVIF
```

Output:

```text
JPEG, PNG, WebP (lossless), TIFF, BMP
```

HEIC/HEIF and AVIF are read-only inputs. Open them and export to JPEG, PNG,
WebP, TIFF, or BMP. The **Supported formats** button in the Export panel shows
the same list inside Auriga.

## Build

Fedora:

```bash
sudo dnf install gtk4-devel libadwaita-devel
```

Ubuntu:

```bash
sudo apt-get install libgtk-4-dev libadwaita-1-dev
```

Run from source:

```bash
cargo run
```

Checks:

```bash
cargo test --locked
cargo build --locked
```

## Install

### COPR RPM (Wolf-OS)

Auriga is also available as the `sirius-os-photo` package from COPR:

```bash
sudo curl -Lo /etc/yum.repos.d/_copr_jonathonp3-sirius-os.repo \
  "https://copr.fedorainfracloud.org/coprs/jonathonp3/sirius-os/repo/fedora-$(rpm -E %fedora)/jonathonp3-sirius-os-fedora-$(rpm -E %fedora).repo"
sudo rpm-ostree install sirius-os-photo
sudo systemctl reboot
```

Release tags are `v<version>`; pushing a tag builds an SRPM with vendored
Cargo dependencies, submits it to COPR, and attaches it to a draft GitHub
release.

### AppImage

Download the latest AppImage from:

```text
https://github.com/jonathonp3/sirius-os-photo/releases/tag/latest
```

The release publishes `Auriga-<version>.AppImage`, its `.zsync`, and a
SHA-256 checksum.

The AppImage is built in GitHub Actions inside a Fedora 45 container using
Fedora's GTK4 and libadwaita development packages. The installed AppImage uses
the host Fedora libraries.

## Current limitations

- EXIF metadata is preserved for JPEG, PNG, WebP, and TIFF; XMP and IPTC are
  not preserved yet. BMP cannot carry EXIF.
- Non-RGB ICC profiles are left unchanged with a warning in the metadata
  panel.
- WebP output uses the Rust `image` crate's lossless encoder.
- Watermark and color-adjustment tools are planned.
