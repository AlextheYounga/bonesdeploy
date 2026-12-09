use std::io::{self, IsTerminal, Write};
use std::sync::Mutex;

use console::style;

pub fn green_command(command: &str) -> String {
    style(command).green().to_string()
}

pub fn success_marker() -> String {
    style("✓").green().bold().to_string()
}

pub fn pending_marker() -> String {
    style("•").yellow().bold().to_string()
}

pub fn failure_marker() -> String {
    style("✗").red().bold().to_string()
}

static UPLOAD_DISPLAY: Mutex<UploadDisplay> = Mutex::new(UploadDisplay::new());

/// Coordinates upload progress with live output from the remote command.
pub struct UploadDisplay {
    active: Option<String>,
}

impl Default for UploadDisplay {
    fn default() -> Self {
        Self::new()
    }
}

impl UploadDisplay {
    pub const fn new() -> Self {
        Self { active: None }
    }

    #[expect(clippy::too_many_arguments, reason = "The display needs its output, terminal mode, label and progress.")]
    pub fn progress(&mut self, out: &mut impl Write, terminal: bool, label: &str, percentage: u8) -> io::Result<()> {
        if terminal {
            let line = format!("Uploading {label}: {percentage:>3}%");
            write!(out, "\r\x1b[2K{line}")?;
            if percentage == 100 {
                writeln!(out)?;
                self.active = None;
            } else {
                self.active = Some(line);
            }
            out.flush()
        } else if percentage == 100 {
            writeln!(out, "Uploading {label}: 100%")
        } else {
            Ok(())
        }
    }

    pub fn remote_output(&self, out: &mut impl Write, remote: &mut impl Write, text: &str) -> io::Result<()> {
        if let Some(line) = &self.active {
            write!(out, "\r\x1b[2K")?;
            out.flush()?;
            write!(remote, "{text}")?;
            if !text.ends_with('\n') {
                writeln!(remote)?;
            }
            remote.flush()?;
            write!(out, "{line}")?;
            out.flush()
        } else {
            write!(remote, "{text}")
        }
    }

    pub fn finish(&mut self, out: &mut impl Write) -> io::Result<()> {
        if self.active.take().is_some() {
            writeln!(out)?;
        }
        Ok(())
    }
}

pub fn upload_progress(label: &str, percentage: u8) {
    let mut out = io::stdout().lock();
    let mut display = UPLOAD_DISPLAY.lock().unwrap_or_else(|error| error.into_inner());
    let _ = display.progress(&mut out, io::stdout().is_terminal(), label, percentage);
}

pub fn finish_upload_progress() {
    let mut out = io::stdout().lock();
    let mut display = UPLOAD_DISPLAY.lock().unwrap_or_else(|error| error.into_inner());
    let _ = display.finish(&mut out);
}

pub fn remote_output(text: &str, stderr: bool) {
    // Lock stdout first, as progress updates do, even when forwarding stderr.
    let mut stdout = io::stdout().lock();
    let display = UPLOAD_DISPLAY.lock().unwrap_or_else(|error| error.into_inner());
    if stderr {
        let _ = display.remote_output(&mut stdout, &mut io::stderr().lock(), text);
    } else {
        let _ = display.remote_output(&mut stdout, &mut io::stdout(), text);
    }
}

pub fn run_command(command: &str) -> String {
    format!("run {}", green_command(command))
}

pub fn next_step(command: &str) -> String {
    format!("Next: {}.", run_command(command))
}

pub fn next_step_with_detail(command: &str, detail: &str) -> String {
    format!("Next: {} {detail}.", run_command(command))
}

pub fn render_remote_doctor_output(report: &str, verbose: bool) -> bool {
    let pending = report.contains("Run 'bonesdeploy secrets push' first.");
    if verbose {
        print!("{report}");
        if !report.is_empty() && !report.ends_with('\n') {
            println!();
        }
    } else if pending {
        for line in report.lines().filter(|line| line.contains("Run 'bonesdeploy secrets push' first.")) {
            let clean = strip_ansi(line);
            let clean = clean.trim().strip_prefix('•').map_or(clean.trim(), str::trim_start);
            println!("{} {}", pending_marker(), clean);
        }
    }
    pending
}

pub fn strip_ansi(input: &str) -> String {
    let chars: Vec<char> = input.chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == '\x1b' {
            index += 1;
            if index < chars.len() && chars[index] == '[' {
                index += 1;
                while index < chars.len() && !('@'..='~').contains(&chars[index]) {
                    index += 1;
                }
                index += 1;
            }
            continue;
        }
        out.push(chars[index]);
        index += 1;
    }
    out
}
