use std::path::PathBuf;

use egui::{Align, Id, Layout, Modal, RichText, Vec2};

use crate::lang::Language;
use crate::ui::theme::semantic_colors;
use crate::ui::widgets::{PathRowAction, path_row, primary_button};

#[derive(Debug, Clone)]
pub enum NoticeModal {
    Completed {
        message: String,
        output_dir: PathBuf,
    },
    Error {
        title: String,
        message: String,
    },
}

pub enum KeysModalAction {
    None,
    BrowseProd,
    BrowseTitle,
    AutoDetect,
    Changed,
    Close,
}

/// Modal dialog for configuring `prod.keys` and optional `title.keys`.
pub fn show_keys_modal(
    ctx: &egui::Context,
    prod_keys: &mut String,
    title_keys: &mut String,
    lang: Language,
    busy: bool,
) -> KeysModalAction {
    let mut action = KeysModalAction::None;
    let resp = Modal::new(Id::unique("keys_modal")).show(ctx, |ui| {
        ui.set_width(520.0_f32.min(ctx.content_rect().width() - 48.0));
        let sem = semantic_colors(ui.visuals());

        ui.heading(lang.t("keys"));
        ui.add_space(4.0);
        ui.label(RichText::new(lang.t("keysHint")).color(sem.muted));
        ui.add_space(12.0);

        match path_row(
            ui,
            "modal_prod_keys",
            "prod.keys",
            prod_keys,
            lang.t("browse"),
            Some(lang.t("clear")),
            "~/.switch/prod.keys",
            !busy,
        ) {
            PathRowAction::Browse => action = KeysModalAction::BrowseProd,
            PathRowAction::Clear => {
                prod_keys.clear();
                action = KeysModalAction::Changed;
            }
            PathRowAction::Changed => action = KeysModalAction::Changed,
            PathRowAction::None => {}
        }

        ui.add_space(6.0);
        match path_row(
            ui,
            "modal_title_keys",
            lang.t("titleKeysOpt"),
            title_keys,
            lang.t("browse"),
            Some(lang.t("clear")),
            "~/.switch/title.keys",
            !busy,
        ) {
            PathRowAction::Browse => action = KeysModalAction::BrowseTitle,
            PathRowAction::Clear => {
                title_keys.clear();
                action = KeysModalAction::Changed;
            }
            PathRowAction::Changed => action = KeysModalAction::Changed,
            PathRowAction::None => {}
        }

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(8.0);

        let (auto_clicked, close_clicked) = egui::Sides::new().show(
            ui,
            |ui| {
                ui.add_enabled(!busy, egui::Button::new(lang.t("keysAutoDetect")))
                    .clicked()
            },
            |ui| primary_button(ui, lang.t("close"), true, None),
        );
        if auto_clicked {
            action = KeysModalAction::AutoDetect;
        } else if close_clicked {
            action = KeysModalAction::Close;
        }
    });

    if resp.should_close() {
        return KeysModalAction::Close;
    }
    action
}

pub enum LanguageModalAction {
    None,
    Selected(Language),
    Close,
}

/// Modal dialog for selecting one of the 5 supported interface languages.
pub fn show_language_modal(ctx: &egui::Context, current: Language) -> LanguageModalAction {
    let mut action = LanguageModalAction::None;
    let resp = Modal::new(Id::unique("language_modal")).show(ctx, |ui| {
        ui.set_width(320.0_f32.min(ctx.content_rect().width() - 48.0));
        ui.heading(current.t("language"));
        ui.add_space(4.0);
        ui.label(current.t("chooseLanguage"));
        ui.add_space(10.0);

        for lang in Language::ALL {
            let selected = lang == current;
            let btn = egui::Button::selectable(selected, lang.native_name())
                .min_size(Vec2::new(ui.available_width(), 30.0));
            if ui.add(btn).clicked() {
                action = LanguageModalAction::Selected(lang);
            }
        }

        ui.add_space(12.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(current.t("close")).clicked() {
                action = LanguageModalAction::Close;
            }
        });
    });

    if resp.should_close() {
        return LanguageModalAction::Close;
    }
    action
}

pub enum NoticeModalAction {
    None,
    OpenFolder(PathBuf),
    Dismiss,
}

/// Modal dialog for completion confirmation (with "Open output folder") or actionable errors.
pub fn show_notice_modal(
    ctx: &egui::Context,
    notice: &NoticeModal,
    lang: Language,
) -> NoticeModalAction {
    let mut action = NoticeModalAction::None;
    let resp = Modal::new(Id::unique("notice_modal")).show(ctx, |ui| {
        ui.set_width(440.0_f32.min(ctx.content_rect().width() - 48.0));
        let sem = semantic_colors(ui.visuals());

        match notice {
            NoticeModal::Completed {
                message,
                output_dir,
            } => {
                ui.heading(RichText::new(lang.t("logDone")).color(sem.ok));
                ui.add_space(8.0);
                ui.label(message);
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, lang.t("openFolder"), true, None) {
                        action = NoticeModalAction::OpenFolder(output_dir.clone());
                    }
                    ui.add_space(6.0);
                    if ui.button(lang.t("close")).clicked() {
                        action = NoticeModalAction::Dismiss;
                    }
                });
            }
            NoticeModal::Error { title, message } => {
                ui.heading(RichText::new(title).color(sem.err));
                ui.add_space(8.0);
                ui.label(message);
                ui.add_space(14.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary_button(ui, lang.t("close"), true, None) {
                        action = NoticeModalAction::Dismiss;
                    }
                });
            }
        }
    });

    if resp.should_close() {
        return NoticeModalAction::Dismiss;
    }
    action
}
