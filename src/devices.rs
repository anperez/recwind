//! Listing capture devices, and building the platform-specific ffmpeg input arguments.
//!
//! Linux (V4L2 + PulseAudio/PipeWire) is the tested path. The macOS (AVFoundation) and Windows
//! (DirectShow) parts follow ffmpeg's documented output, but have not been run on real hardware.

use crate::ffmpeg::find_ffmpeg;
use crate::i18n::tr;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};

/// A device: the label shown to the user and the value ffmpeg needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub label: String,
    pub value: String,
}

/// What the user picked in the settings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CaptureConfig {
    pub video: String,
    pub audio: String,
    /// "PAL" or "NTSC"
    pub standard: String,
    /// how to encode the recording
    pub encoding: crate::quality::Encoding,
    /// title and date written into the recording
    pub tags: crate::meta::Tags,
}

impl CaptureConfig {
    pub fn is_complete(&self) -> bool {
        !self.video.is_empty() && !self.audio.is_empty()
    }
}

// ------------------------------------------------------------------------------------- input args

/// ffmpeg arguments for the two inputs: input 0 = video, input 1 = audio.
pub fn input_args(cfg: &CaptureConfig) -> Result<Vec<String>, String> {
    let s = |x: &str| x.to_string();
    if cfg!(target_os = "linux") {
        Ok(linux_input_args(cfg, input_queue_args()))
    } else if cfg!(target_os = "macos") {
        let fps = macos_framerate(&cfg.video, &cfg.standard);
        Ok(vec![
            s("-f"),
            s("avfoundation"),
            s("-framerate"),
            fps,
            s("-i"),
            format!("{}:none", cfg.video),
            s("-f"),
            s("avfoundation"),
            s("-i"),
            format!("none:{}", cfg.audio),
        ])
    } else if cfg!(windows) {
        Ok(vec![
            s("-f"),
            s("dshow"),
            s("-rtbufsize"),
            s("256M"),
            s("-i"),
            format!("video={}", cfg.video),
            s("-f"),
            s("dshow"),
            s("-i"),
            format!("audio={}", cfg.audio),
        ])
    } else {
        Err(tr("Capture is not supported on this platform").to_string())
    }
}

/// `queue` goes before each input (see `input_queue_args`).
fn linux_input_args(cfg: &CaptureConfig, queue: &[&str]) -> Vec<String> {
    let mut args = vec!["-f", "v4l2", "-standard", &cfg.standard, "-channel", "0"];
    args.extend(queue);
    args.extend(["-i", &cfg.video, "-f", "pulse"]);
    args.extend(queue);
    args.extend(["-i", &cfg.audio]);
    args.into_iter().map(String::from).collect()
}

/// A longer packet queue for an input, if this ffmpeg accepts one. Up to ffmpeg 6 the default is so short
/// that a live input can lose data; ffmpeg 9.1 no longer takes the option for inputs, and refuses to start
/// with it ("Error opening input files: Invalid argument").
pub fn input_queue_args() -> &'static [&'static str] {
    static ACCEPTED: OnceLock<bool> = OnceLock::new();
    let accepted = *ACCEPTED.get_or_init(|| {
        let Some(ff) = find_ffmpeg() else { return false };
        let help = crate::ffmpeg::command(ff).args(["-hide_banner", "-h", "long"]).stdin(Stdio::null()).output();
        help.is_ok_and(|o| accepts_input_queue(&String::from_utf8_lossy(&o.stdout)))
    });
    if accepted {
        &["-thread_queue_size", "512"]
    } else {
        &[]
    }
}

/// Whether ffmpeg's help describes `-thread_queue_size` as an option for inputs ("... from the demuxer")
/// and not only for outputs ("... on the muxer").
fn accepts_input_queue(help: &str) -> bool {
    help.lines().any(|l| l.trim_start().starts_with("-thread_queue_size") && l.contains("from the demuxer"))
}

/// The frame rate to ask AVFoundation for. It only accepts a rate the device really offers (a webcam may
/// have only 30, a capture card 25 or 29.97), so ask the device and take the one closest to the standard.
fn macos_framerate(device: &str, standard: &str) -> String {
    static CACHE: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    let rates = {
        let mut cache = CACHE.get_or_init(Default::default).lock().unwrap();
        cache.entry(device.to_string()).or_insert_with(|| probe_avfoundation_rates(device)).clone()
    };
    pick_framerate(&rates, standard).unwrap_or_else(|| default_framerate(standard).to_string())
}

