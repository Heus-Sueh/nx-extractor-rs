use std::path::Path;

use egui::{RichText, Ui};

use crate::core::nup::is_nup;
use crate::core::nxformat::is_nx;
use crate::lang::Language;
use crate::ui::theme::semantic_colors;
use crate::ui::widgets::{PathRowAction, callout, file_queue_list, path_row, section_heading};

#[derive(Debug, Clone)]
pub struct ExtractViewState {
    pub base_file: String,
    pub update_file: String,
    pub dlc_files: Vec<String>,
    pub dlc_selected: Vec<bool>,
    pub exefs: bool,
    pub romfs: bool,
    pub nacp: bool,
    pub dlc_romfs: bool,
    pub path_filter: String,
}

impl Default for ExtractViewState {
    fn default() -> Self {
        Self {
            base_file: String::new(),
            update_file: String::new(),
            dlc_files: Vec::new(),
            dlc_selected: Vec::new(),
            exefs: true,
            romfs: true,
            nacp: true,
            dlc_romfs: true,
            path_filter: String::new(),
        }
    }
}

impl ExtractViewState {
    pub fn all_inputs_keyless(&self) -> bool {
        let mut any = false;
        for s in [&self.base_file, &self.update_file]
            .into_iter()
            .chain(self.dlc_files.iter())
        {
            let t = s.trim();
            if t.is_empty() {
                continue;
            }
            any = true;
            let p = Path::new(t);
            if !is_nup(p) && !is_nx(p) {
                return false;
            }
        }
        any
    }

    pub fn validation_error(
        &self,
        prod_keys: &str,
        title_keys: &str,
        output_dir: &str,
        lang: Language,
    ) -> Option<String> {
        let base = self.base_file.trim();
        let upd = self.update_file.trim();
        let prod = prod_keys.trim();
        let title = title_keys.trim();
        let out = output_dir.trim();

        if base.is_empty() && upd.is_empty() && self.dlc_files.is_empty() {
            return Some(lang.t("errNoInput").into());
        }
        if !self.all_inputs_keyless() && (prod.is_empty() || !Path::new(prod).is_file()) {
            return Some(lang.t("errProd").into());
        }
        if !title.is_empty() && !Path::new(title).is_file() {
            return Some(lang.t("errTitle").into());
        }
        for f in [base, upd]
            .into_iter()
            .filter(|s| !s.is_empty())
            .chain(self.dlc_files.iter().map(String::as_str))
        {
            if !Path::new(f).is_file() {
                return Some(lang.t("errMissing").into());
            }
        }
        if out.is_empty() {
            return Some(lang.t("errOut").into());
        }
        if !self.exefs && !self.romfs && !self.nacp && !self.dlc_romfs {
            return Some(lang.t("errNoSelection").into());
        }
        None
    }
}

pub enum ExtractUiAction {
    BrowseBase,
    BrowseUpdate,
    AddDlcFiles,
    BrowseOutput,
    OpenKeysModal,
    SettingsChanged,
}

