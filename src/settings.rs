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
}

impl Default for Settings {
    fn default() -> Self {
        Settings { video: String::new(), audio: String::new(), standard: "PAL".into(), language: "auto".into() }
    }
}

pub fn path() -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("recwind").join("recwind.conf"))
}

pub fn parse(text: &str) -> Settings {
    let mut s = Settings::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "video" => s.video = v,
            "audio" => s.audio = v,
            "standard" if v == "PAL" || v == "NTSC" => s.standard = v,
            "language" if ["auto", "en", "es"].contains(&v.as_str()) => s.language = v,
            _ => {}
        }
    }
    s
}

pub fn serialize(s: &Settings) -> String {
    format!("[General]\naudio={}\nlanguage={}\nstandard={}\nvideo={}\n", s.audio, s.language, s.standard, s.video)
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
        };
        assert_eq!(parse(&serialize(&s)), s);
    }

    #[test]
    fn reads_what_the_python_version_wrote() {
        let text = "[General]\naudio=alsa_input.usb-Elgato-01.stereo-fallback\nstandard=PAL\nvideo=/dev/video1\nlanguage=auto\n";
        let s = parse(text);
        assert_eq!((s.video.as_str(), s.standard.as_str(), s.language.as_str()), ("/dev/video1", "PAL", "auto"));
    }

    #[test]
    fn ignores_garbage() {
        let s = parse("standard=SECAM\nlanguage=fr\nnonsense\n");
        assert_eq!((s.standard.as_str(), s.language.as_str()), ("PAL", "auto"));
    }
}
