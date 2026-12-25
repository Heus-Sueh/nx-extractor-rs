pub mod convert_view;
pub mod extract_view;
pub mod firmware_view;
pub mod modals;
pub mod theme;
pub mod widgets;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use egui::{
    Align, Color32, CornerRadius, Frame, Key, KeyboardShortcut, Layout, Margin, Modifiers,
    ProgressBar, RichText, ScrollArea, Stroke, TextureHandle, TextureOptions, Ui, Vec2,
};

use crate::core::TaskReporter;
use crate::core::converter::{ConvertOptions, convert_item};
use crate::core::extractor::{ExtractOptions, run_extract};
use crate::core::firmware_patcher::{FirmwarePatchOptions, patch_firmware_file};
use crate::lang::Language;
use crate::platform;
use crate::settings::{AppSettings, ThemeMode};
use crate::ui::convert_view::{ConvertUiAction, ConvertViewState};
use crate::ui::extract_view::{ExtractUiAction, ExtractViewState};
use crate::ui::firmware_view::{FirmwareUiAction, FirmwareViewState};
use crate::ui::modals::{
    KeysModalAction, LanguageModalAction, NoticeModal, NoticeModalAction, show_keys_modal,
    show_language_modal, show_notice_modal,
};
use crate::ui::theme::{ACCENT_FILL, apply_theme_mode, configure_context, semantic_colors};
use crate::ui::widgets::primary_button;

const ICON_LIGHT_PNG: &[u8] = include_bytes!("../../docs/icon.png");
const ICON_DARK_PNG: &[u8] = include_bytes!("../../docs/icon-dark.png");

const SHORTCUT_TAB_1: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const SHORTCUT_TAB_2: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num2);
const SHORTCUT_TAB_3: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num3);
const SHORTCUT_KEYS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::K);
const SHORTCUT_RUN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Enter);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Extract,
    Convert,
    Firmware,
}

#[derive(Debug, Clone, Copy)]
enum DialogTarget {
    ProdKeys,
    TitleKeys,
    ExtractBase,
    ExtractUpdate,
    ExtractDlc,
    ExtractOut,
    ConvertFiles,
    ConvertFolder,
    ConvertOut,
    FirmwareFiles,
    FirmwareOut,
}

struct DialogResult {
    target: DialogTarget,
    paths: Vec<PathBuf>,
}

enum WorkerEvent {
    Log(String),
    Progress(f32),
    Finished {
        notice: NoticeModal,
        last_output: Option<PathBuf>,
    },
}

struct ChannelReporter {
    tx: mpsc::Sender<WorkerEvent>,
    ctx: egui::Context,
    total: AtomicU64,
    value: AtomicU64,
    shown_permille: AtomicI32,
}

impl ChannelReporter {
    fn new(tx: mpsc::Sender<WorkerEvent>, ctx: egui::Context) -> Self {
        Self {
            tx,
            ctx,
            total: AtomicU64::new(0),
            value: AtomicU64::new(0),
            shown_permille: AtomicI32::new(-1),
        }
    }

    fn emit_progress(&self) {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return;
        }
        let val = self.value.load(Ordering::Relaxed);
        let permille = ((val.saturating_mul(1000) / total).min(1000)) as i32;
        if self.shown_permille.swap(permille, Ordering::Relaxed) != permille {
            let _ = self
                .tx
                .send(WorkerEvent::Progress(permille as f32 / 1000.0));
            self.ctx.request_repaint();
        }
    }
}

impl TaskReporter for ChannelReporter {
    fn log(&self, message: &str) {
        let _ = self.tx.send(WorkerEvent::Log(message.to_owned()));
        self.ctx.request_repaint();
    }

    fn set_total(&self, total: u64) {
        self.total.store(total, Ordering::Relaxed);
        self.value.store(0, Ordering::Relaxed);
        self.shown_permille.store(-1, Ordering::Relaxed);
        self.emit_progress();
    }

    fn report(&self, current: u64) {
        self.value.store(current, Ordering::Relaxed);
        self.emit_progress();
    }

    fn report_add(&self, delta: u64) {
        self.value.fetch_add(delta, Ordering::Relaxed);
        self.emit_progress();
    }
}

pub struct NxApp {
    pub settings: AppSettings,
    pub tab: ActiveTab,
    pub extract: ExtractViewState,
    pub convert: ConvertViewState,
    pub firmware: FirmwareViewState,

    log_lines: Vec<String>,
    progress: f32,
    running: bool,
    last_output_dir: Option<PathBuf>,

    show_keys_modal: bool,
    show_language_modal: bool,
    notice_modal: Option<NoticeModal>,

    worker_rx: Option<mpsc::Receiver<WorkerEvent>>,
    dialog_rx: Option<mpsc::Receiver<DialogResult>>,

    icon_light: Option<TextureHandle>,
    icon_dark: Option<TextureHandle>,
}

