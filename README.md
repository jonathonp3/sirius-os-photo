# Sirius OS Photo — Auriga

**Auriga** is the native photo utility for Sirius OS. It previews photos,
shows image and EXIF metadata, resizes and transforms images, and converts
batches to common output formats.

Auriga is a Rust GTK4 and libadwaita application, using the `image` crate for
decoding and encoding and `kamadak-exif` for camera metadata.

## Features

- Open single images, multiple images, or image folders
- Preview the selected image with transparency support
- Show format, dimensions, color type, bits per pixel, file size, and EXIF
  fields such as camera, lens, date, exposure, aperture, ISO, and focal length
- Resize to explicit dimensions with optional aspect-ratio preservation
- Force exact output dimensions for album art with Scale (stretch), crop,
  blurred background, black, or white fill modes
- Choose Nearest, Triangle, Catmull-Rom, or Lanczos3 resampling
- Rotate 90° left/right or 180°, flip horizontally/vertically, and reset
- Batch export all loaded images in the background
- Export to JPEG, PNG, WebP, TIFF, or BMP
- JPEG quality control
- Safe output naming: existing files are never overwritten
- EXIF orientation is applied when opening an image

## Making 500×500 album art

1. Enable **Resize**
2. Set **Width** and **Height** to `500`
3. Leave **Force exact size** enabled
4. Choose **Exact-size mode → Scale (stretch)** for a direct 500×500 scale with
   no blurred background, or **Crop to fill** to preserve proportions by
   cropping
5. Choose the output folder and click **Export all**

## Supported formats

Input:

```text
JPEG, PNG, WebP, TIFF, BMP, GIF, TGA
```

Output:

```text
JPEG, PNG, WebP (lossless), TIFF, BMP
```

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

Download the latest AppImage from:

```text
https://github.com/jonathonp3/sirius-os-photo/releases/tag/latest
```

The release publishes `Auriga-<version>.AppImage`, its `.zsync`, and a
SHA-256 checksum.

## Current limitations

- Metadata is read-only. Exporting currently writes image data without
  preserving EXIF, XMP, or IPTC metadata.
- WebP output uses the Rust `image` crate's lossless encoder.
- Batch export reports results in the status bar; a progress bar and cancel
  button are not implemented yet.
- Preview zoom/pan and destructive editing tools such as crop, watermark, and
  color adjustments are planned.
