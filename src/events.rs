//! What happened to a recording, and telling the outside world about it.
//!
//! Each event can go to three places, as set in the settings: a desktop notification, a command (with the
//! event in its environment and, as JSON, on its standard input) and a URL (the JSON is POSTed to it).
//! Everything runs locally and in the background; a failure is reported back but never stops a recording.

use crate::i18n::{tr, trf};
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StopReason {
    /// the user pressed Stop
    User,
    /// the maximum duration was reached
    TimeLimit,
    /// the tape ended (no picture for a while)
    TapeEnd,
    /// ffmpeg stopped with an error
    Error,
}

impl StopReason {
    pub fn key(self) -> &'static str {
        match self {
            StopReason::User => "user",
            StopReason::TimeLimit => "time_limit",
            StopReason::TapeEnd => "tape_end",
            StopReason::Error => "error",
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    RecordingStarted {
        file: PathBuf,
    },
    /// No picture for a while: the tape ended `at` seconds into the recording.
    TapeEnded {
        file: PathBuf,
        at: f64,
    },
    RecordingSaved {
        file: PathBuf,
        bytes: u64,
        seconds: f64,
        reason: StopReason,
    },
    RecordingError {
        file: PathBuf,
        message: String,
    },
    /// Sent from the settings, to try the notifications out.
    Test,
}

/// `1:02:03` or `2:03`.
fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
}

/// A JSON string literal.
fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Event {
    /// The name hooks see, in `RECWIND_EVENT` and the JSON `event` field.
    pub fn name(&self) -> &'static str {
        match self {
            Event::RecordingStarted { .. } => "recording_started",
            Event::TapeEnded { .. } => "tape_ended",
            Event::RecordingSaved { .. } => "recording_saved",
            Event::RecordingError { .. } => "recording_error",
            Event::Test => "test",
        }
    }

    pub fn file(&self) -> Option<&PathBuf> {
        match self {
            Event::RecordingStarted { file }
            | Event::TapeEnded { file, .. }
            | Event::RecordingSaved { file, .. }
            | Event::RecordingError { file, .. } => Some(file),
            Event::Test => None,
        }
    }

    /// Whether it is worth a desktop notification. Starting is not: you just pressed the button.
    pub fn for_desktop(&self) -> bool {
        !matches!(self, Event::RecordingStarted { .. })
    }

    /// A short title, in the app's language.
    pub fn title(&self) -> String {
        match self {
            Event::RecordingStarted { .. } => tr("Recording started"),
            Event::TapeEnded { .. } => tr("The tape has ended"),
            Event::RecordingSaved { .. } => tr("Recording saved"),
            Event::RecordingError { .. } => tr("Recording error"),
            Event::Test => tr("Recwind notifications work"),
        }
        .to_string()
    }

    /// One or two lines saying what happened, in the app's language.
    pub fn message(&self) -> String {
        match self {
            Event::RecordingStarted { file } => file_name(file),
            Event::TapeEnded { file, at } => {
                trf("No picture since {time} in {file}.", &[("time", clock(*at)), ("file", file_name(file))])
            }
            Event::RecordingSaved { file, bytes, seconds, reason } => {
                let size = crate::ui::format_size(*bytes);
                let line = format!("{} ({}, {size})", file_name(file), clock(*seconds));
                if *reason == StopReason::TapeEnd {
                    format!("{line}\n{}", tr("Stopped at the end of the tape."))
                } else {
                    line
                }
            }
            Event::RecordingError { file, message } => format!("{}\n{message}", file_name(file)),
            Event::Test => tr("This is how Recwind will tell you when a tape ends.").to_string(),
        }
    }

    /// The event as a JSON object: always `event`, `title` and `message`, plus the fields of the event.
    pub fn json(&self) -> String {
        let mut fields =
            vec![("event", json_str(self.name())), ("title", json_str(&self.title())), ("message", json_str(&self.message()))];
        if let Some(f) = self.file() {
            fields.push(("file", json_str(&f.display().to_string())));
        }
        match self {
            Event::TapeEnded { at, .. } => fields.push(("at_seconds", format!("{at:.1}"))),
            Event::RecordingSaved { bytes, seconds, reason, .. } => {
                fields.push(("bytes", bytes.to_string()));
                fields.push(("seconds", format!("{seconds:.1}")));
                fields.push(("reason", json_str(reason.key())));
            }
            Event::RecordingError { message, .. } => fields.push(("error", json_str(message))),
            _ => {}
        }
        let body: Vec<String> = fields.iter().map(|(k, v)| format!("{}: {v}", json_str(k))).collect();
        format!("{{{}}}", body.join(", "))
    }

    /// The environment a hook command gets.
    pub fn env(&self) -> Vec<(&'static str, String)> {
        let mut env = vec![
            ("RECWIND_EVENT", self.name().to_string()),
            ("RECWIND_TITLE", self.title()),
            ("RECWIND_MESSAGE", self.message()),
        ];
        if let Some(f) = self.file() {
            env.push(("RECWIND_FILE", f.display().to_string()));
        }
        env
    }
}

/// Where events go, from the settings.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Hooks {
    pub desktop: bool,
    /// a command line, split like a shell would (quotes group); not run through a shell
    pub command: String,
    pub url: String,
}