fn default_framerate(standard: &str) -> &'static str {
    if standard == "NTSC" {
        "29.97"
    } else {
        "25"
    }
}

/// Ask ffmpeg for a frame rate no device has: it refuses and prints the modes the device does have.
fn probe_avfoundation_rates(device: &str) -> Vec<String> {
    let Some(ff) = find_ffmpeg() else { return vec![] };
    let Ok(out) = crate::ffmpeg::command(ff)
        .args(["-hide_banner", "-f", "avfoundation", "-framerate", "1", "-i"])
        .arg(format!("{device}:none"))
        .args(["-t", "0.1", "-f", "null", "-"])
        .stdin(Stdio::null())
        .output()
    else {
        return vec![];
    };
    parse_avfoundation_rates(&String::from_utf8_lossy(&out.stderr))
}

/// The rates in ffmpeg's list of supported modes, e.g. `1280x720@[30.000000 30.000000]fps` gives
/// `30.000000` (the text is kept as the device wrote it, because that is what it will accept).
pub fn parse_avfoundation_rates(text: &str) -> Vec<String> {
    let mut rates: Vec<String> = vec![];
    for line in text.lines() {
        let Some((_, rest)) = line.split_once("@[") else { continue };
        let Some((range, _)) = rest.split_once("]fps") else { continue };
        for r in range.split_whitespace() {
            if r.parse::<f64>().is_ok() && !rates.iter().any(|x| x == r) {
                rates.push(r.to_string());
            }
        }
    }
    rates
}

/// The offered rate closest to the video standard (25 for PAL, 29.97 for NTSC).
pub fn pick_framerate(rates: &[String], standard: &str) -> Option<String> {
    let want: f64 = default_framerate(standard).parse().unwrap();
    rates
        .iter()
        .filter_map(|r| r.parse::<f64>().ok().map(|v| (r, (v - want).abs())))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(r, _)| r.clone())
}

/// Arguments for a standalone ffmpeg that only reads the audio input (the monitor).
pub fn audio_input_args(cfg: &CaptureConfig) -> Vec<String> {
    let s = |x: &str| x.to_string();
    if cfg!(target_os = "linux") {
        vec![s("-f"), s("pulse"), s("-i"), cfg.audio.clone()]
    } else if cfg!(target_os = "macos") {
        vec![s("-f"), s("avfoundation"), s("-i"), format!("none:{}", cfg.audio)]
    } else {
        vec![s("-f"), s("dshow"), s("-i"), format!("audio={}", cfg.audio)]
    }
}

// ----------------------------------------------------------------------------------------- listing

pub fn video_devices() -> Vec<Device> {
    if cfg!(target_os = "linux") {
        linux_video_devices()
    } else {
        list_with_ffmpeg().0
    }
}

pub fn audio_devices() -> Vec<Device> {
    if cfg!(target_os = "linux") {
        linux_audio_devices()
    } else {
        list_with_ffmpeg().1
    }
}

fn read_trim(path: &str) -> String {
    std::fs::read_to_string(path).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn linux_video_devices() -> Vec<Device> {
    let mut nodes: Vec<(u32, String)> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let n = name.strip_prefix("video")?.parse().ok()?;
            Some((n, name))
        })
        .collect();
    nodes.sort();
    nodes
        .into_iter()
        .filter_map(|(_, name)| {
            let sysd = format!("/sys/class/video4linux/{name}");
            let index = read_trim(&format!("{sysd}/index"));
            if !index.is_empty() && index != "0" {
                return None; // metadata nodes
            }
            let label = read_trim(&format!("{sysd}/name"));
            let label = if label.is_empty() { tr("Video").to_string() } else { label };
            Some(Device { label: format!("{label} (/dev/{name})"), value: format!("/dev/{name}") })
        })
        .collect()
}