impl NxApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let settings = AppSettings::load();
        Self::with_settings(&cc.egui_ctx, settings)
    }

    /// Construct the application with explicit settings (safe for headless tests without disk I/O).
    pub fn with_settings(ctx: &egui::Context, settings: AppSettings) -> Self {
        configure_context(ctx, settings.theme);
        let icon_light = load_embedded_icon(ctx, "nx_icon_light", ICON_LIGHT_PNG);
        let icon_dark = load_embedded_icon(ctx, "nx_icon_dark", ICON_DARK_PNG);

        Self {
            settings,
            tab: ActiveTab::Extract,
            extract: ExtractViewState::default(),
            convert: ConvertViewState::default(),
            firmware: FirmwareViewState::default(),
            log_lines: Vec::new(),
            progress: 0.0,
            running: false,
            last_output_dir: None,
            show_keys_modal: false,
            show_language_modal: false,
            notice_modal: None,
            worker_rx: None,
            dialog_rx: None,
            icon_light,
            icon_dark,
        }
    }

    fn lang(&self) -> Language {
        self.settings.language
    }

    fn prod_keys_valid(&self) -> bool {
        let p = self.settings.prod_keys.trim();
        !p.is_empty() && Path::new(p).is_file()
    }

    fn poll_background(&mut self) {
        if let Some(rx) = &self.worker_rx {
            let mut finished = false;
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    WorkerEvent::Log(line) => self.log_lines.push(line),
                    WorkerEvent::Progress(p) => self.progress = p.clamp(0.0, 1.0),
                    WorkerEvent::Finished {
                        notice,
                        last_output,
                    } => {
                        self.running = false;
                        if last_output.is_some() {
                            self.progress = 1.0;
                            self.last_output_dir = last_output;
                        }
                        self.notice_modal = Some(notice);
                        finished = true;
                    }
                }
            }
            if finished {
                self.worker_rx = None;
            }
        }

        let mut dialog_results = Vec::new();
        if let Some(rx) = &self.dialog_rx {
            while let Ok(res) = rx.try_recv() {
                dialog_results.push(res);
            }
        }
        if !dialog_results.is_empty() {
            self.dialog_rx = None;
            for res in dialog_results {
                self.apply_dialog_result(res);
            }
        }
    }

    fn apply_dialog_result(&mut self, res: DialogResult) {
        if res.paths.is_empty() {
            return;
        }
        let first = res.paths[0].to_string_lossy().into_owned();
        match res.target {
            DialogTarget::ProdKeys => {
                self.settings.prod_keys = first;
                self.settings.save();
            }
            DialogTarget::TitleKeys => {
                self.settings.title_keys = first;
                self.settings.save();
            }
            DialogTarget::ExtractBase => self.extract.base_file = first,
            DialogTarget::ExtractUpdate => self.extract.update_file = first,
            DialogTarget::ExtractDlc => {
                for p in res.paths {
                    push_unique(
                        &mut self.extract.dlc_files,
                        p.to_string_lossy().into_owned(),
                    );
                }
            }
            DialogTarget::ExtractOut => {
                self.settings.extract_out = first;
                self.settings.save();
            }
            DialogTarget::ConvertFiles | DialogTarget::ConvertFolder => {
                for p in res.paths {
                    push_unique(&mut self.convert.items, p.to_string_lossy().into_owned());
                }
            }
            DialogTarget::ConvertOut => {
                self.settings.convert_out = first;
                self.settings.save();
            }
            DialogTarget::FirmwareFiles => {
                for p in res.paths {
                    push_unique(&mut self.firmware.items, p.to_string_lossy().into_owned());
                }
            }
            DialogTarget::FirmwareOut => {
                self.settings.firmware_out = first;
                self.settings.save();
            }
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context, target: DialogTarget) {
        let start_dir = match target {
            DialogTarget::ExtractOut => non_empty_path(&self.settings.extract_out),
            DialogTarget::ConvertOut => non_empty_path(&self.settings.convert_out),
            DialogTarget::FirmwareOut => non_empty_path(&self.settings.firmware_out),
            _ => None,
        };

        let pick = move || -> Vec<PathBuf> {
            let mut dlg = rfd::FileDialog::new();
            if let Some(dir) = start_dir
                && dir.is_dir()
            {
                dlg = dlg.set_directory(dir);
            }
            match target {
                DialogTarget::ProdKeys | DialogTarget::TitleKeys => dlg
                    .add_filter("Keys", &["keys"])
                    .pick_file()
                    .into_iter()
                    .collect(),
                DialogTarget::ExtractBase | DialogTarget::ExtractUpdate => dlg
                    .add_filter("Switch ROMs", &["nsp", "nsz", "xci", "xcz", "nup", "nx"])
                    .pick_file()
                    .into_iter()
                    .collect(),
                DialogTarget::ExtractDlc
                | DialogTarget::ConvertFiles
                | DialogTarget::FirmwareFiles => dlg
                    .add_filter("Switch ROMs", &["nsp", "nsz", "xci", "xcz", "nup", "nx"])
                    .pick_files()
                    .unwrap_or_default(),
                DialogTarget::ExtractOut
                | DialogTarget::ConvertFolder
                | DialogTarget::ConvertOut
                | DialogTarget::FirmwareOut => dlg.pick_folder().into_iter().collect(),
            }
        };

        // macOS AppKit NSOpenPanel must run on the main thread; Linux/Windows run off-thread to avoid blocking frames.
        #[cfg(target_os = "macos")]
        {
            let paths = pick();
            self.apply_dialog_result(DialogResult { target, paths });
            ctx.request_repaint();
        }
        #[cfg(not(target_os = "macos"))]
        {
            let (tx, rx) = mpsc::channel();
            self.dialog_rx = Some(rx);
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let paths = pick();
                let _ = tx.send(DialogResult { target, paths });
                ctx.request_repaint();
            });
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        if self.running {
            return;
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }

        let mut settings_dirty = false;
        for path in dropped {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let fname = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let path_str = path.to_string_lossy().into_owned();

            if ext == "keys" {
                if fname.contains("title") {
                    self.settings.title_keys = path_str;
                } else {
                    self.settings.prod_keys = path_str;
                }
                settings_dirty = true;
                continue;
            }

            match self.tab {
                ActiveTab::Extract => {
                    if self.extract.base_file.trim().is_empty() && !fname.contains("dlc") {
                        self.extract.base_file = path_str;
                    } else if self.extract.update_file.trim().is_empty()
                        && (fname.contains("upd") || fname.contains("patch"))
                    {
                        self.extract.update_file = path_str;
                    } else {
                        push_unique(&mut self.extract.dlc_files, path_str);
                    }
                }
                ActiveTab::Convert => {
                    push_unique(&mut self.convert.items, path_str);
                }
                ActiveTab::Firmware => {
                    if path.is_file() {
                        push_unique(&mut self.firmware.items, path_str);
                    }
                }
            }
        }
        if settings_dirty {
            self.settings.save();
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_keys_modal || self.show_language_modal || self.notice_modal.is_some() {
            return;
        }
        if ctx.input_mut(|i| i.consume_shortcut(&SHORTCUT_TAB_1)) {
            self.tab = ActiveTab::Extract;
        } else if ctx.input_mut(|i| i.consume_shortcut(&SHORTCUT_TAB_2)) {
            self.tab = ActiveTab::Convert;
        } else if ctx.input_mut(|i| i.consume_shortcut(&SHORTCUT_TAB_3)) {
            self.tab = ActiveTab::Firmware;
        } else if ctx.input_mut(|i| i.consume_shortcut(&SHORTCUT_KEYS)) {
            self.show_keys_modal = true;
        } else if !self.running
            && self.current_validation_error().is_none()
            && ctx.input_mut(|i| i.consume_shortcut(&SHORTCUT_RUN))
        {
            self.start_active_task(ctx);
        }
    }

    fn current_validation_error(&self) -> Option<String> {
        let lang = self.lang();
        match self.tab {
            ActiveTab::Extract => self.extract.validation_error(
                &self.settings.prod_keys,
                &self.settings.title_keys,
                &self.settings.extract_out,
                lang,
            ),
            ActiveTab::Convert => self.convert.validation_error(
                &self.settings.prod_keys,
                &self.settings.convert_out,
                lang,
            ),
            ActiveTab::Firmware => self.firmware.validation_error(
                &self.settings.prod_keys,
                &self.settings.firmware_out,
                lang,
            ),
        }
    }

    fn active_cta_label(&self) -> &'static str {
        let lang = self.lang();
        match self.tab {
            ActiveTab::Extract => lang.t("extractBtn"),
            ActiveTab::Convert => lang.t("convertBtn"),
            ActiveTab::Firmware => lang.t("fwPatchBtn"),
        }
    }

    fn start_active_task(&mut self, ctx: &egui::Context) {
        if self.running {
            return;
        }
        let lang = self.lang();
        if let Some(err) = self.current_validation_error() {
            self.notice_modal = Some(NoticeModal::Error {
                title: lang.t("error").to_owned(),
                message: err,
            });
            return;
        }

        self.settings.save();
        self.log_lines.clear();
        self.progress = 0.0;
        self.running = true;

        let (tx, rx) = mpsc::channel();
        self.worker_rx = Some(rx);
        let reporter = Arc::new(ChannelReporter::new(tx.clone(), ctx.clone()));
        let wake_ctx = ctx.clone();

        match self.tab {
            ActiveTab::Extract => {
                let out_dir = PathBuf::from(self.settings.extract_out.trim());
                let opts = ExtractOptions {
                    prod_keys: non_empty_path(&self.settings.prod_keys),
                    title_keys: non_empty_path(&self.settings.title_keys),
                    output_dir: out_dir.clone(),
                    base_file: non_empty_path(&self.extract.base_file),
                    update_file: non_empty_path(&self.extract.update_file),
                    dlc_files: self.extract.dlc_files.iter().map(PathBuf::from).collect(),
                    exefs: self.extract.exefs,
                    romfs: self.extract.romfs,
                    nacp: self.extract.nacp,
                    dlc_romfs: self.extract.dlc_romfs,
                    path_filters: if self.extract.path_filter.trim().is_empty() {
                        Vec::new()
                    } else {
                        vec![self.extract.path_filter.clone()]
                    },
                    lang,
                };
                std::thread::spawn(move || {
                    let event = match run_extract(&opts, reporter.as_ref()) {
                        Ok(()) => WorkerEvent::Finished {
                            notice: NoticeModal::Completed {
                                message: lang.t("extractDone").to_owned(),
                                output_dir: out_dir.clone(),
                            },
                            last_output: Some(out_dir),
                        },
                        Err(err) => {
                            reporter.log(&format!("ERROR: {err}"));
                            WorkerEvent::Finished {
                                notice: NoticeModal::Error {
                                    title: lang.t("error").to_owned(),
                                    message: err.to_string(),
                                },
                                last_output: None,
                            }
                        }
                    };
                    let _ = tx.send(event);
                    wake_ctx.request_repaint();
                });
            }
            ActiveTab::Convert => {
                let inputs: Vec<PathBuf> = self.convert.items.iter().map(PathBuf::from).collect();
                let out_dir = PathBuf::from(self.settings.convert_out.trim());
                let opts = ConvertOptions {
                    prod_keys: non_empty_path(&self.settings.prod_keys),
                    title_keys: non_empty_path(&self.settings.title_keys),
                    output_dir: out_dir.clone(),
                    target: self.convert.target,
                    zstd_level: self.convert.zstd_level,
                    lang,
                };
                std::thread::spawn(move || {
                    let total = inputs.len();
                    let mut ok = 0usize;
                    for input in &inputs {
                        match convert_item(input, &opts, reporter.as_ref()) {
                            Ok(()) => ok += 1,
                            Err(err) => reporter.log(&format!("  ERROR: {err}")),
                        }
                    }
                    let ok_s = ok.to_string();
                    let tot_s = total.to_string();
                    reporter.log(&lang.fmt("convDoneLog", &[&ok_s, &tot_s]));
                    let event = WorkerEvent::Finished {
                        notice: NoticeModal::Completed {
                            message: lang.fmt("convDoneMsg", &[&ok_s, &tot_s]),
                            output_dir: out_dir.clone(),
                        },
                        last_output: Some(out_dir),
                    };
                    let _ = tx.send(event);
                    wake_ctx.request_repaint();
                });
            }
            ActiveTab::Firmware => {
                let inputs: Vec<PathBuf> = self.firmware.items.iter().map(PathBuf::from).collect();
                let out_dir = PathBuf::from(self.settings.firmware_out.trim());
                let opts = FirmwarePatchOptions {
                    prod_keys: PathBuf::from(self.settings.prod_keys.trim()),
                    title_keys: non_empty_path(&self.settings.title_keys),
                    output_dir: out_dir.clone(),
                    target_key_gen: self.firmware.target_key_gen(),
                    patch_required_system_version: self.firmware.patch_rsv,
                    lang,
                };
                std::thread::spawn(move || {
                    let total = inputs.len();
                    let mut ok = 0usize;
                    for input in &inputs {
                        match patch_firmware_file(input, &opts, reporter.as_ref()) {
                            Ok(()) => ok += 1,
                            Err(err) => reporter.log(&format!("  ERROR: {err}")),
                        }
                    }
                    let ok_s = ok.to_string();
                    let tot_s = total.to_string();
                    reporter.log(&lang.fmt("fwDoneLog", &[&ok_s, &tot_s]));
                    let event = WorkerEvent::Finished {
                        notice: NoticeModal::Completed {
                            message: lang.fmt("fwDoneMsg", &[&ok_s, &tot_s]),
                            output_dir: out_dir.clone(),
                        },
                        last_output: Some(out_dir),
                    };
                    let _ = tx.send(event);
                    wake_ctx.request_repaint();
                });
            }
        }
    }

    fn render_nav_item(&mut self, ui: &mut Ui, tab: ActiveTab, label: &str) {
        let selected = self.tab == tab;
        let sem = semantic_colors(ui.visuals());
        let text_color = if selected {
            ui.visuals().text_color()
        } else {
            sem.muted
        };
        let fill = if selected {
            sem.accent_soft_bg
        } else {
            Color32::TRANSPARENT
        };

        let btn = egui::Button::new(RichText::new(label).color(text_color).strong())
            .fill(fill)
            .stroke(Stroke::NONE)
            .corner_radius(CornerRadius::same(6))
            .min_size(Vec2::new(ui.available_width(), 34.0));
        let resp = ui.add(btn);
        if selected {
            let bar = egui::Rect::from_min_size(
                egui::pos2(resp.rect.left() + 2.0, resp.rect.top() + 6.0),
                Vec2::new(3.0, resp.rect.height() - 12.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), ACCENT_FILL);
        }
        if resp.clicked() {
            self.tab = tab;
        }
    }

    fn render_sidebar(&mut self, ui: &mut Ui) {
        let lang = self.lang();
        let sem = semantic_colors(ui.visuals());
        let dark = ui.visuals().dark_mode;

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let tex = if dark {
                self.icon_dark.as_ref()
            } else {
                self.icon_light.as_ref()
            };
            if let Some(t) = tex {
                ui.add(egui::Image::new(t).fit_to_exact_size(Vec2::splat(26.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("NX Extractor").strong());
                ui.label(
                    RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                        .small()
                        .color(sem.muted),
                );
            });
        });

        ui.add_space(12.0);
        ui.separator();
        ui.add_space(8.0);

        self.render_nav_item(ui, ActiveTab::Extract, lang.t("tabExtract"));
        self.render_nav_item(ui, ActiveTab::Convert, lang.t("tabConvert"));
        self.render_nav_item(ui, ActiveTab::Firmware, lang.t("tabFirmware"));

        // Bottom utility controls pinned to the bottom of the rail
        ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
            ui.add_space(4.0);

            // Language selector button
            let lang_btn =
                egui::Button::new(format!("{}: {}", lang.t("language"), lang.native_name()))
                    .min_size(Vec2::new(ui.available_width(), 28.0));
            if ui.add(lang_btn).clicked() {
                self.show_language_modal = true;
            }

            // Theme selector (System / Light / Dark)
            let theme_name = match self.settings.theme {
                ThemeMode::System => lang.t("themeSystem"),
                ThemeMode::Light => lang.t("themeLight"),
                ThemeMode::Dark => lang.t("themeDark"),
            };
            let theme_btn = egui::Button::new(format!("{}: {theme_name}", lang.t("theme")))
                .min_size(Vec2::new(ui.available_width(), 28.0));
            if ui.add(theme_btn).clicked() {
                self.settings.theme = match self.settings.theme {
                    ThemeMode::System => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Light,
                    ThemeMode::Light => ThemeMode::System,
                };
                apply_theme_mode(ui.ctx(), self.settings.theme);
                self.settings.save();
            }

            // Keys status button
            let keys_ok = self.prod_keys_valid();
            let (status_color, status_text) = if keys_ok {
                (sem.ok, format!("✓ {}", lang.t("keysReady")))
            } else {
                (sem.warn, format!("! {}", lang.t("keysMissing")))
            };
            let keys_btn = egui::Button::new(RichText::new(status_text).color(status_color))
                .min_size(Vec2::new(ui.available_width(), 30.0));
            if ui.add(keys_btn).clicked() {
                self.show_keys_modal = true;
            }

            ui.separator();
        });
    }

    fn render_compact_top_bar(&mut self, ui: &mut Ui) {
        let lang = self.lang();
        let sem = semantic_colors(ui.visuals());

        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.tab, ActiveTab::Extract, lang.t("tabExtract"));
            ui.selectable_value(&mut self.tab, ActiveTab::Convert, lang.t("tabConvert"));
            ui.selectable_value(&mut self.tab, ActiveTab::Firmware, lang.t("tabFirmware"));

            ui.separator();

            let keys_ok = self.prod_keys_valid();
            let color = if keys_ok { sem.ok } else { sem.warn };
            let text = if keys_ok {
                format!("✓ {}", lang.t("keys"))
            } else {
                format!("! {}", lang.t("keys"))
            };
            if ui.button(RichText::new(text).color(color)).clicked() {
                self.show_keys_modal = true;
            }

            if ui.button(lang.native_name()).clicked() {
                self.show_language_modal = true;
            }
        });
    }

    fn render_exec_dock(&mut self, ui: &mut Ui) {
        let lang = self.lang();
        let sem = semantic_colors(ui.visuals());
        let validation_err = self.current_validation_error();
        let can_run = !self.running && validation_err.is_none();
        let cta_label = self.active_cta_label();

        let mut start_clicked = false;
        let mut copy_clicked = false;
        let mut clear_log_clicked = false;
        let mut open_last_folder = false;

        ui.add_space(4.0);
        egui::Sides::new().show(
            ui,
            |ui| {
                ui.vertical(|ui| {
                    let status_text = if self.running {
                        format!(
                            "{} ({:.0}%)",
                            lang.t("statusRunning"),
                            self.progress * 100.0
                        )
                    } else if let Some(ref err) = validation_err {
                        err.clone()
                    } else {
                        lang.t("statusReady").to_owned()
                    };
                    let status_color = if self.running {
                        ui.visuals().text_color()
                    } else {
                        sem.muted
                    };
                    ui.label(RichText::new(status_text).small().color(status_color));

                    let bar_w = ui.available_width().max(120.0);
                    let mut bar = ProgressBar::new(self.progress)
                        .desired_width(bar_w)
                        .desired_height(8.0)
                        .fill(ACCENT_FILL);
                    if self.running {
                        bar = bar.animate(true);
                    }
                    ui.add(bar);
                });
            },
            |ui| {
                if primary_button(
                    ui,
                    cta_label,
                    can_run,
                    if self.running {
                        Some(lang.t("statusRunning"))
                    } else {
                        validation_err.as_deref()
                    },
                ) {
                    start_clicked = true;
                }
            },
        );

        ui.add_space(6.0);
        egui::Sides::new().show(
            ui,
            |ui| {
                ui.label(
                    RichText::new(lang.t("activityLog"))
                        .small()
                        .color(sem.muted),
                );
            },
            |ui| {
                ui.horizontal(|ui| {
                    if self.last_output_dir.is_some()
                        && ui.small_button(lang.t("openFolder")).clicked()
                    {
                        open_last_folder = true;
                    }
                    if !self.log_lines.is_empty() && ui.small_button(lang.t("copyLog")).clicked() {
                        copy_clicked = true;
                    }
                    if !self.log_lines.is_empty()
                        && !self.running
                        && ui.small_button(lang.t("clear")).clicked()
                    {
                        clear_log_clicked = true;
                    }
                });
            },
        );

        ui.add_space(4.0);
        Frame::NONE
            .fill(ui.visuals().extreme_bg_color)
            .stroke(Stroke::new(1.0, sem.hairline))
            .corner_radius(CornerRadius::same(6))
            .inner_margin(Margin::same(8))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let avail_h = ui.available_height().max(72.0);
                ScrollArea::vertical()
                    .id_salt("activity_log_scroll")
                    .max_height(avail_h)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.log_lines.is_empty() {
                            ui.label(
                                RichText::new(lang.t("logEmptyHint"))
                                    .monospace()
                                    .color(sem.muted),
                            );
                        } else {
                            for line in &self.log_lines {
                                let color = if line.trim_start().starts_with("ERROR") {
                                    sem.err
                                } else if line.trim_start().starts_with("[!]") {
                                    sem.warn
                                } else {
                                    ui.visuals().text_color()
                                };
                                ui.label(RichText::new(line).monospace().color(color));
                            }
                        }
                    });
            });

        if start_clicked {
            self.start_active_task(ui.ctx());
        }
        if copy_clicked {
            ui.ctx().copy_text(self.log_lines.join("\n"));
        }
        if clear_log_clicked {
            self.log_lines.clear();
            self.progress = 0.0;
        }
        if open_last_folder && let Some(dir) = &self.last_output_dir {
            let _ = platform::open_in_file_manager(dir);
        }
    }

    fn render_drop_overlay(&self, ctx: &egui::Context) {
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering || self.running {
            return;
        }
        let rect = ctx.content_rect();
        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop_overlay"),
        ));
        painter.rect_filled(rect, 0.0, Color32::from_black_alpha(150));
        let box_rect = rect.shrink(24.0);
        painter.rect_stroke(
            box_rect,
            CornerRadius::same(10),
            Stroke::new(2.0, ACCENT_FILL),
            egui::StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            self.lang().t("dropOverlay"),
            egui::TextStyle::Heading.resolve(&ctx.global_style()),
            Color32::WHITE,
        );
    }
}

