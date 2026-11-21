//! Quality profiles: how the video is encoded, from "High" (archival) to "Low" (small files), plus a
//! custom one where the user writes the ffmpeg encoding options.
//!
//! The numbers come from encoding a real capture with each setting:
//!   - High:   CRF 16, `veryfast`: the reference.
//!   - Medium: CRF 20: 40-56% of High's size, for a tiny loss of quality.
//!   - Low:    CRF 24 and a light noise filter: 9-26% of High's size. Analog noise is what costs most to
//!     encode, so softening it is where most of the saving comes from.
//!
//! `veryfast` stays in every profile: slower presets were not smaller at the same quality in the
//! measurements and would use more CPU while recording. All the profiles encode at 14x real time or more.

/// The fragmented MP4 flags are always added by the caller: a recording must survive a power cut, and
/// the segment joining relies on it. They go after the user's options, so they always win.
pub const CAPTURE_MOVFLAGS: &str = "+frag_keyframe+empty_moov";

/// Length of a movie fragment, in microseconds. A fragmented MP4 only reaches the disk fragment by
/// fragment, and by default a fragment is a whole GOP: about 10 s here. With 1 s fragments the file
/// grows steadily (so its size can be shown live) and a power cut loses at most a second.
pub const CAPTURE_FRAG_DURATION: &str = "1000000";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Quality {
    #[default]
    High,
    Medium,
    Low,
    Custom,
}

impl Quality {
    pub const ALL: [Quality; 4] = [Quality::High, Quality::Medium, Quality::Low, Quality::Custom];

    /// The value stored in the settings file.
    pub fn key(self) -> &'static str {
        match self {
            Quality::High => "high",
            Quality::Medium => "medium",
            Quality::Low => "low",
            Quality::Custom => "custom",
        }
    }

    pub fn from_key(s: &str) -> Quality {
        match s {
            "medium" => Quality::Medium,
            "low" => Quality::Low,
            "custom" => Quality::Custom,
            _ => Quality::High,
        }
    }
}

/// How to encode: an optional video filter (applied after deinterlacing) and the ffmpeg codec options.
#[derive(Clone, PartialEq, Debug)]
pub struct Encoding {
    pub filter: Option<String>,
    /// codec options for the output, like `-c:v libx264 -crf 16 ...`
    pub args: Vec<String>,
}

impl Default for Encoding {
    fn default() -> Self {
        Encoding::for_profile(Quality::High)
    }
}

/// Light noise reduction used by the Low profile.
const DENOISE_LIGHT: &str = "hqdn3d=2:1.5:3:3";

