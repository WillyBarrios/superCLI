pub mod capture;
pub mod dialog;
pub mod pty;
pub mod selection;
pub mod send;
pub mod view;

use std::path::Path;

use eframe::egui;

use self::dialog::SendDialog;
use self::pty::TerminalSession;
use self::send::AgentTarget;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalDock {
    Bottom,
    Right,
}

/// Manages multiple integrated terminal tabs optimized for AI coding agent CLIs.
pub struct TerminalManager {
    pub sessions: Vec<TerminalSession>,
    pub active_tab: usize,
    pub dock: TerminalDock,
    pub visible: bool,
    pub focused: bool,
    pub font_size: f32,
    pub send_dialog: Option<SendDialog>,
    pub last_target: AgentTarget,
    next_id: usize,
}

impl TerminalManager {
    pub fn new() -> Self {
        Self {
            sessions: Vec::new(),
            active_tab: 0,
            dock: TerminalDock::Bottom,
            visible: true,
            focused: false,
            font_size: 13.5,
            send_dialog: None,
            last_target: AgentTarget::Claude,
            next_id: 1,
        }
    }

    pub fn ensure_session(&mut self, cwd: &Path, ctx: &egui::Context) {
        if self.sessions.is_empty() {
            self.spawn_shell(cwd, None, None, ctx);
        }
    }

    pub fn spawn_shell(
        &mut self,
        cwd: &Path,
        title: Option<String>,
        initial_command: Option<&str>,
        ctx: &egui::Context,
    ) {
        let id = self.next_id;
        self.next_id += 1;
        let tab_title = title.unwrap_or_else(|| format!("Terminal {id}"));
        match TerminalSession::spawn(tab_title, cwd, 24, 80, ctx.clone()) {
            Ok(mut session) => {
                if let Some(cmd) = initial_command {
                    session.agent = AgentTarget::from_command(cmd);
                    session.send_command(cmd);
                }
                self.sessions.push(session);
                self.active_tab = self.sessions.len() - 1;
                self.visible = true;
                self.focused = true;
            }
            Err(err) => {
                eprintln!("Failed to spawn terminal: {err}");
            }
        }
    }

    pub fn close_tab(&mut self, index: usize) {
        if index < self.sessions.len() {
            self.sessions.remove(index);
            if self.active_tab >= self.sessions.len() && !self.sessions.is_empty() {
                self.active_tab = self.sessions.len() - 1;
            }
        }
    }

    pub fn active_session_mut(&mut self) -> Option<&mut TerminalSession> {
        self.sessions.get_mut(self.active_tab)
    }

    /// Opens the dialog with the selection if there is one, otherwise with the last
    /// command and its output, otherwise with what is on screen.
    pub fn open_send_dialog(&mut self) {
        let Some(session) = self.sessions.get(self.active_tab) else {
            return;
        };
        let last = session.last_result();
        let (command, output, source) = match (session.selected_text(), last) {
            (Some(selected), last) => (last.map(|r| r.command), selected, "Texto seleccionado"),
            (None, Some(result)) => (Some(result.command), result.output, "Resultado"),
            (None, None) => (None, session.visible_text(), "Pantalla visible"),
        };
        self.send_dialog = Some(SendDialog {
            target: self.last_target,
            instruction: send::DEFAULT_INSTRUCTION.to_string(),
            command,
            output,
            source,
            reuse_tab: true,
            error: None,
        });
        self.focused = false;
    }

    /// A live tab already running `target` in this project.
    pub fn agent_tab(&self, target: AgentTarget, root: &Path) -> Option<usize> {
        self.sessions
            .iter()
            .position(|s| s.agent == Some(target) && s.cwd == root && s.is_alive())
    }

    pub fn send_to_agent(
        &mut self,
        dialog: &SendDialog,
        root: &Path,
        ctx: &egui::Context,
    ) -> Result<(), String> {
        let path = send::write_context(
            root,
            &dialog.instruction,
            dialog.command.as_deref(),
            &dialog.output,
        )
        .map_err(|e| format!("No se pudo guardar el resultado: {e}"))?;
        let prompt = send::prompt_for(&path);
        let target = dialog.target;
        self.last_target = target;

        match self.agent_tab(target, root).filter(|_| dialog.reuse_tab) {
            Some(index) => {
                self.active_tab = index;
                // No Enter: the agent may have exited, and the user can add to the prompt.
                self.sessions[index].paste(&prompt);
                self.visible = true;
                self.focused = true;
                Ok(())
            }
            None => {
                let count = self.sessions.len();
                let command = target.launch_command(&prompt);
                self.spawn_shell(root, Some(target.label().to_string()), Some(&command), ctx);
                if self.sessions.len() > count {
                    Ok(())
                } else {
                    Err("No se pudo abrir la terminal del agente".to_string())
                }
            }
        }
    }
}
