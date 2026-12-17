//! Offline conversions for the format wheel. Publish completed copies only.
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Format(pub &'static str, pub &'static str);

const IMAGE: &[Format] = &[
    Format("png", "PNG"),
    Format("jpg", "JPEG"),
    Format("bmp", "BMP"),
    Format("tiff", "TIFF"),
    Format("gif", "GIF"),
    Format("ico", "ICO"),
    Format("pdf", "PDF"),
];
const PDF: &[Format] = &[Format("png", "PNG pages"), Format("small", "Smaller PDF")];
const AUDIO: &[Format] = &[
    Format("mp3", "MP3"),
    Format("wav", "WAV"),
    Format("flac", "FLAC"),
    Format("ogg", "Ogg"),
    Format("opus", "Opus"),
    Format("m4a", "AAC"),
];
const VIDEO: &[Format] = &[
    Format("mp4", "MP4"),
    Format("mkv", "MKV"),
    Format("webm", "WebM"),
    Format("mp3", "MP3 audio"),
];
const DOCUMENT: &[Format] = &[
    Format("pdf", "PDF"),
    Format("docx", "Word (DOCX)"),
    Format("odt", "OpenDocument"),
    Format("txt", "Plain text"),
];
const X2T: &str = "/opt/onlyoffice/desktopeditors/converter/x2t";

enum Office {
    OnlyOffice,
    LibreOffice,
}

fn office() -> Option<Office> {
    if Path::new("/usr/bin/soffice").is_file() {
        Some(Office::LibreOffice)
    } else if Path::new(X2T).is_file() {
        Some(Office::OnlyOffice)
    } else {
        None
    }
}

fn onlyoffice_fonts() -> PathBuf {
    crate::util::data_home().join("onlyoffice/desktopeditors/data/fonts")
}

fn extension(file: &Path) -> String {
    match file
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
        .as_str()
    {
        "jpeg" => "jpg".into(),
        "tif" => "tiff".into(),
        "oga" => "ogg".into(),
        other => other.into(),
    }
}

fn available(file: &Path) -> &'static [Format] {
    match extension(file).as_str() {
        "png" | "jpg" | "webp" | "gif" | "bmp" | "tiff" | "ico" => IMAGE,
        "pdf" => PDF,
        "mp3" | "wav" | "flac" | "ogg" | "opus" | "m4a" | "aac" => AUDIO,
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "ogv" => VIDEO,
        "doc" | "docx" | "odt" | "rtf" => DOCUMENT,
        _ => &[],
    }
}

pub fn supports(file: &Path) -> bool {
    !available(file).is_empty()
}

pub fn needs_office(files: &[PathBuf]) -> bool {
    files.iter().any(|file| available(file) == DOCUMENT) && office().is_none()
}

pub fn choices(files: &[PathBuf]) -> Vec<Format> {
    let Some(first) = files.first() else {
        return Vec::new();
    };
    available(first)
        .iter()
        .copied()
        .filter(|target| {
            files.iter().all(|file| {
                target.0 != extension(file)
                    && available(file).iter().any(|format| format.0 == target.0)
            })
        })
        .collect()
}

fn run(
    source: &Path,
    input: &str,
    scratch: &Path,
    args: &[&str],
    cancel: &AtomicBool,
) -> Result<(), String> {
    let error_path = scratch.join("stderr");
    let errors = File::create(&error_path).map_err(|e| e.to_string())?;
    let mut command = Command::new("bwrap");
    command.args([
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--clearenv",
        "--setenv",
        "PATH",
        "/usr/bin:/bin",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]);
    for root in [
        "/usr",
        "/bin",
        "/lib",
        "/lib64",
        "/etc/ld.so.cache",
        "/etc/fonts",
        "/etc/ImageMagick-7",
    ] {
        if Path::new(root).exists() {
            command.args(["--ro-bind", root, root]);
        }
    }
    if args.first() == Some(&X2T) {
        command.args([
            "--ro-bind",
            "/opt/onlyoffice/desktopeditors",
            "/opt/onlyoffice/desktopeditors",
        ]);
        let fonts = onlyoffice_fonts();
        for name in ["AllFonts.js", "font_selection.bin"] {
            if fonts.join(name).is_file() {
                command
                    .arg("--ro-bind")
                    .arg(fonts.join(name))
                    .arg(format!("/font-cache/{name}"));
            }
        }
    }
    command
        .arg("--ro-bind")
        .arg(source)
        .arg(input)
        .arg("--bind")
        .arg(scratch)
        .arg("/work")
        .args(["--chdir", "/work", "--"])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(errors);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Could not run the conversion sandbox: {e}"))?;
    let deadline = std::time::Instant::now() + Duration::from_secs(180);
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Err("Conversion cancelled".into());
        }
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if status.success() {
                return Ok(());
            }
            let mut text = String::new();
            if let Ok(file) = File::open(&error_path) {
                let _ = file.take(4096).read_to_string(&mut text);
            }
            return Err(text
                .lines()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("Converter failed")
                .to_owned());
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err("The converter timed out after 3 minutes".into());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