fn x264(crf: u32, audio_kbps: u32) -> Vec<String> {
    let kbps = format!("{audio_kbps}k");
    ["-c:v", "libx264", "-crf", &crf.to_string(), "-preset", "veryfast", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", &kbps]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

impl Encoding {
    /// A built-in profile. `Custom` falls back to High: use `from_settings` for that one.
    pub fn for_profile(q: Quality) -> Encoding {
        match q {
            Quality::High | Quality::Custom => Encoding { filter: None, args: x264(16, 192) },
            Quality::Medium => Encoding { filter: None, args: x264(20, 160) },
            Quality::Low => Encoding { filter: Some(DENOISE_LIGHT.to_string()), args: x264(24, 128) },
        }
    }

    /// The encoding for the saved settings. Fails if the custom options are empty or cannot be read.
    pub fn from_settings(q: Quality, custom: &str) -> Result<Encoding, String> {
        if q != Quality::Custom {
            return Ok(Encoding::for_profile(q));
        }
        let args = split_args(custom)?;
        if args.is_empty() {
            return Err("empty".to_string());
        }
        Ok(Encoding { filter: None, args })
    }
}

/// The options of the High profile as text: a starting point for the custom field.
pub fn high_as_text() -> String {
    join_args(&Encoding::for_profile(Quality::High).args)
}

pub fn join_args(args: &[String]) -> String {
    args.iter()
        .map(|a| if a.is_empty() || a.contains([' ', '"', '\'']) { format!("\"{}\"", a.replace('"', "\\\"")) } else { a.clone() })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Split a command line into arguments like a shell would: spaces separate, quotes group, and a
/// backslash escapes the next character. Fails on an unclosed quote.
pub fn split_args(s: &str) -> Result<Vec<String>, String> {
    let mut args = vec![];
    let mut cur = String::new();
    let mut in_arg = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), '\\') => match chars.next() {
                Some(n) if n == '"' || n == '\'' || n == '\\' => cur.push(n),
                Some(n) => {
                    cur.push('\\');
                    cur.push(n);
                }
                None => cur.push('\\'),
            },
            (Some(_), c) => cur.push(c),
            (None, '"') | (None, '\'') => {
                quote = Some(c);
                in_arg = true;
            }
            (None, c) if c.is_whitespace() => {
                if in_arg {
                    args.push(std::mem::take(&mut cur));
                    in_arg = false;
                }
            }
            (None, c) => {
                cur.push(c);
                in_arg = true;
            }
        }
    }
    if quote.is_some() {
        return Err("unclosed quote".to_string());
    }
    if in_arg {
        args.push(cur);
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(e: &Encoding) -> String {
        join_args(&e.args)
    }

    #[test]
    fn high_is_what_the_app_always_used() {
        assert_eq!(
            text(&Encoding::for_profile(Quality::High)),
            "-c:v libx264 -crf 16 -preset veryfast -pix_fmt yuv420p -c:a aac -b:a 192k"
        );
        assert_eq!(Encoding::default(), Encoding::for_profile(Quality::High));
    }

    #[test]
    fn profiles_trade_quality_for_size() {
        let crf = |q| {
            let a = Encoding::for_profile(q).args;
            a[a.iter().position(|x| x == "-crf").unwrap() + 1].parse::<u32>().unwrap()
        };
        assert!(crf(Quality::High) < crf(Quality::Medium) && crf(Quality::Medium) < crf(Quality::Low));
        assert!(Encoding::for_profile(Quality::High).filter.is_none() && Encoding::for_profile(Quality::Medium).filter.is_none());
        assert!(Encoding::for_profile(Quality::Low).filter.as_deref().unwrap().starts_with("hqdn3d"));
        // every profile keeps the fast preset: they must all encode comfortably faster than real time
        for q in [Quality::High, Quality::Medium, Quality::Low] {
            assert!(Encoding::for_profile(q).args.windows(2).any(|w| w == ["-preset", "veryfast"]), "{q:?}");
        }
    }

    #[test]
    fn keys_round_trip_and_unknown_means_high() {
        for q in Quality::ALL {
            assert_eq!(Quality::from_key(q.key()), q);
        }
        assert_eq!(Quality::from_key("nonsense"), Quality::High);
        assert_eq!(Quality::from_key(""), Quality::High);
    }

    #[test]
    fn splits_like_a_shell() {
        assert_eq!(split_args("-c:v libx264  -crf 18").unwrap(), ["-c:v", "libx264", "-crf", "18"]);
        assert_eq!(split_args(r#"-metadata title="My tape" -c:a aac"#).unwrap(), ["-metadata", "title=My tape", "-c:a", "aac"]);
        assert_eq!(split_args("-metadata 'a b' x").unwrap(), ["-metadata", "a b", "x"]);
        assert_eq!(split_args(r#"-x "say \"hi\"""#).unwrap(), ["-x", r#"say "hi""#]);
        assert_eq!(split_args(r#"-x """#).unwrap(), ["-x", ""], "an empty quoted argument is kept");
        assert_eq!(split_args("   ").unwrap(), Vec::<String>::new());
        assert!(split_args(r#"-metadata title="oops"#).is_err(), "unclosed quote");
    }

    #[test]
    fn text_survives_a_round_trip() {
        let args: Vec<String> =
            ["-metadata", "title=My tape", "-x", "say \"hi\"", "-y", ""].iter().map(|s| s.to_string()).collect();
        assert_eq!(split_args(&join_args(&args)).unwrap(), args);
        assert_eq!(split_args(&high_as_text()).unwrap(), Encoding::for_profile(Quality::High).args);
    }

    #[test]
    fn custom_needs_something_readable() {
        assert!(Encoding::from_settings(Quality::Custom, "").is_err());
        assert!(Encoding::from_settings(Quality::Custom, "   ").is_err());
        assert!(Encoding::from_settings(Quality::Custom, "-c:v \"x").is_err());
        let e = Encoding::from_settings(Quality::Custom, "-c:v libx264 -crf 30").unwrap();
        assert_eq!(e.args, ["-c:v", "libx264", "-crf", "30"]);
        // the built-in profiles ignore the custom text
        assert_eq!(Encoding::from_settings(Quality::Low, "garbage \"").unwrap(), Encoding::for_profile(Quality::Low));
    }
}
