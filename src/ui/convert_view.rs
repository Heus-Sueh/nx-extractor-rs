use std::path::Path;

use egui::{DragValue, RadioButton, RichText, Ui};

use crate::core::converter::ConvertTarget;
use crate::core::nup::is_nup;
use crate::core::nxformat::is_nx;
use crate::lang::Language;
use crate::ui::theme::semantic_colors;
use crate::ui::widgets::{PathRowAction, callout, file_queue_list, path_row, section_heading};

#[derive(Debug, Clone)]
pub struct ConvertViewState {
    pub items: Vec<String>,
    pub selected: Vec<bool>,
    pub target: ConvertTarget,
    pub zstd_level: i32,
}

impl Default for ConvertViewState {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            selected: Vec::new(),
            target: ConvertTarget::Nsp,
            zstd_level: 18,
        }
    }
}

impl ConvertViewState {
    pub fn needs_keys(&self) -> bool {
        matches!(self.target, ConvertTarget::Nsp | ConvertTarget::Nsz)
    }

    pub fn validation_error(
        &self,
        prod_keys: &str,
        output_dir: &str,
        lang: Language,
    ) -> Option<String> {
        let prod = prod_keys.trim();
        let out = output_dir.trim();

        if self.needs_keys() && (prod.is_empty() || !Path::new(prod).is_file()) {
            return Some(lang.t("errProd").into());
        }
        if self.items.is_empty() {
            return Some(lang.t("errNoFiles").into());
        }
        match self.target {
            ConvertTarget::Nup => {
                if self.items.iter().any(|f| {
                    !Path::new(f).is_dir() && !(Path::new(f).is_file() && is_nx(Path::new(f)))
                }) {
                    return Some(lang.t("errNotFolder").into());
                }
            }
            ConvertTarget::Nx => {
                if self.items.iter().any(|f| {
                    !Path::new(f).is_dir() && !(Path::new(f).is_file() && is_nup(Path::new(f)))
                }) {
                    return Some(lang.t("errNxInputs").into());
                }
            }
            ConvertTarget::Nsp | ConvertTarget::Nsz => {
                if self.items.iter().any(|f| !Path::new(f).is_file()) {
                    return Some(lang.t("errMissing").into());
                }
            }
        }
        if out.is_empty() {
            return Some(lang.t("errOut").into());
        }
        None
    }
}

pub enum ConvertUiAction {
    AddFiles,
    AddFolder,
    BrowseOutput,
    OpenKeysModal,
    SettingsChanged,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    state: &mut ConvertViewState,
    output_dir: &mut String,
    prod_keys_valid: bool,
    lang: Language,
    busy: bool,
    actions: &mut Vec<ConvertUiAction>,
) {
    let sem = semantic_colors(ui.visuals());

    ui.heading(lang.t("tabConvert"));
    ui.label(RichText::new(lang.t("convertSubtitle")).color(sem.muted));
    ui.add_space(10.0);

    if state.needs_keys() && !prod_keys_valid {
        if callout(
            ui,
            sem.warn,
            lang.t("keysHint"),
            Some(lang.t("keysConfigure")),
        ) {
            actions.push(ConvertUiAction::OpenKeysModal);
        }
        ui.add_space(8.0);
    }

    // Queue controls
    ui.horizontal_wrapped(|ui| {
        section_heading(
            ui,
            &format!("{} ({})", lang.t("filesGroup"), state.items.len()),
        );
    });
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(!busy, egui::Button::new(lang.t("add")))
            .clicked()
        {
            actions.push(ConvertUiAction::AddFiles);
        }
        if ui
            .add_enabled(!busy, egui::Button::new(lang.t("addFolder")))
            .clicked()
        {
            actions.push(ConvertUiAction::AddFolder);
        }
        let any_selected = state.selected.iter().any(|&s| s);
        if ui
            .add_enabled(!busy && any_selected, egui::Button::new(lang.t("remove")))
            .clicked()
        {
            let mut i = 0;
            state.items.retain(|_| {
                let keep = !state.selected.get(i).copied().unwrap_or(false);
                i += 1;
                keep
            });
            state.selected.clear();
        }
        if ui
            .add_enabled(
                !busy && !state.items.is_empty(),
                egui::Button::new(lang.t("clearList")),
            )
            .clicked()
        {
            state.items.clear();
            state.selected.clear();
        }
    });

    file_queue_list(
        ui,
        "convert_queue",
        &state.items,
        &mut state.selected,
        lang.t("emptyQueueHint"),
        !busy,
    );

    ui.add_space(10.0);
    ui.separator();

    // Target format & zstd level
    section_heading(ui, lang.t("conversion"));
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(
                !busy,
                RadioButton::new(state.target == ConvertTarget::Nsp, lang.t("toNsp")),
            )
            .clicked()
        {
            state.target = ConvertTarget::Nsp;
        }
        if ui
            .add_enabled(
                !busy,
                RadioButton::new(state.target == ConvertTarget::Nsz, lang.t("toNsz")),
            )
            .clicked()
        {
            state.target = ConvertTarget::Nsz;
        }
        if ui
            .add_enabled(
                !busy,
                RadioButton::new(state.target == ConvertTarget::Nup, lang.t("toNup")),
            )
            .clicked()
        {
            state.target = ConvertTarget::Nup;
        }
        if ui
            .add_enabled(
                !busy,
                RadioButton::new(state.target == ConvertTarget::Nx, lang.t("toNx")),
            )
            .clicked()
        {
            state.target = ConvertTarget::Nx;
        }
    });

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let level_enabled = !busy && state.target == ConvertTarget::Nsz;
        ui.add_enabled(level_enabled, egui::Label::new(lang.t("zstdLevel")));
        ui.add_enabled(
            level_enabled,
            DragValue::new(&mut state.zstd_level).range(1..=22),
        );
    });

    ui.add_space(8.0);
    match path_row(
        ui,
        "convert_out",
        lang.t("outputFolder"),
        output_dir,
        lang.t("browse"),
        None,
        "converted",
        !busy,
    ) {
        PathRowAction::Browse => actions.push(ConvertUiAction::BrowseOutput),
        PathRowAction::Changed => actions.push(ConvertUiAction::SettingsChanged),
        _ => {}
    }
}