fn document(
    file: &Path,
    target: &str,
    scratch: &Path,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let input = format!("/input.{}", extension(file));
    let office = office().ok_or("Install LibreOffice or ONLYOFFICE to convert Word documents")?;
    let (result, args) = match office {
        Office::LibreOffice => {
            let filter = match target {
                "pdf" => "pdf:writer_pdf_Export",
                "docx" => "docx:Office Open XML Text",
                "txt" => "txt:Text (encoded):UTF8",
                _ => "odt:writer8",
            };
            (
                format!("input.{target}"),
                vec![
                    "/usr/bin/soffice",
                    "-env:UserInstallation=file:///tmp/dmon-office",
                    "--headless",
                    "--convert-to",
                    filter,
                    "--outdir",
                    "/work",
                    &input,
                ],
            )
        }
        Office::OnlyOffice if target == "pdf" => {
            if !onlyoffice_fonts().join("AllFonts.js").is_file() {
                return Err(
                    "Open ONLYOFFICE once to initialize its PDF fonts, or install LibreOffice"
                        .into(),
                );
            }
            fs::write(scratch.join("convert.xml"), format!(
                "<TaskQueueDataConvert><m_sFileFrom>{input}</m_sFileFrom>\
                 <m_sFileTo>/work/result.pdf</m_sFileTo><m_nFormatTo>513</m_nFormatTo>\
                 <m_sFontDir>/font-cache</m_sFontDir><m_sAllFontsPath>/font-cache/AllFonts.js</m_sAllFontsPath>\
                 </TaskQueueDataConvert>"
            )).map_err(|e| e.to_string())?;
            ("result.pdf".into(), vec![X2T, "/work/convert.xml"])
        }
        Office::OnlyOffice => {
            let result = format!("result.{target}");
            let output = format!("/work/{result}");
            run(file, &input, scratch, &[X2T, &input, &output], cancel)?;
            return Ok(scratch.join(result));
        }
    };
    run(file, &input, scratch, &args, cancel)?;
    Ok(scratch.join(result))
}

fn command(file: &Path, target: &str, output: &str) -> Vec<String> {
    let args: Vec<&str> = if available(file) == IMAGE {
        let mut args = vec!["magick", "/input[0]", "-auto-orient"];
        if matches!(target, "jpg" | "pdf") {
            args.extend(["-background", "white", "-alpha", "remove"]);
        }
        if target == "ico" {
            args.extend([
                "-resize",
                "256x256>",
                "-background",
                "none",
                "-gravity",
                "center",
                "-extent",
                "256x256",
            ]);
        }
        args.push(output);
        args
    } else if target == "small" {
        vec![
            "gs",
            "-q",
            "-dSAFER",
            "-dBATCH",
            "-dNOPAUSE",
            "-sDEVICE=pdfwrite",
            "-dPDFSETTINGS=/ebook",
            "-sOutputFile=/work/result.pdf",
            "/input",
        ]
    } else if available(file) == PDF {
        vec!["pdftoppm", "-png", "-r", "150", "/input", "/work/page"]
    } else {
        let mut args = vec!["ffmpeg", "-nostdin", "-v", "error", "-i", "/input"];
        args.extend_from_slice(match target {
            "mp4" => &[
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-movflags",
                "+faststart",
            ],
            "mkv" => &["-map", "0:v:0", "-map", "0:a?", "-c", "copy"],
            "webm" => &[
                "-map",
                "0:v:0",
                "-map",
                "0:a:0?",
                "-c:v",
                "libvpx-vp9",
                "-c:a",
                "libopus",
            ],
            "mp3" => &["-vn", "-c:a", "libmp3lame", "-q:a", "2"],
            "ogg" => &["-vn", "-c:a", "libvorbis"],
            "opus" => &["-vn", "-c:a", "libopus"],
            "m4a" => &["-vn", "-c:a", "aac"],
            _ => &["-vn"],
        });
        args.push(output);
        args
    };
    args.into_iter().map(str::to_owned).collect()
}

