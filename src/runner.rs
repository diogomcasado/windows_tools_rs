//! Runs system commands on a worker thread and streams their output to the UI.

use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;

use crate::system;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_NEW_CONSOLE: u32 = 0x0000_0010;

pub enum Msg {
    /// A finished line of output.
    Line(String),
    /// A line ended by a bare carriage return (e.g. "Verification 42% complete."):
    /// it replaces the previous progress line instead of adding a new one.
    Progress(String),
    /// The running action has finished.
    Finished,
}

/// Sends output to the UI and wakes it up to draw it.
#[derive(Clone)]
pub struct Logger {
    tx: Sender<Msg>,
    ctx: eframe::egui::Context,
}

impl Logger {
    pub fn new(tx: Sender<Msg>, ctx: eframe::egui::Context) -> Self {
        Self { tx, ctx }
    }

    fn send(&self, msg: Msg) {
        let _ = self.tx.send(msg);
        self.ctx.request_repaint();
    }

    pub fn line(&self, text: impl Into<String>) {
        self.send(Msg::Line(text.into()));
    }

    fn progress(&self, text: String) {
        self.send(Msg::Progress(text));
    }

    pub fn finished(&self) {
        self.send(Msg::Finished);
    }
}

/// Runs a Windows program without a console window, streams its output to the
/// log and waits for it to finish. Returns the exit code.
pub fn run(log: &Logger, program: &str, args: &[&str]) -> Option<i32> {
    log.line(format!("> {program} {}", args.join(" ")));

    let spawned = system::program(program).and_then(|path| {
        Command::new(path)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
    });
    let mut child = match spawned {
        Ok(child) => child,
        Err(err) => {
            log.line(format!("Could not start {program}: {err}"));
            return None;
        }
    };

    let stdout = child.stdout.take().expect("stdout is piped");
    let stderr = child.stderr.take().expect("stderr is piped");
    let stderr_log = log.clone();
    let stderr_thread = std::thread::spawn(move || pump(stderr, &stderr_log));
    pump(stdout, log);
    let _ = stderr_thread.join();

    match child.wait() {
        Ok(status) => {
            let code = status.code();
            if code != Some(0) {
                log.line(format!(
                    "(exit code {})",
                    code.map_or("unknown".into(), |c| c.to_string())
                ));
            }
            code
        }
        Err(err) => {
            log.line(format!("Could not wait for {program}: {err}"));
            None
        }
    }
}

/// Opens a Windows program in its own console window, for tools that ask
/// questions (CHKDSK asks whether to schedule the check at the next restart).
pub fn run_in_console(log: &Logger, program: &str, args: &str) {
    log.line(format!("> {program} {args}  (in a new console window)"));
    let spawned = system::program("cmd").and_then(|cmd| {
        Command::new(cmd)
            .raw_arg(console_args(&system::program(program)?, args))
            .creation_flags(CREATE_NEW_CONSOLE)
            .spawn()
    });
    if let Err(err) = spawned {
        log.line(format!("Could not open the console: {err}"));
    }
}

/// cmd removes the outer quotes and keeps the ones around the program.
fn console_args(program: &Path, args: &str) -> String {
    format!("/k \"\"{}\" {args}\"", program.display())
}

/// Starts a Windows program that has its own window and does not wait for it.
pub fn launch(log: &Logger, program: &str) {
    log.line(format!("> {program}"));
    match system::program(program).and_then(|path| Command::new(path).spawn()) {
        Ok(_) => log.line(format!("{program} opened in its own window.")),
        Err(err) => log.line(format!("Could not start {program}: {err}")),
    }
}

/// Reads a pipe until it closes, decoding the output into lines.
///
/// Console tools write in the OEM code page, except a few (like SFC) that
/// write UTF-16 when their output is redirected.
fn pump(mut reader: impl Read, log: &Logger) {
    let mut splitter = LineSplitter::new(log);
    let mut buf = [0u8; 4096];
    let mut pending: Vec<u8> = Vec::new();
    let mut utf16: Option<bool> = None;

    loop {
        let n = match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        pending.extend_from_slice(&buf[..n]);

        let is_utf16 = match utf16 {
            Some(value) => value,
            None if pending.len() < 2 => continue,
            None => *utf16.insert(looks_like_utf16(&pending)),
        };

        if is_utf16 {
            let usable = pending.len() & !1;
            let bytes: Vec<u8> = pending.drain(..usable).collect();
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&pair| u16::from_le_bytes(pair))
                .collect();
            char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .for_each(|c| splitter.push(c));
        } else if let Some(end) = pending.iter().rposition(|&b| b == b'\n' || b == b'\r') {
            // Decode only whole lines so multi-byte sequences are never split.
            let chunk: Vec<u8> = pending.drain(..=end).collect();
            decode_oem(&chunk).chars().for_each(|c| splitter.push(c));
        }
    }

    if !pending.is_empty() {
        let text = if utf16 == Some(true) {
            String::from_utf16_lossy(
                &pending
                    .chunks(2)
                    .map(|p| u16::from_le_bytes([p[0], *p.get(1).unwrap_or(&0)]))
                    .collect::<Vec<_>>(),
            )
        } else {
            decode_oem(&pending)
        };
        text.chars().for_each(|c| splitter.push(c));
    }
    splitter.finish();
}

