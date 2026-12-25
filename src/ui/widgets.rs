use egui::{
    Align, Button, Color32, CornerRadius, Frame, Margin, RichText, Stroke, TextEdit, Ui, Vec2,
};

use crate::ui::theme::{ACCENT_FILL, ACCENT_INK, semantic_colors};

/// Primary Crimson CTA button (one per workspace view, visually unmistakable).
pub fn primary_button(
    ui: &mut Ui,
    label: &str,
    enabled: bool,
    disabled_reason: Option<&str>,
) -> bool {
    let btn = Button::new(RichText::new(label).color(ACCENT_INK).strong())
        .fill(ACCENT_FILL)
        .min_size(Vec2::new(124.0, 34.0))
        .corner_radius(CornerRadius::same(6));
    let mut resp = ui.add_enabled(enabled, btn);
    if !enabled && let Some(reason) = disabled_reason {
        resp = resp.on_disabled_hover_text(reason);
    }
    resp.clicked()
}

/// Section header with clean sentence-case typography and bottom spacing.
pub fn section_heading(ui: &mut Ui, title: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(title).strong());
    ui.add_space(2.0);
}

/// Action returned by a single-line file/folder picker row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathRowAction {
    None,
    Browse,
    Clear,
    Changed,
}

/// Responsive file or folder input row: label + text input + Browse button (+ optional Clear button).
#[expect(
    clippy::too_many_arguments,
    reason = "UI row widget takes explicit localized labels and state references"
)]
pub fn path_row(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    value: &mut String,
    browse_label: &str,
    clear_label: Option<&str>,
    placeholder: &str,
    enabled: bool,
) -> PathRowAction {
    let mut action = PathRowAction::None;
    let narrow = ui.available_width() < 520.0;

    if narrow {
        ui.label(label);
    }

    ui.horizontal(|ui| {
        if !narrow {
            ui.add_sized(Vec2::new(148.0, 26.0), egui::Label::new(label).truncate());
        }

        let clear_w = if clear_label.is_some() { 68.0 } else { 0.0 };
        let browse_w = 88.0;
        let input_w = (ui.available_width() - browse_w - clear_w - 16.0).max(120.0);

        let edit = ui.add_enabled(
            enabled,
            TextEdit::singleline(value)
                .id_salt(id_salt)
                .hint_text(placeholder)
                .desired_width(input_w),
        );
        if edit.changed() {
            action = PathRowAction::Changed;
        }

        if ui
            .add_enabled(
                enabled,
                Button::new(browse_label).min_size(Vec2::new(browse_w, 26.0)),
            )
            .clicked()
        {
            action = PathRowAction::Browse;
        }

        if let Some(clr) = clear_label
            && ui
                .add_enabled(
                    enabled && !value.is_empty(),
                    Button::new(clr).min_size(Vec2::new(62.0, 26.0)),
                )
                .clicked()
        {
            action = PathRowAction::Clear;
        }
    });

    action
}

/// Well-styled list queue for DLC / Convert / Firmware files with multi-select and zero nested scrollbars.
pub fn file_queue_list(
    ui: &mut Ui,
    id_salt: &str,
    items: &[String],
    selected: &mut Vec<bool>,
    empty_hint: &str,
    enabled: bool,
) {
    if selected.len() != items.len() {
        selected.resize(items.len(), false);
    }
    let sem = semantic_colors(ui.visuals());

    Frame::NONE
        .fill(ui.visuals().extreme_bg_color)
        .stroke(Stroke::new(1.0, sem.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::same(8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if items.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(empty_hint).color(sem.muted));
                ui.add_space(10.0);
                return;
            }
            for (idx, item) in items.iter().enumerate() {
                ui.push_id((id_salt, item.as_str(), idx), |ui| {
                    let is_sel = selected[idx];
                    let row = ui.add_enabled(
                        enabled,
                        egui::Button::selectable(is_sel, RichText::new(item).monospace()),
                    );
                    if row.clicked() {
                        selected[idx] = !selected[idx];
                    }
                });
            }
        });
}

/// Compact inline callout strip (info/warning/error) with a colored left accent bar + message.
pub fn callout(ui: &mut Ui, accent: Color32, text: &str, action_btn: Option<&str>) -> bool {
    let mut clicked = false;
    let sem = semantic_colors(ui.visuals());

    Frame::NONE
        .fill(sem.surface_elevated)
        .stroke(Stroke::new(1.0, sem.hairline))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                // Draw a small vertical status bar paired with text (never color alone)
                let (rect, _) = ui.allocate_exact_size(Vec2::new(3.0, 18.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(2), accent);

                ui.with_layout(
                    egui::Layout::left_to_right(Align::Center).with_main_wrap(true),
                    |ui| {
                        ui.label(text);
                        if let Some(btn_label) = action_btn
                            && ui.button(btn_label).clicked()
                        {
                            clicked = true;
                        }
                    },
                );
            });
        });

    clicked
}
