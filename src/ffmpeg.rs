//! Locating ffmpeg/ffprobe and reading media information.
//!
//! A bundled ffmpeg (next to the executable, or in the macOS app's Resources) wins over the one in
//! PATH, so the packaged builds work without installing anything.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A command for one of the helper programs (ffmpeg, ffprobe...). On Windows the window of a
/// console program would flash on screen every time one is started from a GUI app; this prevents it.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn find_tool(base: &str) -> Option<PathBuf> {
    let override_dir = std::env::var("RECWIND_FFMPEG_DIR").ok();
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    find_tool_in(base, override_dir.as_deref(), exe_dir.as_deref(), std::env::var_os("PATH").as_deref())
}

/// The lookup with its inputs given, so it can be tested. Order: explicit override, a bundled copy
/// next to the executable, PATH, and finally the places Homebrew installs to on macOS.
fn find_tool_in(
    base: &str,
    override_dir: Option<&str>,
    exe_dir: Option<&Path>,
    path: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let name = exe_name(base);
    // 1. explicit override
    if let Some(dir) = override_dir {
        let p = Path::new(dir).join(&name);
        if p.is_file() {
            return Some(p);
        }
    }
    // 2. bundled next to the executable (tarball, Windows), in ../Resources (macOS .app) or ./ffmpeg
    if let Some(dir) = exe_dir {
        for rel in [".", "../Resources", "../libexec/recwind", "ffmpeg"] {
            let p = dir.join(rel).join(&name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    // 3. PATH
    if let Some(p) = which_in(&name, path) {
        return Some(p);
    }
    // 4. macOS apps started from Finder do not inherit the shell PATH: look where Homebrew installs
    if cfg!(target_os = "macos") {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"] {
            let p = Path::new(dir).join(&name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

fn which_in(name: &str, path: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    std::env::split_paths(path?).map(|d| d.join(name)).find(|p| p.is_file())
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    find_tool("ffmpeg")
}

/// The part of ffmpeg's log that explains a failure, on one line. ffmpeg ends with summaries such as
/// `Error opening input files: Invalid argument`, which are useless without the line before them.
pub fn explain_failure(log: &str) -> String {
    // "[v4l2 @ 0x55d0c8] text" -> "text"
    let lines: Vec<&str> = log
        .lines()
        .map(|l| match l.split_once("] ") {
            Some((tag, rest)) if tag.starts_with('[') && tag.contains(" @ ") => rest.trim(),
            _ => l.trim(),
        })
        .filter(|l| !l.is_empty())
        .collect();
    let summary = |l: &str| {
        ["Error opening input", "Error opening output", "Error parsing options for", "Conversion failed"]
            .iter()
            .any(|s| l.starts_with(s))
    };
    let from = lines.iter().rposition(|l| !summary(l)).unwrap_or(0);
    lines[from..].join(" | ")
}

pub fn find_ffprobe() -> Option<PathBuf> {
    find_tool("ffprobe")
}

/// What the editor needs to know about a video file.
#[derive(Clone, Debug, PartialEq)]
pub struct MediaInfo {
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    /// Display aspect ratio (width / height as it should look on screen).
    pub dar: f64,
    pub has_audio: bool,
}

fn parse_ratio(s: &str) -> Option<f64> {
    let (a, b) = s.split_once(':').or_else(|| s.split_once('/'))?;
    let (a, b): (f64, f64) = (a.trim().parse().ok()?, b.trim().parse().ok()?);
    (a > 0.0 && b > 0.0).then_some(a / b)
}

/// Parse the `key=value` output of ffprobe (see `probe`).
pub fn parse_probe(text: &str) -> Result<MediaInfo, String> {
    let (mut w, mut h) = (0u32, 0u32);
    let (mut sar, mut dar) = (None, None);
    let mut duration = None;
    let mut has_audio = false;
    let mut kind = "";
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        match k.trim() {
            "codec_type" => {
                kind = if v == "video" {
                    "video"
                } else if v == "audio" {
                    "audio"
                } else {
                    ""
                };
                has_audio |= kind == "audio";
            }
            "width" if kind == "video" && w == 0 => w = v.parse().unwrap_or(0),
            "height" if kind == "video" && h == 0 => h = v.parse().unwrap_or(0),
            "sample_aspect_ratio" if kind == "video" && sar.is_none() => sar = parse_ratio(v),
            "display_aspect_ratio" if kind == "video" && dar.is_none() => dar = parse_ratio(v),
            "duration" => {
                if let Ok(d) = v.parse::<f64>() {
                    duration = Some(d);
                }
            }
            _ => {}
        }
    }
    if w == 0 || h == 0 {
        return Err("no video stream".into());
    }
    let dar = dar.unwrap_or_else(|| w as f64 / h as f64 * sar.unwrap_or(1.0));
    Ok(MediaInfo { duration: duration.ok_or("no duration")?, width: w, height: h, dar, has_audio })
}

pub fn probe(path: &Path) -> Result<MediaInfo, String> {
    let ffprobe = find_ffprobe().ok_or("ffprobe not found")?;
    let out = command(ffprobe)
        .args(["-v", "error", "-show_entries"])
        .arg("stream=codec_type,width,height,sample_aspect_ratio,display_aspect_ratio:format=duration")
        .args(["-of", "default=noprint_wrappers=1"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    parse_probe(&String::from_utf8_lossy(&out.stdout))
}

/// One tag of the container (`title`, `date`...), if the file has it.
pub fn read_tag(path: &Path, key: &str) -> Option<String> {
    let out = command(find_ffprobe()?)
        .args(["-v", "error", "-show_entries"])
        .arg(format!("format_tags={key}"))
        .args(["-of", "default=noprint_wrappers=1:nokey=1"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!v.is_empty()).then_some(v)
}

/// Duration of the first audio stream of a file (not the container: they differ in our captures).
pub fn audio_duration(path: &Path) -> Option<f64> {
    let out = command(find_ffprobe()?)
        .args(["-v", "error", "-select_streams", "a:0", "-show_entries", "stream=duration", "-of", "csv=p=0"])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, b"").unwrap();
        p
    }

    #[test]
    fn lookup_order_prefers_the_bundled_copy_over_path() {
        let root = std::env::temp_dir().join(format!("recwind-find-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        // the layout of a macOS app: Contents/MacOS/recwind next to Contents/Resources/ffmpeg
        let (macos, resources) = (root.join("Recwind.app/Contents/MacOS"), root.join("Recwind.app/Contents/Resources"));
        let (sys, over) = (root.join("sys"), root.join("over"));
        std::fs::create_dir_all(&macos).unwrap();
        let path_copy = touch(&sys, "ffmpeg");
        let path_var = std::env::join_paths([&sys]).unwrap();

        // only PATH has one: that is used
        assert_eq!(find_tool_in("ffmpeg", None, Some(&macos), Some(&path_var)), Some(path_copy));
        // a copy in ./ffmpeg next to the executable (the tarball layout) wins over PATH
        let bundled = touch(&macos.join("ffmpeg"), "ffmpeg");
        assert_eq!(find_tool_in("ffmpeg", None, Some(&macos), Some(&path_var)), Some(bundled.clone()));
        // a copy in ../Resources (the .app layout) is found too
        std::fs::remove_file(&bundled).unwrap();
        touch(&resources, "ffmpeg");
        let found = find_tool_in("ffmpeg", None, Some(&macos), Some(&path_var)).unwrap();
        assert!(found.ends_with("MacOS/../Resources/ffmpeg"), "{found:?}");
        // the explicit override beats everything
        let forced = touch(&over, "ffmpeg");
        assert_eq!(find_tool_in("ffmpeg", Some(over.to_str().unwrap()), Some(&macos), Some(&path_var)), Some(forced));
        // nothing anywhere
        assert_eq!(find_tool_in("ffprobe", None, Some(&macos), Some(&path_var)), None);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_explanation_is_kept_and_not_only_the_summary() {
        // what ffmpeg 9.1 printed when it was given an option it no longer takes for inputs
        let log = "Option thread_queue_size (...) cannot be applied to input url /dev/video1 -- you are trying ...\n\
                   Error parsing options for input file /dev/video1.\nError opening input files: Invalid argument\n";
        assert!(explain_failure(log).starts_with("Option thread_queue_size (...) cannot be applied"), "{}", explain_failure(log));
        assert!(explain_failure(log).ends_with("Invalid argument"));
        let log = "[video4linux2,v4l2 @ 0xaaaadd4b1cc0] Cannot open video device /dev/video0: No such file or directory\n\
                   [in#0 @ 0xaaaadd45c510] Error opening input: No such file or directory\nError opening input file /dev/video0.\n";
        assert!(explain_failure(log).starts_with("Cannot open video device /dev/video0: No such file or directory | "));
        assert_eq!(explain_failure("Error opening input files: Invalid argument"), "Error opening input files: Invalid argument");
        assert_eq!(explain_failure(""), "");
    }

    #[test]
    fn parses_probe_output() {
        let text = "codec_type=video\nwidth=720\nheight=576\nsample_aspect_ratio=1:1\ndisplay_aspect_ratio=5:4\n\
                    codec_type=audio\nduration=60.080000\n";
        let m = parse_probe(text).unwrap();
        assert_eq!((m.width, m.height, m.has_audio), (720, 576, true));
        assert!((m.dar - 1.25).abs() < 1e-9 && (m.duration - 60.08).abs() < 1e-9);
    }

    #[test]
    fn dar_falls_back_to_size_and_sar() {
        let m = parse_probe(
            "codec_type=video\nwidth=720\nheight=576\nsample_aspect_ratio=16:15\ndisplay_aspect_ratio=N/A\nduration=1\n",
        )
        .unwrap();
        assert!((m.dar - 720.0 / 576.0 * 16.0 / 15.0).abs() < 1e-9);
        assert!(!m.has_audio);
    }

    #[test]
    fn rejects_audio_only() {
        assert!(parse_probe("codec_type=audio\nduration=3\n").is_err());
    }
}
