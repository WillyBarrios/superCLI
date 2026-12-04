//! "Pass result to model" dialog.

use std::path::Path;

use eframe::egui::{self, Key, RichText};

use super::send::AgentTarget;
use super::TerminalManager;

pub struct SendDialog {
    pub target: AgentTarget,
    pub instruction: String,
    pub command: Option<String>,
    pub output: String,
    /// What `output` holds, shown to the user.
    pub source: &'static str,
    pub reuse_tab: bool,
    pub error: Option<String>,
}

pub fn render_send_dialog(ctx: &egui::Context, term: &mut TerminalManager, project_root: &Path) {
    let Some(mut dialog) = term.send_dialog.take() else {
        return;
    };
    term.focused = false;

    let can_reuse = term.agent_tab(dialog.target, project_root).is_some();
    let mut open = true;
    let mut send = false;
    let mut cancel = ctx.input(|i| i.key_pressed(Key::Escape));

    egui::Window::new("Pasar resultado a modelo")
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(560.0);

            ui.horizontal(|ui| {
                ui.label("Modelo:");
                for target in AgentTarget::ALL {
                    ui.radio_value(&mut dialog.target, target, target.label());
                }
            });

            ui.add_space(4.0);
            ui.label("Instrucciones:");
            ui.add(
                egui::TextEdit::multiline(&mut dialog.instruction)
                    .desired_width(f32::INFINITY)
                    .desired_rows(2),
            );

            ui.add_space(4.0);
            if let Some(command) = &dialog.command {
                ui.label("Comando ejecutado:");
                ui.add(egui::Label::new(RichText::new(command).monospace()).truncate());
            } else {
                ui.label(RichText::new("No se detectó un comando ejecutado.").weak());
            }

            ui.label(format!("{}:", dialog.source));
            egui::ScrollArea::both()
                .id_salt("send_preview")
                .max_height(220.0)
                .auto_shrink([false, true])
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    ui.add(
                        egui::Label::new(RichText::new(&dialog.output).monospace().small())
                            .extend(),
                    );
                });

            ui.separator();
            if can_reuse {
                ui.checkbox(
                    &mut dialog.reuse_tab,
                    "Usar la pestaña ya abierta (tendrás que pulsar Enter)",
                );
            }
            if let Some(error) = &dialog.error {
                ui.colored_label(egui::Color32::from_rgb(247, 118, 142), error);
            }
            ui.horizontal(|ui| {
                send = ui.button(format!("Enviar a {}", dialog.target.label())).clicked();
                cancel |= ui.button("Cancelar").clicked();
            });
        });

    if send {
        match term.send_to_agent(&dialog, project_root, ctx) {
            Ok(()) => return,
            Err(error) => dialog.error = Some(error),
        }
    }
    if cancel || !open {
        term.last_target = dialog.target;
        term.focused = true;
        return;
    }
    term.send_dialog = Some(dialog);
}