#[allow(clippy::too_many_arguments)]
pub fn show(
    ui: &mut Ui,
    state: &mut ExtractViewState,
    output_dir: &mut String,
    prod_keys_valid: bool,
    lang: Language,
    busy: bool,
    actions: &mut Vec<ExtractUiAction>,
) {
    let sem = semantic_colors(ui.visuals());

    ui.heading(lang.t("tabExtract"));
    ui.label(RichText::new(lang.t("extractSubtitle")).color(sem.muted));
    ui.add_space(10.0);

    if !prod_keys_valid && !state.all_inputs_keyless() {
        if callout(
            ui,
            sem.warn,
            lang.t("keysHint"),
            Some(lang.t("keysConfigure")),
        ) {
            actions.push(ExtractUiAction::OpenKeysModal);
        }
        ui.add_space(8.0);
    }

    // Game sources
    section_heading(ui, lang.t("game"));
    match path_row(
        ui,
        "extract_base",
        lang.t("baseGame"),
        &mut state.base_file,
        lang.t("browse"),
        Some(lang.t("clear")),
        "NSP / NSZ / XCI / XCZ / NUP / NX",
        !busy,
    ) {
        PathRowAction::Browse => actions.push(ExtractUiAction::BrowseBase),
        PathRowAction::Clear => state.base_file.clear(),
        _ => {}
    }

    match path_row(
        ui,
        "extract_update",
        lang.t("update"),
        &mut state.update_file,
        lang.t("browse"),
        Some(lang.t("clear")),
        "NSP / NSZ / XCI / XCZ",
        !busy,
    ) {
        PathRowAction::Browse => actions.push(ExtractUiAction::BrowseUpdate),
        PathRowAction::Clear => state.update_file.clear(),
        _ => {}
    }

    ui.add_space(10.0);
    ui.separator();

    // DLC section
    ui.horizontal_wrapped(|ui| {
        section_heading(
            ui,
            &format!("{} ({})", lang.t("dlc"), state.dlc_files.len()),
        );
        ui.add_space(8.0);
        if ui
            .add_enabled(!busy, egui::Button::new(lang.t("add")))
            .clicked()
        {
            actions.push(ExtractUiAction::AddDlcFiles);
        }
        let any_selected = state.dlc_selected.iter().any(|&s| s);
        if ui
            .add_enabled(!busy && any_selected, egui::Button::new(lang.t("remove")))
            .clicked()
        {
            let mut i = 0;
            state.dlc_files.retain(|_| {
                let keep = !state.dlc_selected.get(i).copied().unwrap_or(false);
                i += 1;
                keep
            });
            state.dlc_selected.clear();
        }
        if ui
            .add_enabled(
                !busy && !state.dlc_files.is_empty(),
                egui::Button::new(lang.t("clearList")),
            )
            .clicked()
        {
            state.dlc_files.clear();
            state.dlc_selected.clear();
        }
    });

    file_queue_list(
        ui,
        "dlc_queue",
        &state.dlc_files,
        &mut state.dlc_selected,
        lang.t("emptyDlcHint"),
        !busy,
    );

    ui.add_space(10.0);
    ui.separator();

    // Output section
    section_heading(ui, lang.t("output"));
    match path_row(
        ui,
        "extract_out",
        lang.t("folder"),
        output_dir,
        lang.t("browse"),
        None,
        "extracted",
        !busy,
    ) {
        PathRowAction::Browse => actions.push(ExtractUiAction::BrowseOutput),
        PathRowAction::Changed => actions.push(ExtractUiAction::SettingsChanged),
        _ => {}
    }

    ui.add_space(6.0);
    // Quick selective extraction presets
    ui.horizontal_wrapped(|ui| {
        let is_all = state.exefs && state.romfs && state.nacp && state.dlc_romfs;
        let is_exe_rom = state.exefs && state.romfs && !state.nacp && !state.dlc_romfs;
        let is_rom_only = !state.exefs && state.romfs && !state.nacp && !state.dlc_romfs;
        let is_exe_only = state.exefs && !state.romfs && !state.nacp && !state.dlc_romfs;

        if ui
            .add_enabled(!busy, egui::Button::selectable(is_all, lang.t("presetAll")))
            .clicked()
        {
            state.exefs = true;
            state.romfs = true;
            state.nacp = true;
            state.dlc_romfs = true;
        }
        if ui
            .add_enabled(
                !busy,
                egui::Button::selectable(is_exe_rom, lang.t("presetExeRom")),
            )
            .clicked()
        {
            state.exefs = true;
            state.romfs = true;
            state.nacp = false;
            state.dlc_romfs = false;
        }
        if ui
            .add_enabled(
                !busy,
                egui::Button::selectable(is_rom_only, lang.t("presetRomOnly")),
            )
            .clicked()
        {
            state.exefs = false;
            state.romfs = true;
            state.nacp = false;
            state.dlc_romfs = false;
        }
        if ui
            .add_enabled(
                !busy,
                egui::Button::selectable(is_exe_only, lang.t("presetExeOnly")),
            )
            .clicked()
        {
            state.exefs = true;
            state.romfs = false;
            state.nacp = false;
            state.dlc_romfs = false;
        }
    });

    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.add_enabled(!busy, egui::Checkbox::new(&mut state.exefs, "ExeFS"));
        ui.add_enabled(!busy, egui::Checkbox::new(&mut state.romfs, "RomFS"));
        ui.add_enabled(
            !busy,
            egui::Checkbox::new(&mut state.nacp, lang.t("nacpIcons")),
        );
        ui.add_enabled(
            !busy,
            egui::Checkbox::new(&mut state.dlc_romfs, "DLC RomFS"),
        );
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(lang.t("selectiveFilter"))
                .small()
                .color(sem.muted),
        );
    });
    ui.horizontal(|ui| {
        let clear_w = 68.0;
        let input_w = (ui.available_width() - clear_w - 8.0).max(160.0);
        ui.add_enabled(
            !busy,
            egui::TextEdit::singleline(&mut state.path_filter)
                .id_salt("extract_path_filter")
                .hint_text(lang.t("selectiveFilterHint"))
                .desired_width(input_w),
        );
        if ui
            .add_enabled(
                !busy && !state.path_filter.is_empty(),
                egui::Button::new(lang.t("clear")).min_size(egui::vec2(62.0, 26.0)),
            )
            .clicked()
        {
            state.path_filter.clear();
        }
    });
}
