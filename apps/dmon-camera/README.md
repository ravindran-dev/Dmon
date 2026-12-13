# Dmon Camera

Native camera, video recorder and document scanner for Dmon on Arch Linux and SwayFX. The app starts with the camera off unless you enable automatic startup in Settings.

The executable entry point and responsive presentation policy are implemented in Rust. Qt Widgets renders the interface through the C++ adapter. The existing Qt Multimedia capture, processing, and playback pipeline is shared by both layers.

## Build and run

The local build requires Cargo and Rust 2024 edition support, CMake, a C++20 compiler, Qt 6.9 or later with Multimedia, and ZXing-C++ 3. On Arch, use the Qt Multimedia FFmpeg plugin and Qt Wayland. The Arch split package declares its runtime and optional dependencies.

From the repository root:

```sh
cmake -S apps/dmon-camera -B /tmp/dmon-camera-build -G Ninja
cmake --build /tmp/dmon-camera-build
ctest --test-dir /tmp/dmon-camera-build --output-on-failure
PATH="$PWD/rust/dmon-popups/target/release:$PATH" /tmp/dmon-camera-build/dmon-camera
```

The Dmon release pipeline includes `dmon-camera` in the split package. Once a signed build is published to your configured Dmon package repository, install it with `sudo pacman -S dmon-camera`. Dmon Hub and launchers discover the installed desktop entry through their usual application lists.

## Capture and storage

Select a capture mode and click **Start camera**. Wide windows show the modes on the left, the shutter and camera controls on the right, and recent captures beneath the viewfinder. Smaller windows move the modes and shutter below the preview. Open **Controls** for capture settings, camera hardware, preview options and photo adjustments. Document Scan and QR Scanner open their result panels automatically.

- **Photo** uses the camera still-capture interface when available and a live frame otherwise. It supports timers, bursts, native or cropped aspect ratios and JPEG, PNG, or WebP when an encoder plugin is present. Photo effects and software zoom are separate from device controls.
- **Video** uses one Qt capture session for video and microphone audio. Available encoding combinations depend on the local Qt Multimedia backend. You can disable hardware encoding in Settings if your driver cannot initialize an encoder. If recording fails after data has been written, a hidden partial file is kept beside the intended recording.
- **Portrait** can blur or replace the background and add foreground light. Its local segmentation is designed for a centred subject with a visible distinction from the background. If it cannot identify a suitable foreground, it saves a standard photograph.
- **Document Scan** supports a live detection guide, manual corner adjustment, perspective correction, colour and grayscale rendering, page reordering and PDF export. Tesseract adds local OCR and optional text orientation detection when the corresponding language data is installed.
- **QR Scanner** decodes locally with ZXing. Opening a scanned HTTP or HTTPS link requires confirmation of the displayed URL.
- **Gallery** indexes the selected capture folders, supports playback, favourites and Trash, and exports edited copies. FFmpeg provides video thumbnails, trimming, conversion, frame extraction and audio removal. Photos, videos and scans default to a Dmon Camera subfolder in their respective XDG directories.

## Dmon integration

The app watches Dmon's generated `theme/tokens.json`, shared motion settings, and desktop typography and icon settings. Active themes can provide an optional `appearance` object for font, radius, shadow and motion preferences. Theme changes affect the interface only.

Operations report to the existing Dmon Pulse `launch-toast --progress-stdin` interface when Dmon Shell is available. Capture notifications use the desktop notification service. The app uses normal Linux device access and releases the camera when leaving the capture pages or closing the window.

## Hardware verification

The default test suite uses generated inputs and temporary files. Physical tests are opt-in and briefly activate the selected webcam. Their files are removed after the test.

```sh
QT_QPA_PLATFORM=offscreen DMON_CAMERA_TEST_HARDWARE=1 \
  /tmp/dmon-camera-build/dmon-camera-tests hardware
```

Add `DMON_CAMERA_TEST_AUDIO=1` to capture microphone audio as well. With `ffprobe` installed, the test checks the finalized recording's stream types and timing.