impl eframe::App for NxApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll_background();
        self.handle_dropped_files(&ctx);
        self.handle_shortcuts(&ctx);

        let sem = semantic_colors(ui.visuals());
        let wide_layout = ui.available_width() >= 760.0;

        // 1. Navigation panel (left rail on desktop widths, compact top bar on narrow viewports)
        if wide_layout {
            egui::Panel::left("nav_rail")
                .resizable(true)
                .default_size(204.0)
                .size_range(176.0..=256.0)
                .frame(
                    Frame::side_top_panel(ui.style())
                        .fill(sem.surface_elevated)
                        .inner_margin(Margin::symmetric(12, 10)),
                )
                .show(ui, |ui| self.render_sidebar(ui));
        } else {
            egui::Panel::top("compact_nav")
                .frame(
                    Frame::side_top_panel(ui.style())
                        .fill(sem.surface_elevated)
                        .inner_margin(Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| self.render_compact_top_bar(ui));
        }

        // 2. Bottom execution & log dock
        egui::Panel::bottom("exec_dock")
            .resizable(true)
            .default_size(190.0)
            .size_range(140.0..=360.0)
            .frame(
                Frame::side_top_panel(ui.style())
                    .fill(sem.surface_elevated)
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| self.render_exec_dock(ui));

        // 3. Central workspace (single vertical ScrollArea; child views never nest vertical ScrollAreas)
        let mut extract_actions = Vec::new();
        let mut convert_actions = Vec::new();
        let mut firmware_actions = Vec::new();
        let lang = self.lang();
        let keys_valid = self.prod_keys_valid();
        let busy = self.running;

        egui::CentralPanel::default()
            .frame(Frame::central_panel(ui.style()).inner_margin(Margin::symmetric(20, 16)))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("workspace_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(820.0);
                        match self.tab {
                            ActiveTab::Extract => extract_view::show(
                                ui,
                                &mut self.extract,
                                &mut self.settings.extract_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut extract_actions,
                            ),
                            ActiveTab::Convert => convert_view::show(
                                ui,
                                &mut self.convert,
                                &mut self.settings.convert_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut convert_actions,
                            ),
                            ActiveTab::Firmware => firmware_view::show(
                                ui,
                                &mut self.firmware,
                                &mut self.settings.firmware_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut firmware_actions,
                            ),
                        }
                    });
            });

        // Apply collected workspace actions outside closures
        for act in extract_actions {
            match act {
                ExtractUiAction::BrowseBase => self.open_dialog(&ctx, DialogTarget::ExtractBase),
                ExtractUiAction::BrowseUpdate => {
                    self.open_dialog(&ctx, DialogTarget::ExtractUpdate)
                }
                ExtractUiAction::AddDlcFiles => self.open_dialog(&ctx, DialogTarget::ExtractDlc),
                ExtractUiAction::BrowseOutput => self.open_dialog(&ctx, DialogTarget::ExtractOut),
                ExtractUiAction::OpenKeysModal => self.show_keys_modal = true,
                ExtractUiAction::SettingsChanged => self.settings.save(),
            }
        }
        for act in convert_actions {
            match act {
                ConvertUiAction::AddFiles => self.open_dialog(&ctx, DialogTarget::ConvertFiles),
                ConvertUiAction::AddFolder => self.open_dialog(&ctx, DialogTarget::ConvertFolder),
                ConvertUiAction::BrowseOutput => self.open_dialog(&ctx, DialogTarget::ConvertOut),
                ConvertUiAction::OpenKeysModal => self.show_keys_modal = true,
                ConvertUiAction::SettingsChanged => self.settings.save(),
            }
        }
        for act in firmware_actions {
            match act {
                FirmwareUiAction::AddFiles => self.open_dialog(&ctx, DialogTarget::FirmwareFiles),
                FirmwareUiAction::BrowseOutput => self.open_dialog(&ctx, DialogTarget::FirmwareOut),
                FirmwareUiAction::OpenKeysModal => self.show_keys_modal = true,
                FirmwareUiAction::SettingsChanged => self.settings.save(),
            }
        }

        // 4. Modals & drag-and-drop overlay (after all panels)
        if self.show_keys_modal {
            match show_keys_modal(
                &ctx,
                &mut self.settings.prod_keys,
                &mut self.settings.title_keys,
                lang,
                self.running,
            ) {
                KeysModalAction::BrowseProd => self.open_dialog(&ctx, DialogTarget::ProdKeys),
                KeysModalAction::BrowseTitle => self.open_dialog(&ctx, DialogTarget::TitleKeys),
                KeysModalAction::AutoDetect => {
                    let (prod, title) = platform::detect_keys();
                    if let Some(p) = prod {
                        self.settings.prod_keys = p.to_string_lossy().into_owned();
                    }
                    if let Some(t) = title {
                        self.settings.title_keys = t.to_string_lossy().into_owned();
                    }
                    self.settings.save();
                }
                KeysModalAction::Changed => self.settings.save(),
                KeysModalAction::Close => self.show_keys_modal = false,
                KeysModalAction::None => {}
            }
        }

        if self.show_language_modal {
            match show_language_modal(&ctx, lang) {
                LanguageModalAction::Selected(new_lang) => {
                    self.settings.language = new_lang;
                    self.settings.save();
                    self.show_language_modal = false;
                }
                LanguageModalAction::Close => self.show_language_modal = false,
                LanguageModalAction::None => {}
            }
        }

        if let Some(notice) = self.notice_modal.clone() {
            match show_notice_modal(&ctx, &notice, lang) {
                NoticeModalAction::OpenFolder(dir) => {
                    let _ = platform::open_in_file_manager(&dir);
                    self.notice_modal = None;
                }
                NoticeModalAction::Dismiss => self.notice_modal = None,
                NoticeModalAction::None => {}
            }
        }

        self.render_drop_overlay(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.settings.save();
    }
}