fn linux_audio_devices() -> Vec<Device> {
    // ffmpeg can list the sources itself, so this also works where `pactl` is not available (Flatpak)
    if let Some(ff) = find_ffmpeg() {
        if let Ok(o) = crate::ffmpeg::command(ff).args(["-hide_banner", "-sources", "pulse"]).stdin(Stdio::null()).output() {
            let devices = parse_ffmpeg_sources(&String::from_utf8_lossy(&o.stdout));
            if !devices.is_empty() {
                return devices;
            }
        }
    }
    match crate::ffmpeg::command("pactl").args(["list", "sources"]).stdin(Stdio::null()).output() {
        Ok(o) if o.status.success() => parse_pactl_sources(&String::from_utf8_lossy(&o.stdout)),
        _ => vec![],
    }
}

/// Parse `ffmpeg -sources pulse`:
/// `* alsa_input.usb-X.stereo-fallback [Video Capture v2 Stereo] (none)` (the `*` marks the default).
pub fn parse_ffmpeg_sources(text: &str) -> Vec<Device> {
    text.lines()
        .skip_while(|l| !l.starts_with("Auto-detected"))
        .skip(1)
        .filter_map(|line| {
            let line = line.trim_start_matches(['*', ' ']).trim_end();
            let (name, rest) = line.split_once(' ')?;
            if name.is_empty() || name.ends_with(".monitor") {
                return None;
            }
            // the description is in brackets and can itself contain brackets: up to the last "] ("
            let desc = rest.trim();
            let end = desc.rfind("] (").or_else(|| desc.rfind(']'))?;
            let label = desc.strip_prefix('[').map(|d| &d[..end.saturating_sub(1)]).filter(|d| !d.is_empty()).unwrap_or(name);
            Some(Device { label: label.to_string(), value: name.to_string() })
        })
        .collect()
}

/// Parse `pactl list sources`: one `Source #N` block each, with `Name:` and `Description:`.
pub fn parse_pactl_sources(text: &str) -> Vec<Device> {
    let mut out = vec![];
    let (mut name, mut desc): (Option<String>, Option<String>) = (None, None);
    let mut flush = |name: &mut Option<String>, desc: &mut Option<String>| {
        if let Some(n) = name.take() {
            let d = desc.take().unwrap_or_else(|| n.clone());
            if !n.ends_with(".monitor") {
                out.push(Device { label: d, value: n });
            }
        }
        *desc = None;
    };
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Source #") {
            flush(&mut name, &mut desc);
        } else if let Some(v) = t.strip_prefix("Name: ") {
            name = Some(v.to_string());
        } else if let Some(v) = t.strip_prefix("Description: ") {
            desc = Some(v.to_string());
        }
    }
    flush(&mut name, &mut desc);
    out
}

/// macOS and Windows: ask ffmpeg itself. Returns (video, audio).
fn list_with_ffmpeg() -> (Vec<Device>, Vec<Device>) {
    let Some(ff) = find_ffmpeg() else { return (vec![], vec![]) };
    let args: &[&str] = if cfg!(target_os = "macos") {
        &["-hide_banner", "-f", "avfoundation", "-list_devices", "true", "-i", ""]
    } else {
        &["-hide_banner", "-list_devices", "true", "-f", "dshow", "-i", "dummy"]
    };
    let Ok(out) = crate::ffmpeg::command(ff).args(args).stdin(Stdio::null()).output() else { return (vec![], vec![]) };
    // ffmpeg prints the list on stderr and exits with an error: that is expected
    let text = String::from_utf8_lossy(&out.stderr);
    if cfg!(target_os = "macos") {
        parse_avfoundation(&text)
    } else {
        parse_dshow(&text)
    }
}

/// Parse `ffmpeg -f avfoundation -list_devices true -i ""`. The value is the device index.
pub fn parse_avfoundation(text: &str) -> (Vec<Device>, Vec<Device>) {
    let (mut video, mut audio) = (vec![], vec![]);
    let mut in_audio = false;
    for line in text.lines() {
        if line.contains("AVFoundation video devices") {
            in_audio = false;
        } else if line.contains("AVFoundation audio devices") {
            in_audio = true;
        } else if let Some(rest) = line.split("] [").nth(1) {
            // "... @ 0x7f] [0] FaceTime HD Camera"  ->  rest = "0] FaceTime HD Camera"
            if let Some((idx, name)) = rest.split_once("] ") {
                if idx.chars().all(|c| c.is_ascii_digit()) && !name.trim().is_empty() {
                    let d = Device { label: name.trim().to_string(), value: idx.to_string() };
                    if in_audio {
                        audio.push(d)
                    } else {
                        video.push(d)
                    }
                }
            }
        }
    }
    (video, audio)
}

