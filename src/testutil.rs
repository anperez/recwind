//! Helpers for tests that need a real ffmpeg. Tests skip themselves when it is not installed.

use crate::ffmpeg::{find_ffmpeg, find_ffprobe};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn have_ffmpeg() -> bool {
    find_ffmpeg().is_some() && find_ffprobe().is_some()
}

/// A fresh temp directory for one test.
pub fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("recwind-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A synthetic video with the same structure as a capture: 720x576, 25 fps H.264 + AAC,
/// fragmented MP4, with the video starting 0.08 s after the audio.
pub fn synth(path: &Path, secs: u32) {
    let st = Command::new(find_ffmpeg().unwrap())
        .args(["-v", "error", "-y", "-f", "lavfi", "-itsoffset", "0.08", "-i"])
        .arg("testsrc2=size=720x576:rate=25")
        .args(["-f", "lavfi", "-i", "sine=frequency=440:sample_rate=48000", "-t"])
        .arg(secs.to_string())
        .args(["-c:v", "libx264", "-crf", "20", "-preset", "ultrafast", "-pix_fmt", "yuv420p", "-c:a", "aac"])
        .args(["-movflags", "+frag_keyframe+empty_moov"])
        .arg(path)
        .status()
        .unwrap();
    assert!(st.success(), "could not make the synthetic video");
}

/// Duration of one kind of stream ("v" or "a").
pub fn stream_duration(path: &Path, kind: &str) -> f64 {
    let out = Command::new(find_ffprobe().unwrap())
        .args(["-v", "error", "-select_streams", &format!("{kind}:0"), "-show_entries", "stream=duration", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(-1.0)
}

macro_rules! need_ffmpeg {
    () => {
        if !crate::testutil::have_ffmpeg() {
            eprintln!("skipped: ffmpeg/ffprobe not installed");
            return;
        }
    };
}
pub(crate) use need_ffmpeg;