fn load_embedded_icon(ctx: &egui::Context, name: &str, bytes: &[u8]) -> Option<TextureHandle> {
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_img = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color_img, TextureOptions::LINEAR))
}

fn non_empty_path(s: &str) -> Option<PathBuf> {
    let t = s.trim();
    (!t.is_empty()).then(|| PathBuf::from(t))
}

fn push_unique(list: &mut Vec<String>, item: String) {
    if !list.iter().any(|existing| existing == &item) {
        list.push(item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ThemeMode;

    fn run_headless_frames(
        theme: ThemeMode,
        size: Vec2,
        zoom: f32,
        tab: ActiveTab,
        open_keys: bool,
    ) -> (Vec<String>, bool, bool) {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        ctx.set_zoom_factor(zoom);

        let settings = AppSettings {
            theme,
            extract_out: "/tmp/extracted".into(),
            convert_out: "/tmp/converted".into(),
            firmware_out: "/tmp/patched".into(),
            ..Default::default()
        };

        let mut app = NxApp::with_settings(&ctx, settings);
        app.tab = tab;
        app.show_keys_modal = open_keys;

        let mut texts = Vec::new();
        let mut zero_idle_repaint = false;
        let mut has_accesskit = false;

        // Run 6 frames with advancing time so layout, fonts, and animations settle
        for frame_idx in 0..6 {
            let raw_input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                time: Some(frame_idx as f64 * 0.2),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw_input, |ui| {
                render_app_for_test(&mut app, ui);
            });
            out.textures_delta.clear();

            if frame_idx == 5 {
                zero_idle_repaint = !out
                    .viewport_output
                    .values()
                    .any(|v| v.repaint_delay.is_zero());
                if !zero_idle_repaint {
                    eprintln!("repaint causes: {:?}", ctx.repaint_causes());
                }
                has_accesskit = out.platform_output.accesskit_update.is_some();
            }
        }

        // One final settled frame to extract text shapes cleanly
        let raw_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            time: Some(1.4),
            ..Default::default()
        };
        let mut settled = ctx.run_ui(raw_input, |ui| {
            render_app_for_test(&mut app, ui);
        });
        settled.textures_delta.clear();
        for clipped in &settled.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                texts.push(t.galley.job.text.clone());
            }
        }

        (texts, zero_idle_repaint, has_accesskit)
    }

    fn render_app_for_test(app: &mut NxApp, ui: &mut egui::Ui) {
        // Mirror App::ui without requiring an OS eframe::Frame
        let ctx = ui.ctx().clone();
        let sem = semantic_colors(ui.visuals());
        let wide_layout = ui.available_width() >= 760.0;

        if wide_layout {
            egui::Panel::left("nav_rail")
                .resizable(true)
                .default_size(204.0)
                .size_range(176.0..=256.0)
                .frame(
                    Frame::side_top_panel(ui.style())
                        .fill(sem.surface_elevated)
                        .inner_margin(Margin::symmetric(12, 10)),
                )
                .show(ui, |ui| app.render_sidebar(ui));
        } else {
            egui::Panel::top("compact_nav")
                .frame(
                    Frame::side_top_panel(ui.style())
                        .fill(sem.surface_elevated)
                        .inner_margin(Margin::symmetric(12, 8)),
                )
                .show(ui, |ui| app.render_compact_top_bar(ui));
        }

        egui::Panel::bottom("exec_dock")
            .resizable(true)
            .default_size(190.0)
            .size_range(140.0..=360.0)
            .frame(
                Frame::side_top_panel(ui.style())
                    .fill(sem.surface_elevated)
                    .inner_margin(Margin::symmetric(16, 10)),
            )
            .show(ui, |ui| app.render_exec_dock(ui));

        let mut ea = Vec::new();
        let mut ca = Vec::new();
        let mut fa = Vec::new();
        let lang = app.lang();
        let keys_valid = app.prod_keys_valid();
        let busy = app.running;

        egui::CentralPanel::default()
            .frame(Frame::central_panel(ui.style()).inner_margin(Margin::symmetric(20, 16)))
            .show(ui, |ui| {
                ScrollArea::vertical()
                    .id_salt("workspace_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(820.0);
                        match app.tab {
                            ActiveTab::Extract => extract_view::show(
                                ui,
                                &mut app.extract,
                                &mut app.settings.extract_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut ea,
                            ),
                            ActiveTab::Convert => convert_view::show(
                                ui,
                                &mut app.convert,
                                &mut app.settings.convert_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut ca,
                            ),
                            ActiveTab::Firmware => firmware_view::show(
                                ui,
                                &mut app.firmware,
                                &mut app.settings.firmware_out,
                                keys_valid,
                                lang,
                                busy,
                                &mut fa,
                            ),
                        }
                    });
            });

        if app.show_keys_modal {
            let _ = show_keys_modal(
                &ctx,
                &mut app.settings.prod_keys,
                &mut app.settings.title_keys,
                lang,
                app.running,
            );
        }
    }

    #[test]
    fn headless_ui_renders_all_tabs_both_themes_zero_idle_repaints() {
        for theme in [ThemeMode::Dark, ThemeMode::Light] {
            for (tab, expected) in [
                (ActiveTab::Extract, "Extract"),
                (ActiveTab::Convert, "Convert"),
                (ActiveTab::Firmware, "Firmware"),
            ] {
                let (texts, zero_idle, has_accesskit) =
                    run_headless_frames(theme, Vec2::new(960.0, 740.0), 1.0, tab, false);
                assert!(
                    texts.iter().any(|t| t.contains(expected)),
                    "missing {expected} in {theme:?}"
                );
                assert!(zero_idle, "continuous idle repaint in {theme:?} {tab:?}");
                assert!(has_accesskit, "missing AccessKit tree in {theme:?}");
            }
        }
    }

    #[test]
    fn headless_ui_handles_narrow_viewport_and_150_zoom() {
        let (texts, zero_idle, _) = run_headless_frames(
            ThemeMode::Dark,
            Vec2::new(640.0, 540.0),
            1.5,
            ActiveTab::Extract,
            true,
        );
        assert!(texts.iter().any(|t| t.contains("prod.keys")));
        assert!(zero_idle);
    }
}