fn publish(
    file: PathBuf,
    directory: &Path,
    stem: &std::ffi::OsStr,
    suffix: &str,
    ext: &str,
) -> Result<(), String> {
    let mut file = tempfile::TempPath::try_from_path(file).map_err(|e| e.to_string())?;
    for index in 0.. {
        let mut name = OsString::from(stem);
        name.push(suffix);
        if index != 0 {
            name.push(format!(" ({index})"));
        }
        name.push(format!(".{ext}"));
        let destination = directory.join(name);
        match file.persist_noclobber(&destination) {
            Ok(()) => return Ok(()),
            Err(e) if e.error.kind() == ErrorKind::AlreadyExists => file = e.path,
            Err(e) => return Err(format!("{}: {}", destination.display(), e.error)),
        }
    }
    unreachable!()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_choices_exclude_webp_and_the_source_format() {
        let formats = |name: &str| {
            choices(&[PathBuf::from(name)])
                .into_iter()
                .map(|format| format.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            formats("photo.png"),
            ["jpg", "bmp", "tiff", "gif", "ico", "pdf"]
        );
        assert_eq!(
            formats("photo.JPEG"),
            ["png", "bmp", "tiff", "gif", "ico", "pdf"]
        );
        assert_eq!(
            formats("photo.TIF"),
            ["png", "jpg", "bmp", "gif", "ico", "pdf"]
        );
        assert_eq!(
            formats("photo.webp"),
            ["png", "jpg", "bmp", "tiff", "gif", "ico", "pdf"]
        );
    }

    #[test]
    fn a_conversion_preserves_a_copy_with_the_same_name() {
        let directory = tempfile::tempdir().unwrap();
        let staged = directory.path().join("staged.png");
        fs::write(&staged, "converted").unwrap();
        fs::write(directory.path().join("photo.png"), "existing").unwrap();
        publish(
            staged,
            directory.path(),
            std::ffi::OsStr::new("photo"),
            "",
            "png",
        )
        .unwrap();
        assert_eq!(
            fs::read_to_string(directory.path().join("photo.png")).unwrap(),
            "existing"
        );
        assert_eq!(
            fs::read_to_string(directory.path().join("photo (1).png")).unwrap(),
            "converted"
        );
    }
}

pub fn one(file: &Path, format: Format, cancel: &AtomicBool) -> Result<usize, String> {
    let file = fs::canonicalize(file).map_err(|e| e.to_string())?;
    if !file.is_file()
        || !available(&file).iter().any(|f| f.0 == format.0)
        || extension(&file) == format.0
    {
        return Err("Choose a supported file and a different format".into());
    }
    let parent = file.parent().ok_or("File has no parent folder")?;
    let mut directory = parent.to_path_buf();
    let scratch = tempfile::Builder::new()
        .prefix(".dmon-convert-")
        .tempdir_in(parent)
        .or_else(|err| {
            if err.kind() != ErrorKind::PermissionDenied
                && err.kind() != ErrorKind::ReadOnlyFilesystem
            {
                return Err(err);
            }
            directory = glib::user_special_dir(glib::UserDirectory::Downloads)
                .unwrap_or_else(|| crate::util::home().join("Downloads"));
            fs::create_dir_all(&directory)?;
            tempfile::Builder::new()
                .prefix(".dmon-convert-")
                .tempdir_in(&directory)
        })
        .map_err(|e| e.to_string())?;
    let target = format.0;
    let extension = if target == "small" { "pdf" } else { target };
    let name = format!("result.{extension}");
    let mut made = if available(&file) == DOCUMENT {
        vec![document(&file, target, scratch.path(), cancel)?]
    } else {
        let commands = command(&file, target, &format!("/work/{name}"));
        run(
            &file,
            "/input",
            scratch.path(),
            &commands.iter().map(String::as_str).collect::<Vec<_>>(),
            cancel,
        )?;
        if available(&file) == PDF && target == "png" {
            fs::read_dir(scratch.path())
                .map_err(|e| e.to_string())?
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().starts_with("page-"))
                .map(|e| e.path())
                .collect::<Vec<_>>()
        } else {
            vec![scratch.path().join(name)]
        }
    };
    made.sort();
    if made.is_empty()
        || made.iter().any(|p| {
            !p.symlink_metadata()
                .is_ok_and(|m| m.is_file() && m.len() > 0)
        })
    {
        return Err("The converter produced no usable file".into());
    }
    if target == "small"
        && made[0]
            .metadata()
            .ok()
            .zip(file.metadata().ok())
            .is_some_and(|(new, old)| new.len() >= old.len())
    {
        return Err("The PDF is already as small as this conversion makes it".into());
    }
    let count = made.len();
    for (index, result) in made.into_iter().enumerate() {
        let suffix = if target == "small" {
            " (smaller)".into()
        } else if count > 1 {
            format!("-{}", index + 1)
        } else {
            String::new()
        };
        publish(
            result,
            &directory,
            file.file_stem().unwrap_or_default(),
            &suffix,
            extension,
        )?;
    }
    Ok(count)
}