/// Send `event` everywhere `hooks` says, in the background. Failures come back on `report`.
pub fn send(event: &Event, hooks: &Hooks, report: &Sender<String>) {
    if hooks.desktop && event.for_desktop() {
        let (title, message, report) = (event.title(), event.message(), report.clone());
        std::thread::spawn(move || {
            if let Err(e) = desktop(&title, &message) {
                let _ = report.send(trf("Desktop notification failed: {err}", &[("err", e)]));
            }
        });
    }
    if !hooks.command.trim().is_empty() {
        let (command, event, report) = (hooks.command.clone(), event.clone(), report.clone());
        std::thread::spawn(move || {
            if let Err(e) = run_command(&command, &event) {
                let _ = report.send(trf("Hook command failed: {err}", &[("err", e)]));
            }
        });
    }
    if !hooks.url.trim().is_empty() {
        let (url, body, report) = (hooks.url.trim().to_string(), event.json(), report.clone());
        std::thread::spawn(move || {
            if let Err(e) = post(&url, &body) {
                let _ = report.send(trf("Hook URL failed: {err}", &[("err", e)]));
            }
        });
    }
}

fn desktop(title: &str, message: &str) -> Result<(), String> {
    notify_rust::Notification::new().appname("Recwind").summary(title).body(message).show().map(|_| ()).map_err(|e| e.to_string())
}

/// How long a hook command may run before it is killed.
const COMMAND_TIMEOUT: Duration = Duration::from_secs(60);

pub fn run_command(command: &str, event: &Event) -> Result<(), String> {
    use std::io::Write;
    use std::process::Stdio;
    let args = crate::quality::split_args(command)?;
    let Some((program, rest)) = args.split_first() else { return Ok(()) };
    let mut child = crate::ffmpeg::command(program)
        .args(rest)
        .envs(event.env())
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{program}: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(event.json().as_bytes()); // a hook that ignores its input is fine
    }
    let deadline = std::time::Instant::now() + COMMAND_TIMEOUT;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return if status.success() { Ok(()) } else { Err(format!("{program}: {status}")) };
        }
        if std::time::Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("{program}: timed out"));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

pub fn post(url: &str, body: &str) -> Result<(), String> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).build().into();
    agent.post(url).header("Content-Type", "application/json").send(body).map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved() -> Event {
        Event::RecordingSaved {
            file: PathBuf::from("/v/Holidays \"94\".mp4"),
            bytes: 257_212_416,
            seconds: 3725.4,
            reason: StopReason::TapeEnd,
        }
    }

    #[test]
    fn the_json_has_the_common_fields_and_escapes_strings() {
        let j = saved().json();
        assert!(j.starts_with("{\"event\": \"recording_saved\", \"title\": "), "{j}");
        assert!(j.contains("\"file\": \"/v/Holidays \\\"94\\\".mp4\""), "{j}");
        assert!(j.contains("\"bytes\": 257212416"), "{j}");
        assert!(j.contains("\"seconds\": 3725.4"), "{j}");
        assert!(j.contains("\"reason\": \"tape_end\""), "{j}");
        // the message has two lines, so the newline must be escaped
        assert!(j.contains("\\nStopped at the end of the tape."), "{j}");
        assert!(!j.contains('\n'));
        assert_eq!(Event::Test.json().matches(':').count(), 3, "a test has just event, title and message");
    }

    #[test]
    fn messages_read_naturally() {
        let e = Event::TapeEnded { file: PathBuf::from("/v/tape.mp4"), at: 3725.0 };
        assert_eq!(e.message(), "No picture since 1:02:05 in tape.mp4.");
        assert_eq!(saved().message(), "Holidays \"94\".mp4 (1:02:05, 245 MB)\nStopped at the end of the tape.");
        assert_eq!(clock(83.0), "1:23");
    }

    #[test]
    fn only_what_is_news_goes_to_the_desktop() {
        assert!(!Event::RecordingStarted { file: PathBuf::new() }.for_desktop());
        assert!(saved().for_desktop());
    }

    #[cfg(unix)]
    #[test]
    fn a_command_gets_the_event_in_its_environment_and_on_stdin() {
        let d = crate::testutil::temp_dir("hook");
        let out = d.join("out.txt");
        let script = format!("echo \"$RECWIND_EVENT|$RECWIND_FILE\" > '{0}'; cat >> '{0}'", out.display());
        let cmd = format!("sh -c {}", crate::quality::join_args(&[script]));
        run_command(&cmd, &saved()).unwrap();
        let text = std::fs::read_to_string(&out).unwrap();
        assert!(text.starts_with("recording_saved|/v/Holidays \"94\".mp4\n{\"event\": \"recording_saved\""), "{text}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_command_is_reported() {
        assert!(run_command("sh -c 'exit 3'", &Event::Test).is_err());
        assert!(run_command("/nonexistent/hook", &Event::Test).unwrap_err().contains("/nonexistent/hook"));
        assert!(run_command("sh -c 'unclosed", &Event::Test).is_err());
        assert!(run_command("   ", &Event::Test).is_ok(), "no command, nothing to do");
    }

    #[test]
    fn a_url_gets_the_json_posted() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut head = vec![];
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if line.trim().is_empty() {
                    break;
                }
                head.push(line.trim().to_string());
            }
            let len: usize = head
                .iter()
                .find_map(|h| h.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                .unwrap();
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            (head, String::from_utf8(body).unwrap())
        });
        post(&format!("http://127.0.0.1:{port}/vhs"), &saved().json()).unwrap();
        let (head, body) = server.join().unwrap();
        assert_eq!(head[0], "POST /vhs HTTP/1.1");
        assert!(head.iter().any(|h| h.eq_ignore_ascii_case("content-type: application/json")), "{head:?}");
        assert_eq!(body, saved().json());
    }

    #[test]
    fn an_unreachable_url_is_an_error() {
        // a port that was just free: nothing listens there
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        assert!(post(&format!("http://127.0.0.1:{port}/"), "{}").is_err());
        assert!(post("not a url", "{}").is_err());
    }
}
