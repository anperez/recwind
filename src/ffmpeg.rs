//! Locating ffmpeg/ffprobe and reading media information.
//!
//! A bundled ffmpeg (next to the executable, or in the macOS app's Resources) wins over the one in
//! PATH, so the packaged builds work without installing anything.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

fn find_tool(base: &str) -> Option<PathBuf> {
    let name = exe_name(base);
    // 1. explicit override
    if let Ok(dir) = std::env::var("RECWIND_FFMPEG_DIR") {
        let p = Path::new(&dir).join(&name);
        if p.is_file() {
            return Some(p);
        }
    }
    // 2. bundled next to the executable (tarball, Windows) or in ../Resources (macOS .app)
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in [".", "../Resources", "../libexec/recwind", "ffmpeg"] {
                let p = dir.join(rel).join(&name);
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    // 3. PATH
    which(&name)
}

fn which(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path).map(|d| d.join(name)).find(|p| p.is_file())
}

pub fn find_ffmpeg() -> Option<PathBuf> {
    find_tool("ffmpeg")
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
    (a > 0.0 && b > 0.0).then(|| a / b)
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
                kind = if v == "video" { "video" } else if v == "audio" { "audio" } else { "" };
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
    let out = Command::new(ffprobe)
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

/// Duration of the first audio stream of a file (not the container: they differ in our captures).
pub fn audio_duration(path: &Path) -> Option<f64> {
    let out = Command::new(find_ffprobe()?)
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
        let m = parse_probe("codec_type=video\nwidth=720\nheight=576\nsample_aspect_ratio=16:15\ndisplay_aspect_ratio=N/A\nduration=1\n").unwrap();
        assert!((m.dar - 720.0 / 576.0 * 16.0 / 15.0).abs() < 1e-9);
        assert!(!m.has_audio);
    }

    #[test]
    fn rejects_audio_only() {
        assert!(parse_probe("codec_type=audio\nduration=3\n").is_err());
    }
}