/// Parse `ffmpeg -list_devices true -f dshow -i dummy`. The value is the device name.
pub fn parse_dshow(text: &str) -> (Vec<Device>, Vec<Device>) {
    let (mut video, mut audio) = (vec![], vec![]);
    for line in text.lines() {
        // [dshow @ 0x...] "USB Video" (video)
        let (Some(a), Some(b)) = (line.find('"'), line.rfind('"')) else { continue };
        if b <= a || line.contains("Alternative name") {
            continue;
        }
        let name = line[a + 1..b].to_string();
        let kind = &line[b + 1..];
        let d = Device { label: name.clone(), value: name };
        if kind.contains("(video)") {
            video.push(d);
        } else if kind.contains("(audio)") {
            audio.push(d);
        }
    }
    (video, audio)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pactl_skips_monitors_and_uses_description() {
        let text = "Source #55\n\tState: SUSPENDED\n\tName: alsa_input.usb-Elgato-01.stereo-fallback\n\
                    \tDescription: Video Capture v2 Stereo\n\nSource #1018\n\tName: alsa_output.pci.hdmi-stereo.monitor\n\
                    \tDescription: Monitor of HDMI\n";
        let d = parse_pactl_sources(text);
        assert_eq!(
            d,
            vec![Device { label: "Video Capture v2 Stereo".into(), value: "alsa_input.usb-Elgato-01.stereo-fallback".into() }]
        );
    }

    #[test]
    fn ffmpeg_sources_skips_monitors_and_keeps_brackets_in_descriptions() {
        let text = "Auto-detected sources for pulse:\n* alsa_input.usb-Elgato_Video_Capture-01.stereo-fallback [Video Capture v2 Stereo] (none)\n\
                      alsa_output.pci-0000_29_00.1.hdmi-stereo.monitor [Monitor of TU104 HD Audio [LG TV]] (none)\n\
                      alsa_input.pci-0000_2b_00.4.analog-stereo [Starship/Matisse HD Audio Controller Analog Stereo] (none)\n";
        let d = parse_ffmpeg_sources(text);
        assert_eq!(
            d,
            vec![
                Device {
                    label: "Video Capture v2 Stereo".into(),
                    value: "alsa_input.usb-Elgato_Video_Capture-01.stereo-fallback".into()
                },
                Device {
                    label: "Starship/Matisse HD Audio Controller Analog Stereo".into(),
                    value: "alsa_input.pci-0000_2b_00.4.analog-stereo".into()
                },
            ]
        );
        assert!(parse_ffmpeg_sources("garbage\n").is_empty());
    }

    #[test]
    fn avfoundation_list() {
        let text =
            "[AVFoundation indev @ 0x7f8] AVFoundation video devices:\n[AVFoundation indev @ 0x7f8] [0] FaceTime HD Camera\n\
                    [AVFoundation indev @ 0x7f8] [1] USB Capture\n[AVFoundation indev @ 0x7f8] AVFoundation audio devices:\n\
                    [AVFoundation indev @ 0x7f8] [0] MacBook Microphone\n[AVFoundation indev @ 0x7f8] [1] USB Audio\n";
        let (v, a) = parse_avfoundation(text);
        assert_eq!(
            v.iter().map(|d| (d.value.as_str(), d.label.as_str())).collect::<Vec<_>>(),
            [("0", "FaceTime HD Camera"), ("1", "USB Capture")]
        );
        assert_eq!(a.iter().map(|d| d.value.as_str()).collect::<Vec<_>>(), ["0", "1"]);
    }

    // what ffmpeg really printed on a MacBook Air M1 when asked for 25 fps from the FaceTime HD camera
    const FACETIME_ERROR: &str = "[in#0 @ 0x7ca7010000] Selected framerate (25.000000) is not supported by the device.\n\
        [in#0 @ 0x7ca7010000] Supported modes:\n\
        [in#0 @ 0x7ca7010000]   1280x720@[30.000000 30.000000]fps\n\
        [in#0 @ 0x7ca7010000]   640x480@[30.000000 30.000000]fps\n\
        [in#0 @ 0x7ca6c3c000] Error opening input: Input/output error\n";

    #[test]
    fn avfoundation_modes_are_read_from_the_error() {
        assert_eq!(parse_avfoundation_rates(FACETIME_ERROR), ["30.000000"]);
        assert!(parse_avfoundation_rates("nothing useful here\n").is_empty());
        let card =
            "[avfoundation @ 0x1]   720x576@[25.000000 25.000000]fps\n[avfoundation @ 0x1]   720x480@[29.970030 29.970030]fps\n";
        assert_eq!(parse_avfoundation_rates(card), ["25.000000", "29.970030"]);
    }

    #[test]
    fn the_rate_asked_for_is_one_the_device_offers() {
        // the webcam has only 30: asking for 25 or 29.97 would fail, so use what it has, for both standards
        let webcam = parse_avfoundation_rates(FACETIME_ERROR);
        assert_eq!(pick_framerate(&webcam, "PAL").as_deref(), Some("30.000000"));
        assert_eq!(pick_framerate(&webcam, "NTSC").as_deref(), Some("30.000000"));
        // a card with both: each standard gets its own, written the way the device wrote it
        let card = vec!["25.000000".to_string(), "29.970030".to_string(), "50.000000".to_string()];
        assert_eq!(pick_framerate(&card, "PAL").as_deref(), Some("25.000000"));
        assert_eq!(pick_framerate(&card, "NTSC").as_deref(), Some("29.970030"));
        // nothing known: the caller falls back to the standard's own rate
        assert_eq!(pick_framerate(&[], "PAL"), None);
        assert_eq!(default_framerate("PAL"), "25");
        assert_eq!(default_framerate("NTSC"), "29.97");
    }

    #[test]
    fn dshow_list() {
        let text = "[dshow @ 0x1] DirectShow video devices (some may be both video and audio devices)\n\
                    [dshow @ 0x1]  \"USB Video\" (video)\n[dshow @ 0x1]   Alternative name \"@device_pnp_x\"\n\
                    [dshow @ 0x1] DirectShow audio devices\n[dshow @ 0x1]  \"Line In (USB Audio)\" (audio)\n";
        let (v, a) = parse_dshow(text);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].value, "USB Video");
        assert_eq!(a[0].value, "Line In (USB Audio)");
    }

    #[test]
    fn linux_inputs_with_and_without_a_queue() {
        let cfg =
            CaptureConfig { video: "/dev/video1".into(), audio: "src".into(), standard: "PAL".into(), ..Default::default() };
        assert_eq!(linux_input_args(&cfg, &[]).join(" "), "-f v4l2 -standard PAL -channel 0 -i /dev/video1 -f pulse -i src");
        assert_eq!(
            linux_input_args(&cfg, &["-thread_queue_size", "512"]).join(" "),
            "-f v4l2 -standard PAL -channel 0 -thread_queue_size 512 -i /dev/video1 -f pulse -thread_queue_size 512 -i src"
        );
    }

    #[test]
    fn the_queue_option_is_recognised_in_the_help() {
        // ffmpeg 4.4 to 9.0, and 9.1
        assert!(accepts_input_queue("-thread_queue_size  set the maximum number of queued packets from the demuxer\n"));
        assert!(!accepts_input_queue("-thread_queue_size  set the maximum number of queued packets per stream on the muxer\n"));
        assert!(!accepts_input_queue(""));
    }

    /// The options put before each input must be ones the installed ffmpeg takes there, whatever its version.
    #[test]
    fn the_installed_ffmpeg_accepts_the_queue_args_on_its_inputs() {
        crate::testutil::need_ffmpeg!();
        let mut cmd = crate::ffmpeg::command(find_ffmpeg().unwrap());
        cmd.args(["-hide_banner", "-loglevel", "warning"]);
        for source in ["testsrc2=size=320x240:rate=25", "anullsrc"] {
            cmd.args(["-f", "lavfi"]).args(input_queue_args()).args(["-i", source]);
        }
        let out = cmd.args(["-t", "0.2", "-f", "null", "-"]).stdin(Stdio::null()).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }

    /// Smoke test against the real system: listing must not fail, and every entry must be usable.
    #[cfg(target_os = "linux")]
    #[test]
    fn listing_real_devices_gives_usable_entries() {
        for d in video_devices().into_iter().chain(audio_devices()) {
            assert!(!d.label.is_empty() && !d.value.is_empty(), "{d:?}");
            println!("{:>48}  ->  {}", d.label, d.value);
        }
    }
}
