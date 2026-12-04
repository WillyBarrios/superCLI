use std::path::Path;

use eframe::egui::{self, Color32, FontId, Key, PointerButton, Pos2, Rect, Sense, Stroke, Vec2};

use crate::platform::shell::AGENT_PRESETS;

use super::capture::history_len;
use super::pty::TerminalSession;
use super::selection::{word_bounds, CellPos, Selection};
use super::{TerminalDock, TerminalManager};

const TERM_BG: Color32 = Color32::from_rgb(18, 20, 26);
const TERM_FG: Color32 = Color32::from_rgb(212, 218, 232);
const CURSOR_BG: Color32 = Color32::from_rgb(122, 162, 247);
const SELECTION_BG: Color32 = Color32::from_rgba_premultiplied(40, 56, 96, 110);

#[derive(Clone, Copy)]
enum MenuAction {
    CopySelection,
    CopyLastResult,
    CopyScreen,
    Paste,
    SendToModel,
}

pub fn render_terminal_panel(
    ui: &mut egui::Ui,
    term: &mut TerminalManager,
    project_root: &Path,
    ctx: &egui::Context,
) {
    // Top terminal toolbar: wrapped layout so the Right-docked panel can always be resized freely
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);

        let mut close_idx = None;
        for (i, session) in term.sessions.iter().enumerate() {
            let selected = i == term.active_tab;
            let status_dot = if session.is_alive() { "*" } else { "o" };
            let label = format!("{status_dot} {}", session.title);
            if ui.selectable_label(selected, label).clicked() {
                term.active_tab = i;
                term.focused = true;
            }
            if term.sessions.len() > 1 && ui.small_button("x").clicked() {
                close_idx = Some(i);
            }
        }
        if let Some(idx) = close_idx {
            term.close_tab(idx);
        }

        if ui.small_button("+ Shell").on_hover_text("Nueva terminal").clicked() {
            term.spawn_shell(project_root, None, None, ctx);
        }

        ui.menu_button("Agentes v", |ui| {
            for preset in AGENT_PRESETS {
                if ui
                    .button(format!("{} ({})", preset.name, preset.command))
                    .clicked()
                {
                    term.spawn_shell(
                        project_root,
                        Some(preset.name.to_string()),
                        Some(preset.command),
                        ctx,
                    );
                    ui.close_menu();
                }
            }
        });

        if ui
            .small_button("Pasar a modelo")
            .on_hover_text("Enviar comando y resultado a Claude, Antigravity o Codex (Ctrl+Shift+M)")
            .clicked()
        {
            term.open_send_dialog();
        }

        let dock_label = match term.dock {
            TerminalDock::Bottom => "Derecha",
            TerminalDock::Right => "Abajo",
        };
        if ui
            .small_button(dock_label)
            .on_hover_text("Cambiar posición de la terminal")
            .clicked()
        {
            term.dock = match term.dock {
                TerminalDock::Bottom => TerminalDock::Right,
                TerminalDock::Right => TerminalDock::Bottom,
            };
        }

        if ui.small_button("x").on_hover_text("Ocultar terminal").clicked() {
            term.visible = false;
            term.focused = false;
        }
    });

    ui.separator();

    term.ensure_session(project_root, ctx);
    let font_size = term.font_size;
    let dialog_open = term.send_dialog.is_some();
    let mut is_focused = term.focused && !dialog_open;
    let mut open_send = false;

    let Some(session) = term.active_session_mut() else {
        return;
    };

    let available = ui.available_size();
    let (rect, response) = ui.allocate_exact_size(available, Sense::click_and_drag());

    if response.clicked() || response.drag_started() || response.secondary_clicked() {
        is_focused = true;
    }

    let font_id = FontId::monospace(font_size);
    let cell_width = ui.fonts(|f| f.glyph_width(&font_id, 'M')).max(6.0);
    let cell_height = (font_size * 1.32).ceil().max(12.0);

    let cols = ((rect.width() - 8.0) / cell_width).floor().max(16.0) as u16;
    let rows = ((rect.height() - 6.0) / cell_height).floor().max(4.0) as u16;
    session.resize(rows, cols);

    // Handle mouse wheel scrollback when hovering terminal
    if response.hovered() {
        let scroll_delta = ui.input(|i| i.raw_scroll_delta.y);
        if scroll_delta.abs() > 0.1 {
            let lines = (scroll_delta / 24.0).round() as isize;
            if lines > 0 {
                session.scroll_offset = (session.scroll_offset + lines as usize).min(4_000);
            } else {
                session.scroll_offset = session.scroll_offset.saturating_sub((-lines) as usize);
            }
        }
    }

    // Handle keyboard input when terminal is focused
    if is_focused {
        let events = ui.input(|i| i.events.clone());
        let held = ui.input(|i| i.modifiers);
        for event in events {
            match event {
                egui::Event::Text(text) => {
                    session.selection = None;
                    session.write_bytes(text.as_bytes());
                }
                egui::Event::Paste(text) => {
                    session.selection = None;
                    session.paste(&text);
                }
                // egui turns Ctrl+C / Ctrl+X into these instead of key events.
                egui::Event::Copy => {
                    if let Some(text) = session.selected_text() {
                        ctx.copy_text(text);
                        session.selection = None;
                    } else if held.shift {
                        ctx.copy_text(session.visible_text());
                    } else {
                        session.write_bytes(b"\x03");
                    }
                }
                egui::Event::Cut => {
                    if held.ctrl {
                        session.write_bytes(b"\x18");
                    }
                }
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } => {
                    if modifiers.ctrl && modifiers.shift && key == Key::M {
                        open_send = true;
                        break;
                    }
                    if let Some(seq) = encode_key(key, modifiers) {
                        if key == Key::Enter && !modifiers.shift && !modifiers.alt {
                            session.mark_command("");
                        }
                        session.selection = None;
                        session.write_bytes(&seq);
                    }
                }
                _ => {}
            }
        }
    }

    // Paint terminal grid with batched horizontal runs for low CPU/GPU overhead
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, TERM_BG);

    if is_focused {
        painter.rect_stroke(
            rect.shrink(0.5),
            0.0,
            Stroke::new(1.0_f32, Color32::from_rgb(80, 110, 180)),
        );
    }

    let origin = Pos2::new(rect.left() + 4.0, rect.top() + 3.0);

    let metrics = GridMetrics {
        origin,
        cell: Vec2::new(cell_width, cell_height),
        rows: session.rows,
        cols: session.cols,
    };
    handle_selection(ui, &response, session, &metrics);

    if let Ok(mut parser) = session.parser.lock() {
        let history = history_len(&mut parser);
        session.scroll_offset = session.scroll_offset.min(history);
        parser.screen_mut().set_scrollback(session.scroll_offset);
        let top_line = history - session.scroll_offset;
        let screen = parser.screen();
        let (screen_rows, screen_cols) = screen.size();
        let (cursor_row, cursor_col) = screen.cursor_position();
        let hide_cursor = screen.hide_cursor() || session.scroll_offset > 0;

        let mut run_text = String::with_capacity(screen_cols as usize);

        for row in 0..screen_rows {
            let y = origin.y + row as f32 * cell_height;
            let mut col = 0u16;
            while col < screen_cols {
                let Some(cell) = screen.cell(row, col) else {
                    col += 1;
                    continue;
                };
                if cell.is_wide_continuation() {
                    col += 1;
                    continue;
                }

                let (mut fg, mut bg) = (
                    vt_color_to_egui(cell.fgcolor(), true),
                    vt_color_to_egui(cell.bgcolor(), false),
                );
                if cell.inverse() {
                    std::mem::swap(&mut fg, &mut bg);
                }

                let start_col = col;
                run_text.clear();

                // Merge consecutive cells with identical fg & bg into a single draw call
                while col < screen_cols {
                    let Some(c) = screen.cell(row, col) else {
                        break;
                    };
                    if c.is_wide_continuation() {
                        col += 1;
                        continue;
                    }
                    let (mut c_fg, mut c_bg) = (
                        vt_color_to_egui(c.fgcolor(), true),
                        vt_color_to_egui(c.bgcolor(), false),
                    );
                    if c.inverse() {
                        std::mem::swap(&mut c_fg, &mut c_bg);
                    }
                    if c_fg != fg || c_bg != bg {
                        break;
                    }
                    let contents = c.contents();
                    if contents.is_empty() {
                        run_text.push(' ');
                    } else {
                        run_text.push_str(contents);
                    }
                    col += 1;
                }

                let run_x = origin.x + start_col as f32 * cell_width;
                let run_w = (col - start_col) as f32 * cell_width;

                if bg != TERM_BG {
                    painter.rect_filled(
                        Rect::from_min_size(Pos2::new(run_x, y), Vec2::new(run_w, cell_height)),
                        0.0,
                        bg,
                    );
                }

                if run_text.bytes().any(|b| b != b' ') {
                    painter.text(
                        Pos2::new(run_x, y),
                        egui::Align2::LEFT_TOP,
                        &run_text,
                        font_id.clone(),
                        fg,
                    );
                }
            }
        }

        if let Some(selection) = session.selection {
            for row in 0..screen_rows {
                let line = top_line + row as usize;
                if let Some((from, to)) = selection.columns_on(line, screen_cols) {
                    painter.rect_filled(
                        Rect::from_min_size(
                            Pos2::new(
                                origin.x + from as f32 * cell_width,
                                origin.y + row as f32 * cell_height,
                            ),
                            Vec2::new((to - from) as f32 * cell_width, cell_height),
                        ),
                        0.0,
                        SELECTION_BG,
                    );
                }
            }
        }

        // Draw terminal cursor
        if !hide_cursor && cursor_row < screen_rows && cursor_col < screen_cols {
            let cx = origin.x + cursor_col as f32 * cell_width;
            let cy = origin.y + cursor_row as f32 * cell_height;
            let cursor_rect = Rect::from_min_size(
                Pos2::new(cx, cy),
                Vec2::new(if is_focused { cell_width } else { 2.0 }, cell_height),
            );
            if is_focused {
                painter.rect_filled(cursor_rect, 0.0, CURSOR_BG.linear_multiply(0.75));
            } else {
                painter.rect_stroke(cursor_rect, 0.0, Stroke::new(1.0_f32, CURSOR_BG));
            }
        }
    }

    let mut action = None;
    let has_selection = session.selection.is_some();
    response.context_menu(|ui| {
        let mut item = |ui: &mut egui::Ui, enabled: bool, label: &str, value: MenuAction| {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                action = Some(value);
                ui.close_menu();
            }
        };
        item(ui, has_selection, "Copiar selección (Ctrl+C)", MenuAction::CopySelection);
        item(ui, true, "Copiar último comando y resultado", MenuAction::CopyLastResult);
        item(ui, true, "Copiar pantalla visible", MenuAction::CopyScreen);
        item(ui, true, "Pegar (Ctrl+V)", MenuAction::Paste);
        ui.separator();
        item(ui, true, "Pasar a modelo... (Ctrl+Shift+M)", MenuAction::SendToModel);
    });

    match action {
        Some(MenuAction::CopySelection) => {
            if let Some(text) = session.selected_text() {
                ctx.copy_text(text);
            }
        }
        Some(MenuAction::CopyLastResult) => {
            let text = match session.last_result() {
                Some(result) => format!("{}\n{}", result.command, result.output),
                None => session.visible_text(),
            };
            ctx.copy_text(text);
        }
        Some(MenuAction::CopyScreen) => ctx.copy_text(session.visible_text()),
        Some(MenuAction::Paste) => {
            // Arrives next frame as `Event::Paste`.
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
            is_focused = true;
        }
        Some(MenuAction::SendToModel) => open_send = true,
        None => {}
    }

    if !dialog_open {
        term.focused = is_focused;
    }
    if open_send {
        term.open_send_dialog();
    }
}

