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
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            video: String::new(),
            audio: String::new(),
            standard: "PAL".into(),
            language: "auto".into(),
            quality: "high".into(),
            custom_args: String::new(),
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
            _ => {}
        }
    }
    s
}

pub fn serialize(s: &Settings) -> String {
    // a custom value is one line: line breaks would end it early
    let custom = s.custom_args.replace(['\n', '\r'], " ");
    format!(
        "[General]\naudio={}\ncustom_args={}\nlanguage={}\nquality={}\nstandard={}\nvideo={}\n",
        s.audio, custom, s.language, s.quality, s.standard, s.video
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
        let s = parse("standard=SECAM\nlanguage=fr\nquality=ultra\nnonsense\n");
        assert_eq!((s.standard.as_str(), s.language.as_str(), s.quality.as_str()), ("PAL", "auto", "high"));
    }
}