/// UTF-16LE text with mostly ASCII characters has a zero in most odd bytes.
fn looks_like_utf16(bytes: &[u8]) -> bool {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return true;
    }
    let sample = &bytes[..bytes.len().min(256)];
    let odd = sample.iter().skip(1).step_by(2);
    let total = odd.clone().count();
    let zeros = odd.filter(|&&b| b == 0).count();
    total > 0 && zeros * 2 > total
}

fn decode_oem(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{MultiByteToWideChar, CP_OEMCP};

    if bytes.is_ascii() {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    // SAFETY: the input pointer and length come from a valid slice, and the
    // output buffer is allocated with the size returned by the first call.
    unsafe {
        let needed =
            MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(CP_OEMCP, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed);
        wide.truncate(written.max(0) as usize);
        String::from_utf16_lossy(&wide)
    }
}

/// Splits a stream of characters into lines. "\r\n" and "\n" end a line;
/// a bare "\r" ends a progress line that the next one overwrites.
struct LineSplitter<'a> {
    log: &'a Logger,
    current: String,
    cr_pending: bool,
}

impl<'a> LineSplitter<'a> {
    fn new(log: &'a Logger) -> Self {
        Self {
            log,
            current: String::new(),
            cr_pending: false,
        }
    }

    fn push(&mut self, c: char) {
        if c == '\u{FEFF}' || c == '\0' {
            return;
        }
        if self.cr_pending {
            match c {
                '\r' => return,
                '\n' => {
                    self.cr_pending = false;
                    self.log.line(std::mem::take(&mut self.current));
                    return;
                }
                _ => {
                    self.cr_pending = false;
                    let text = std::mem::take(&mut self.current);
                    if !text.trim().is_empty() {
                        self.log.progress(text);
                    }
                }
            }
        }
        match c {
            '\r' => self.cr_pending = true,
            '\n' => self.log.line(std::mem::take(&mut self.current)),
            _ => self.current.push(c),
        }
    }

    fn finish(&mut self) {
        if self.cr_pending || !self.current.is_empty() {
            self.cr_pending = false;
            self.log.line(std::mem::take(&mut self.current));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn collect(input: &[u8]) -> Vec<String> {
        let (tx, rx) = mpsc::channel();
        let log = Logger::new(tx, eframe::egui::Context::default());
        pump(input, &log);
        drop(log);
        rx.iter()
            .map(|msg| match msg {
                Msg::Line(t) => t,
                Msg::Progress(t) => format!("~{t}"),
                Msg::Finished => "<finished>".into(),
            })
            .collect()
    }

    #[test]
    fn splits_crlf_and_progress_lines() {
        let lines = collect(b"Start\r\nStep 1%\rStep 50%\rStep 100%\r\nDone\r\n");
        assert_eq!(lines, ["Start", "~Step 1%", "~Step 50%", "Step 100%", "Done"]);
    }

    #[test]
    fn decodes_utf16_output() {
        let text = "Verifica\u{e7}\u{e3}o 5%\rFim\r\n";
        let bytes: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert_eq!(collect(&bytes), ["~Verifica\u{e7}\u{e3}o 5%", "Fim"]);
    }

    #[test]
    fn console_command_keeps_quotes_around_the_program() {
        let args = console_args(Path::new(r"C:\Windows\System32\chkdsk.exe"), "C: /f /r");
        assert_eq!(args, r#"/k ""C:\Windows\System32\chkdsk.exe" C: /f /r""#);
    }

    #[test]
    fn keeps_last_line_without_newline() {
        assert_eq!(collect(b"a\nb"), ["a", "b"]);
    }
}
