use std::path::Path;

use egui::{ComboBox, RichText, Ui};

use crate::core::firmware_patcher::TARGETS;
use crate::lang::Language;
use crate::ui::theme::semantic_colors;
use crate::ui::widgets::{PathRowAction, callout, file_queue_list, path_row, section_heading};

#[derive(Debug, Clone)]
pub struct FirmwareViewState {
    pub items: Vec<String>,
    pub selected: Vec<bool>,
    pub target_index: usize,
    pub patch_rsv: bool,
}

impl Default for FirmwareViewState {
    fn default() -> Self {
        let default_idx = TARGETS.iter().position(|(kg, _)| *kg == 11).unwrap_or(11);
        Self {
            items: Vec::new(),
            selected: Vec::new(),
            target_index: default_idx,
            patch_rsv: true,
        }
    }
}

impl FirmwareViewState {
    pub fn target_key_gen(&self) -> u8 {
        TARGETS.get(self.target_index).map_or(11, |(kg, _)| *kg)
    }

    pub fn validation_error(
        &self,
        prod_keys: &str,
        output_dir: &str,
        lang: Language,
    ) -> Option<String> {
        let prod = prod_keys.trim();
        let out = output_dir.trim();
        if prod.is_empty() || !Path::new(prod).is_file() {
            return Some(lang.t("errProd").into());
        }
        if self.items.is_empty() {
            return Some(lang.t("errNoFiles").into());
        }
        if self.items.iter().any(|f| !Path::new(f).is_file()) {
            return Some(lang.t("errMissing").into());
        }
        if out.is_empty() {
            return Some(lang.t("errOut").into());
        }
        None
    }
}

pub enum FirmwareUiAction {
    AddFiles,
    BrowseOutput,
    OpenKeysModal,
    SettingsChanged,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    state: &mut FirmwareViewState,
    output_dir: &mut String,
    prod_keys_valid: bool,
    lang: Language,
    busy: bool,
    actions: &mut Vec<FirmwareUiAction>,
) {
    let sem = semantic_colors(ui.visuals());

    ui.heading(lang.t("tabFirmware"));
    ui.add_space(4.0);
    callout(ui, sem.warn, lang.t("fwNote"), None);
    ui.add_space(8.0);

    if !prod_keys_valid {
        if callout(
            ui,
            sem.err,
            lang.t("keysHint"),
            Some(lang.t("keysConfigure")),
        ) {
            actions.push(FirmwareUiAction::OpenKeysModal);
        }
        ui.add_space(8.0);
    }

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
            actions.push(FirmwareUiAction::AddFiles);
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
        "fw_queue",
        &state.items,
        &mut state.selected,
        lang.t("emptyQueueHint"),
        !busy,
    );

    ui.add_space(10.0);
    ui.separator();

    section_heading(ui, lang.t("conversion"));
    ui.horizontal_wrapped(|ui| {
        ui.label(lang.t("fwTarget"));
        let (cur_kg, cur_fw) = TARGETS[state.target_index];
        let selected_text = lang.fmt("fwTargetItem", &[cur_fw, &cur_kg.to_string()]);
        ui.add_enabled_ui(!busy, |ui| {
            ComboBox::from_id_salt("fw_target_combo")
                .width(280.0)
                .selected_text(selected_text)
                .show_ui(ui, |ui| {
                    for (idx, &(kg, fw)) in TARGETS.iter().enumerate() {
                        let text = lang.fmt("fwTargetItem", &[fw, &kg.to_string()]);
                        ui.selectable_value(&mut state.target_index, idx, text);
                    }
                });
        });
    });

    ui.add_space(4.0);
    ui.add_enabled(
        !busy,
        egui::Checkbox::new(&mut state.patch_rsv, lang.t("fwPatchRsv")),
    );

    ui.add_space(8.0);
    match path_row(
        ui,
        "fw_out",
        lang.t("outputFolder"),
        output_dir,
        lang.t("browse"),
        None,
        "patched",
        !busy,
    ) {
        PathRowAction::Browse => actions.push(FirmwareUiAction::BrowseOutput),
        PathRowAction::Changed => actions.push(FirmwareUiAction::SettingsChanged),
        _ => {}
    }

    let _ = RichText::new("");
}
