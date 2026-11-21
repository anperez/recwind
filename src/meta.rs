//! Metadata tags written into the videos: a title and a date.

use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tags {
    /// `None` means "no title": the tag is cleared, so an export never inherits the title of its source.
    pub title: Option<String>,
    /// `None` means "leave it as it is" (a new recording gets its date from the caller).
    pub date: Option<String>,
}

impl Tags {
    pub fn new(title: Option<&str>, date: Option<String>) -> Tags {
        let title = title.map(str::trim).filter(|t| !t.is_empty()).map(String::from);
        Tags { title, date }
    }

    /// The ffmpeg output options, to go before the output file.
    pub fn args(&self) -> Vec<String> {
        let mut a = vec!["-metadata".to_string(), format!("title={}", self.title.as_deref().unwrap_or(""))];
        if let Some(d) = &self.date {
            a.extend(["-metadata".to_string(), format!("date={d}")]);
        }
        a
    }
}

/// A moment as the `date` tag wants it: ISO 8601 with the time zone, e.g. `2026-11-21T15:30:00+01:00`.
pub fn date_of(t: chrono::DateTime<chrono::Local>) -> String {
    t.to_rfc3339_opts(chrono::SecondsFormat::Secs, false)
}

pub fn now() -> String {
    date_of(chrono::Local::now())
}

/// The date of an existing video: its own `date` tag, or else when the file was last modified.
pub fn date_of_file(path: &Path) -> Option<String> {
    if let Some(d) = crate::ffmpeg::read_tag(path, "date") {
        return Some(d);
    }
    let modified = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(date_of(chrono::DateTime::<chrono::Local>::from(modified)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_title_clears_the_tag() {
        assert_eq!(Tags::default().args(), ["-metadata", "title="]);
    }

    #[test]
    fn title_and_date_become_options() {
        let t = Tags::new(Some("  Wedding "), Some("2026-11-21T15:30:00+01:00".into()));
        assert_eq!(t.args(), ["-metadata", "title=Wedding", "-metadata", "date=2026-11-21T15:30:00+01:00"]);
    }

    #[test]
    fn a_blank_title_is_no_title() {
        assert_eq!(Tags::new(Some("   "), None).title, None);
    }

    #[test]
    fn the_date_has_a_time_zone() {
        let d = now();
        assert!(d.len() >= 25 && d.as_bytes()[10] == b'T', "{d}");
        assert!(d.ends_with(|c: char| c.is_ascii_digit()) && (d.contains('+') || d[19..].contains('-')), "{d}");
    }
}
