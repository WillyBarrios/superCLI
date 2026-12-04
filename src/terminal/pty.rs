use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;

use eframe::egui;
use portable_pty::{native_pty_system, CommandBuilder, MasterPty, PtySize};

use crate::platform::shell::default_shell;

use super::capture::{self, CommandMark, CommandResult};
use super::selection::Selection;
use super::send::AgentTarget;

/// Bounded scrollback lines per terminal tab to prevent unbounded RAM growth
/// when AI coding agents stream large outputs.
pub const MAX_SCROLLBACK_LINES: usize = 4_000;

pub struct TerminalSession {
    pub title: String,
    pub parser: Arc<Mutex<vt100::Parser>>,
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    pub rows: u16,
    pub cols: u16,
    pub scroll_offset: usize,
    pub alive: Arc<std::sync::atomic::AtomicBool>,
    pub cwd: PathBuf,
    /// Set when the tab was opened to run one of the supported agents.
    pub agent: Option<AgentTarget>,
    pub selection: Option<Selection>,
    last_command: Option<CommandMark>,
}

impl TerminalSession {
    pub fn spawn(
        title: String,
        cwd: &Path,
        rows: u16,
        cols: u16,
        egui_ctx: egui::Context,
    ) -> Result<Self, String> {
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows,
                cols,
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| format!("openpty error: {e}"))?;

        let shell = default_shell();
        let mut cmd = CommandBuilder::new(&shell.program);
        for arg in &shell.args {
            cmd.arg(arg);
        }
        cmd.cwd(cwd);
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");

        let _child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| format!("spawn_command error: {e}"))?;

        // Drop slave handle in parent once child is spawned so EOF propagates cleanly.
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| format!("try_clone_reader error: {e}"))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| format!("take_writer error: {e}"))?;

        let parser = Arc::new(Mutex::new(vt100::Parser::new(
            rows,
            cols,
            MAX_SCROLLBACK_LINES,
        )));
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));

        let parser_clone = Arc::clone(&parser);
        let alive_clone = Arc::clone(&alive);

        // Background PTY reader thread using a fixed stack buffer (zero heap allocs per read).
        thread::spawn(move || {
            let mut buf = [0u8; 4096];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Ok(mut p) = parser_clone.lock() {
                            p.process(&buf[..n]);
                        }
                        egui_ctx.request_repaint();
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            alive_clone.store(false, std::sync::atomic::Ordering::Relaxed);
            egui_ctx.request_repaint();
        });

        Ok(Self {
            title,
            parser,
            master: pair.master,
            writer,
            rows,
            cols,
            scroll_offset: 0,
            alive,
            cwd: cwd.to_path_buf(),
            agent: None,
            selection: None,
            last_command: None,
        })
    }

    pub fn write_bytes(&mut self, data: &[u8]) {
        if !data.is_empty() {
            let _ = self.writer.write_all(data);
            let _ = self.writer.flush();
            self.scroll_offset = 0;
        }
    }

    pub fn send_command(&mut self, cmd: &str) {
        let mut payload = cmd.as_bytes().to_vec();
        payload.push(b'\r');
        self.write_bytes(&payload);
    }

    pub fn resize(&mut self, rows: u16, cols: u16) {
        let rows = rows.max(4);
        let cols = cols.max(16);
        if rows == self.rows && cols == self.cols {
            return;
        }
        self.rows = rows;
        self.cols = cols;
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
        if let Ok(mut p) = self.parser.lock() {
            p.screen_mut().set_size(rows, cols);
        }
        self.selection = None;
    }

    pub fn is_alive(&self) -> bool {
        self.alive.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Sends clipboard text to the shell, using bracketed paste when the app asks for it.
    pub fn paste(&mut self, text: &str) {
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        if text.is_empty() {
            return;
        }
        let bracketed = self
            .parser
            .lock()
            .map(|p| p.screen().bracketed_paste())
            .unwrap_or(false);
        if bracketed {
            // Strip ESC so the pasted text cannot close the bracket early.
            let safe = text.replace('\x1b', "");
            self.write_bytes(format!("\x1b[200~{safe}\x1b[201~").as_bytes());
        } else {
            if let Some((first_line, _)) = text.split_once('\r') {
                self.mark_command(first_line);
            }
            self.write_bytes(text.as_bytes());
        }
    }

    /// Remembers the command line about to be executed. Call before sending Enter.
    pub fn mark_command(&mut self, typed: &str) {
        if let Ok(mut p) = self.parser.lock() {
            if let Some(mark) = capture::mark_command(&mut p, typed) {
                self.last_command = Some(mark);
            }
        }
    }

    /// Last executed command and its output, if it is still in the scrollback.
    pub fn last_result(&self) -> Option<CommandResult> {
        let mark = self.last_command.as_ref()?;
        let mut p = self.parser.lock().ok()?;
        capture::command_result(&mut p, mark)
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection?.ordered();
        let mut p = self.parser.lock().ok()?;
        Some(capture::range_text(&mut p, start, end)).filter(|t| !t.is_empty())
    }

    pub fn visible_text(&self) -> String {
        if let Ok(p) = self.parser.lock() {
            p.screen().contents()
        } else {
            String::new()
        }
    }
}
