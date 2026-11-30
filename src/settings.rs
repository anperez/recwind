//! Saved settings, in a small INI file. On Linux this is `~/.config/recwind/recwind.conf`, the same
//! file the Python version wrote with Qt, so existing settings carry over.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub video: String,
    pub audio: String,
    pub standard: String,
    /// "auto" | "en" | "es"
    pub language: String,
    /// "high" | "medium" | "low" | "custom"
    pub quality: String,
    /// ffmpeg encoding options, used when `quality` is "custom"
    pub custom_args: String,
    /// at the end of the tape: "stop" | "notify" | "off"
    pub tape_end: String,
    /// how long without a picture is the end of the tape
    pub tape_end_seconds: u32,
    /// desktop notifications (tape ended, recording saved, errors)
    pub notify_desktop: bool,
    /// a command run on every event
    pub hook_command: String,
    /// a URL every event is POSTed to, as JSON
    pub hook_url: String,
}

/// The range allowed for `tape_end_seconds`.
pub const TAPE_END_SECONDS: std::ops::RangeInclusive<u32> = 10..=600;

impl Default for Settings {
    fn default() -> Self {
        Settings {
            video: String::new(),
            audio: String::new(),
            standard: "PAL".into(),
            language: "auto".into(),
            quality: "high".into(),
            custom_args: String::new(),
            tape_end: "stop".into(),
            tape_end_seconds: 60,
            notify_desktop: true,
            hook_command: String::new(),
            hook_url: String::new(),
        }
    }
}

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("recwind").join("recwind.conf"))
}

pub fn parse(text: &str) -> Settings {
    let mut s = Settings::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let raw = v;
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "video" => s.video = v,
            "audio" => s.audio = v,
            "standard" if v == "PAL" || v == "NTSC" => s.standard = v,
            "language" if ["auto", "en", "es"].contains(&v.as_str()) => s.language = v,
            "quality" if ["high", "medium", "low", "custom"].contains(&v.as_str()) => s.quality = v,
            // kept exactly as typed: it may contain quotes and `=`
            "custom_args" => s.custom_args = raw.trim().to_string(),
            "tape_end" if ["stop", "notify", "off"].contains(&v.as_str()) => s.tape_end = v,
            "tape_end_seconds" => {
                if let Ok(n) = v.parse::<u32>() {
                    s.tape_end_seconds = n.clamp(*TAPE_END_SECONDS.start(), *TAPE_END_SECONDS.end());
                }
            }
            "notify_desktop" => s.notify_desktop = v != "false",
            "hook_command" => s.hook_command = raw.trim().to_string(),
            "hook_url" => s.hook_url = v,
            _ => {}
        }
    }
    s
}

pub fn serialize(s: &Settings) -> String {
    // a custom value is one line: line breaks would end it early
    let one_line = |v: &str| v.replace(['\n', '\r'], " ");
    format!(
        "[General]\naudio={}\ncustom_args={}\nhook_command={}\nhook_url={}\nlanguage={}\nnotify_desktop={}\nquality={}\n\
         standard={}\ntape_end={}\ntape_end_seconds={}\nvideo={}\n",
        s.audio,
        one_line(&s.custom_args),
        one_line(&s.hook_command),
        one_line(&s.hook_url),
        s.language,
        s.notify_desktop,
        s.quality,
        s.standard,
        s.tape_end,
        s.tape_end_seconds,
        s.video
    )
}

pub fn load() -> Settings {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|t| parse(&t)).unwrap_or_default()
}

pub fn save(s: &Settings) -> std::io::Result<()> {
    let Some(p) = path() else { return Ok(()) };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(p, serialize(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let s = Settings {
            video: "/dev/video1".into(),
            audio: "alsa_input.x".into(),
            standard: "NTSC".into(),
            language: "es".into(),
            quality: "medium".into(),
            custom_args: String::new(),
            tape_end: "notify".into(),
            tape_end_seconds: 90,
            notify_desktop: false,
            hook_command: "sh -c 'curl -d \"$RECWIND_MESSAGE\" ntfy.lan/vhs'".into(),
            hook_url: "http://homeassistant.lan:8123/api/webhook/recwind".into(),
        };
        assert_eq!(parse(&serialize(&s)), s);
    }

    #[test]
    fn custom_options_keep_their_quotes_and_equals_signs() {
        let s = Settings {
            quality: "custom".into(),
            // quotes at both ends, `=` inside, and a quoted value: all must come back exactly as typed
            custom_args: "\"-c:v\" libx264 -crf 18 -metadata title=\"My tape\" -x264-params keyint=50:min-keyint=25 \"end\""
                .into(),
            ..Settings::default()
        };
        assert_eq!(parse(&serialize(&s)).custom_args, s.custom_args);
        assert_eq!(parse(&serialize(&s)).quality, "custom");
    }

    #[test]
    fn a_multi_line_custom_value_is_saved_on_one_line() {
        let s = Settings {
            quality: "custom".into(),
            custom_args: "-c:v libx264\n-crf 20\r\n-preset veryfast".into(),
            ..Settings::default()
        };
        let back = parse(&serialize(&s));
        assert_eq!(back.custom_args, "-c:v libx264 -crf 20  -preset veryfast");
        assert_eq!(back.quality, "custom", "the lines after it must not be swallowed");
    }

    #[test]
    fn old_files_without_quality_mean_high() {
        let s = parse("[General]\naudio=a\nvideo=/dev/video1\nstandard=PAL\nlanguage=auto\n");
        assert_eq!((s.quality.as_str(), s.custom_args.as_str()), ("high", ""));
    }

    #[test]
    fn reads_what_the_python_version_wrote() {
        let text = "[General]\naudio=alsa_input.usb-Elgato-01.stereo-fallback\nstandard=PAL\nvideo=/dev/video1\nlanguage=auto\n";
        let s = parse(text);
        assert_eq!((s.video.as_str(), s.standard.as_str(), s.language.as_str()), ("/dev/video1", "PAL", "auto"));
    }

    #[test]
    fn ignores_garbage() {
        let s = parse("standard=SECAM\nlanguage=fr\nquality=ultra\nnonsense\ntape_end=rewind\ntape_end_seconds=soon\n");
        assert_eq!((s.standard.as_str(), s.language.as_str(), s.quality.as_str()), ("PAL", "auto", "high"));
        assert_eq!((s.tape_end.as_str(), s.tape_end_seconds), ("stop", 60));
    }

    #[test]
    fn old_files_stop_at_the_end_of_the_tape_and_notify_on_the_desktop() {
        let s = parse("[General]\naudio=a\nvideo=/dev/video1\n");
        assert_eq!((s.tape_end.as_str(), s.tape_end_seconds, s.notify_desktop), ("stop", 60, true));
        assert_eq!(parse("tape_end_seconds=1\n").tape_end_seconds, 10, "kept within its range");
    }
}
