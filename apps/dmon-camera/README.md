# Dmon Camera

Native camera, video recorder and document scanner for Dmon on Arch Linux and SwayFX. The app starts with the camera off unless you enable automatic startup in Settings.

The app is written in Rust (`rust/dmon-camera`) with GTK 3. FFmpeg does capture, recording and playback; this folder holds the desktop entry and icons.

## Build and run

Needs Rust 2024 edition support, GTK 3 and FFmpeg; `pactl`/`parec` (libpulse) provide microphones. From the repository root:

```sh
cargo build --release --manifest-path rust/dmon-camera/Cargo.toml
cargo test --release --manifest-path rust/dmon-camera/Cargo.toml
rust/dmon-camera/target/release/dmon-camera
```

The Dmon release pipeline includes `dmon-camera` in the split package. Once a signed build is published to your configured Dmon package repository, install it with `sudo pacman -S dmon-camera`. Dmon Hub and launchers discover the installed desktop entry through their usual application lists.

## Capture and storage

Pick a mode from the icon rail and click **Enable Camera**. The viewfinder fills the window, with timer, aspect ratio, grid, mirror, resolution and fullscreen floating above it, and the shutter in the dock below. **Studio** opens the inspector with device, capture, filter and adjustment settings; it sits beside the preview in wide windows and over it in small ones. The latest capture and an optional filmstrip live in the dock. Wide windows label the sidebar and show free storage under it.

Right-click for more: the viewfinder (capture, timer, ratio, resolution, rotation, view toggles, fullscreen), the shutter (timer and burst), the latest capture and gallery items (open, edit, favourite, rename, copy, show in folder, email, Trash), scanned pages (reorder, export, text recognition, remove), scan history (copy, open, remove, clear) and the sidebar (labels). In the gallery, Enter opens, F2 renames, Delete moves to Trash and the preview steps with the arrow keys. Escape leaves Gallery or Settings.

- **Photo** saves the live frame. It supports timers, bursts, native or cropped aspect ratios and JPEG, PNG or WebP. Photo effects and software zoom are separate from device controls.
- **Video** records the preview and microphone through one FFmpeg process. Available encodings depend on the local FFmpeg build. You can disable hardware encoding in Settings if your driver cannot initialize an encoder. If recording fails after data has been written, a hidden partial file is kept beside the intended recording.
- **Portrait** can blur or replace the background and add foreground light. Its local segmentation is designed for a centred subject with a visible distinction from the background. If it cannot identify a suitable foreground, it saves a standard photograph.
- **Document Scan** supports a live detection guide, manual corner adjustment, perspective correction, colour and grayscale rendering, page reordering and PDF export. Tesseract adds local OCR and optional text orientation detection when the corresponding language data is installed.
- **QR Scanner** decodes locally with rxing, a Rust port of ZXing. Opening a scanned HTTP or HTTPS link requires confirmation of the displayed URL.
- **Gallery** indexes the selected capture folders, supports playback, favourites and Trash, and exports edited copies. FFmpeg provides video thumbnails, trimming, conversion, frame extraction and audio removal. Photos, videos and scans default to a Dmon Camera subfolder in their respective XDG directories.

## Dmon integration

The app watches Dmon's generated `theme/tokens.json`, shared motion settings, and desktop typography and icon settings. Active themes can provide an optional `appearance` object for font, radius, shadow and motion preferences. Theme changes affect the interface only.

Operations report to the existing Dmon Pulse `launch-toast --progress-stdin` interface when Dmon Shell is available. Capture notifications use the desktop notification service. The app uses normal Linux device access and releases the camera when leaving the capture pages or closing the window.

## Hardware verification

The default tests use generated inputs and temporary files. The webcam test is opt-in: it turns the camera on briefly, counts frames for every offered format and saves nothing.

```sh
cargo test --release --manifest-path rust/dmon-camera/Cargo.toml real_webcam -- --ignored --nocapture
```

`DMON_CAMERA_FEED` (an FFmpeg `lavfi` source such as `testsrc2=size=1280x720:rate=30`) replaces the webcam for testing.