struct GridMetrics {
    origin: Pos2,
    cell: Vec2,
    rows: u16,
    cols: u16,
}

impl GridMetrics {
    /// View row and column under `pos`, clamped to the grid.
    fn cell_at(&self, pos: Pos2) -> (u16, u16) {
        let col = ((pos.x - self.origin.x) / self.cell.x).floor().max(0.0) as u16;
        let row = ((pos.y - self.origin.y) / self.cell.y).floor().max(0.0) as u16;
        (
            row.min(self.rows.saturating_sub(1)),
            col.min(self.cols.saturating_sub(1)),
        )
    }
}

/// Drag selects text, double click a word, triple click a line.
fn handle_selection(
    ui: &egui::Ui,
    response: &egui::Response,
    session: &mut TerminalSession,
    metrics: &GridMetrics,
) {
    let Ok(mut parser) = session.parser.lock() else {
        return;
    };
    let history = history_len(&mut parser);
    let top_line = history - session.scroll_offset.min(history);
    let at = |pos: Pos2| -> CellPos {
        let (row, col) = metrics.cell_at(pos);
        (top_line + row as usize, col)
    };
    let pointer = response.interact_pointer_pos();

    if response.drag_started_by(PointerButton::Primary) {
        if let Some(pos) = ui.input(|i| i.pointer.press_origin()) {
            session.selection = Some(Selection {
                anchor: at(pos),
                head: at(pos),
            });
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let (Some(pos), Some(selection)) = (pointer, session.selection.as_mut()) {
            selection.head = at(pos);
            // Dragging past an edge scrolls through the history.
            if pos.y < response.rect.top() {
                session.scroll_offset = (session.scroll_offset + 1).min(history);
                ui.ctx().request_repaint();
            } else if pos.y > response.rect.bottom() {
                session.scroll_offset = session.scroll_offset.saturating_sub(1);
                ui.ctx().request_repaint();
            }
        }
    } else if response.triple_clicked() {
        if let Some(pos) = pointer {
            let line = at(pos).0;
            session.selection = Some(Selection {
                anchor: (line, 0),
                head: (line, metrics.cols.saturating_sub(1)),
            });
        }
    } else if response.double_clicked() {
        if let Some(pos) = pointer {
            let (row, col) = metrics.cell_at(pos);
            let line = top_line + row as usize;
            parser.screen_mut().set_scrollback(history - top_line);
            let screen = parser.screen();
            let word: Vec<bool> = (0..screen.size().1)
                .map(|c| {
                    screen.cell(row, c).is_some_and(|cell| {
                        cell.is_wide_continuation() || !cell.contents().trim().is_empty()
                    })
                })
                .collect();
            let (from, to) = word_bounds(&word, col);
            session.selection = Some(Selection {
                anchor: (line, from),
                head: (line, to),
            });
        }
    } else if response.clicked() {
        session.selection = None;
    }
}

fn encode_key(key: Key, modifiers: egui::Modifiers) -> Option<Vec<u8>> {
    if modifiers.ctrl && !modifiers.alt && !modifiers.shift {
        let ctrl_byte = match key {
            Key::A => Some(0x01),
            Key::B => Some(0x02),
            Key::C => Some(0x03),
            Key::D => Some(0x04),
            Key::E => Some(0x05),
            Key::F => Some(0x06),
            Key::G => Some(0x07),
            Key::H => Some(0x08),
            Key::K => Some(0x0B),
            Key::L => Some(0x0C),
            Key::N => Some(0x0E),
            Key::P => Some(0x10),
            Key::R => Some(0x12),
            Key::U => Some(0x15),
            Key::W => Some(0x17),
            Key::Z => Some(0x1A),
            _ => None,
        };
        if let Some(b) = ctrl_byte {
            return Some(vec![b]);
        }
    }

    let bytes: &[u8] = match key {
        Key::Enter => b"\r",
        Key::Backspace => b"\x7f",
        Key::Tab => b"\t",
        Key::Escape => b"\x1b",
        Key::ArrowUp => b"\x1b[A",
        Key::ArrowDown => b"\x1b[B",
        Key::ArrowRight => b"\x1b[C",
        Key::ArrowLeft => b"\x1b[D",
        Key::Home => b"\x1b[H",
        Key::End => b"\x1b[F",
        Key::Delete => b"\x1b[3~",
        Key::PageUp => b"\x1b[5~",
        Key::PageDown => b"\x1b[6~",
        _ => return None,
    };
    Some(bytes.to_vec())
}

fn vt_color_to_egui(color: vt100::Color, is_fg: bool) -> Color32 {
    match color {
        vt100::Color::Default => {
            if is_fg {
                TERM_FG
            } else {
                TERM_BG
            }
        }
        vt100::Color::Rgb(r, g, b) => Color32::from_rgb(r, g, b),
        vt100::Color::Idx(idx) => ansi_256_color(idx),
    }
}

fn ansi_256_color(idx: u8) -> Color32 {
    const ANSI_16: [(u8, u8, u8); 16] = [
        (24, 26, 36),    // Black
        (247, 118, 142), // Red
        (158, 206, 106), // Green
        (224, 175, 104), // Yellow
        (122, 162, 247), // Blue
        (187, 154, 247), // Magenta
        (125, 207, 255), // Cyan
        (192, 202, 245), // White
        (86, 95, 137),   // Bright Black
        (255, 137, 157), // Bright Red
        (175, 224, 128), // Bright Green
        (240, 195, 120), // Bright Yellow
        (140, 180, 255), // Bright Blue
        (205, 175, 255), // Bright Magenta
        (150, 225, 255), // Bright Cyan
        (235, 240, 255), // Bright White
    ];
    if idx < 16 {
        let (r, g, b) = ANSI_16[idx as usize];
        return Color32::from_rgb(r, g, b);
    }
    if idx < 232 {
        let n = idx - 16;
        let r = (n / 36) * 51;
        let g = ((n % 36) / 6) * 51;
        let b = (n % 6) * 51;
        return Color32::from_rgb(r, g, b);
    }
    let gray = 8 + (idx - 232) * 10;
    Color32::from_rgb(gray, gray, gray)
}
