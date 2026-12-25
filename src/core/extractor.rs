use std::collections::{BTreeMap, HashMap};
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::core::crypto::KeySet;
use crate::core::hfs0::open_xci_secure_partition;
use crate::core::nca::{Nca, NcaContentType, NcaSectionType, read_nacp};
use crate::core::ncz::decompress_ncz;
use crate::core::nup::{KIND_ADDON, NUP_NONE, NupFileRec, NupPackage, is_nup};
use crate::core::nxformat;
use crate::core::pfs0::Pfs0Reader;
use crate::core::ticket::Ticket;
use crate::core::{
    CoreError, CoreResult, FileStorage, PathFilter, ReadStorage, StorageReader, TaskReporter,
    safe_join,
};
use crate::lang::Language;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Base,
    Update,
    Dlc,
}

impl SourceKind {
    fn lang_key(self) -> &'static str {
        match self {
            Self::Base => "kindBase",
            Self::Update => "kindUpdate",
            Self::Dlc => "kindDlc",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExtractOptions {
    pub prod_keys: Option<PathBuf>,
    pub title_keys: Option<PathBuf>,
    pub output_dir: PathBuf,
    pub base_file: Option<PathBuf>,
    pub update_file: Option<PathBuf>,
    pub dlc_files: Vec<PathBuf>,
    pub exefs: bool,
    pub romfs: bool,
    pub nacp: bool,
    pub dlc_romfs: bool,
    pub path_filters: Vec<String>,
    pub lang: Language,
}

struct LoadedNca {
    nca: Nca,
    kind: SourceKind,
}

struct ContainerEntry {
    name: String,
    storage: Arc<dyn ReadStorage>,
}

fn open_container(path: &Path, lang: Language) -> CoreResult<Vec<ContainerEntry>> {
    let file_storage: Arc<dyn ReadStorage> = Arc::new(FileStorage::open(path)?);
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext == "xci" || ext == "xcz" {
        let hfs = open_xci_secure_partition(file_storage, lang)?;
        let entries = hfs
            .entries()
            .iter()
            .map(|e| ContainerEntry {
                name: e.name.clone(),
                storage: hfs.open_entry(e),
            })
            .collect();
        Ok(entries)
    } else {
        let pfs = Pfs0Reader::open(file_storage)?;
        let entries = pfs
            .entries()
            .iter()
            .map(|e| ContainerEntry {
                name: e.name.clone(),
                storage: pfs.open_entry(e),
            })
            .collect();
        Ok(entries)
    }
}

pub fn run_extract(opts: &ExtractOptions, reporter: &dyn TaskReporter) -> CoreResult<()> {
    let lang = opts.lang;
    let temp_dir = opts.output_dir.join(".nxextractor_tmp");
    fs::create_dir_all(&opts.output_dir)?;
    fs::create_dir_all(&temp_dir)?;

    let result = (|| -> CoreResult<()> {
        let filter = PathFilter::from_patterns(&opts.path_filters);
        let mut keys = KeySet::from_files(opts.prod_keys.as_deref(), opts.title_keys.as_deref())?;

        let mut inputs: Vec<(PathBuf, SourceKind)> = Vec::new();
        if let Some(p) = &opts.base_file {
            inputs.push((p.clone(), SourceKind::Base));
        }
        if let Some(p) = &opts.update_file {
            inputs.push((p.clone(), SourceKind::Update));
        }
        for d in &opts.dlc_files {
            inputs.push((d.clone(), SourceKind::Dlc));
        }

        let mut pending_containers: Vec<(Vec<ContainerEntry>, SourceKind)> = Vec::new();

        for (path, kind) in inputs {
            if is_nup(&path) {
                extract_nup(&path, opts, &filter, reporter)?;
            } else if nxformat::is_nx(&path) {
                extract_nx(&path, opts, reporter)?;
            } else {
                let fname = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or_default();
                reporter.log(&lang.fmt("logOpening", &[lang.t(kind.lang_key()), fname]));
                let entries = open_container(&path, lang)?;
                // Import tickets first so every NCA opened afterwards can resolve rights IDs.
                for e in &entries {
                    if e.name.to_ascii_lowercase().ends_with(".tik") {
                        let mut raw = vec![0u8; e.storage.len() as usize];
                        if e.storage.read_exact_at(0, &mut raw).is_ok() {
                            match Ticket::parse(&raw) {
                                Ok(tik) => {
                                    if let Some(tk) = tik.decrypt_title_key(&keys) {
                                        keys.add_external_key(tik.rights_id, tk);
                                    }
                                }
                                Err(err) => {
                                    reporter.log(&format!("  [!] Ticket {}: {err}", e.name));
                                }
                            }
                        }
                    }
                }
                pending_containers.push((entries, kind));
            }
        }

        let keys = Arc::new(keys);
        let mut ncas: Vec<LoadedNca> = Vec::new();
        let mut temp_counter = 0usize;

        for (entries, kind) in pending_containers {
            for e in entries {
                let lower = e.name.to_ascii_lowercase();
                let is_nca = lower.ends_with(".nca");
                let is_ncz = lower.ends_with(".ncz");
                if !is_nca && !is_ncz {
                    continue;
                }
                let storage_res: CoreResult<Arc<dyn ReadStorage>> = if is_ncz {
                    reporter.log(&lang.fmt("logDecompressing", &[&e.name]));
                    temp_counter += 1;
                    let stem = Path::new(&e.name)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("content");
                    let tmp_nca = temp_dir.join(format!("{temp_counter}_{stem}.nca"));
                    let mut reader = StorageReader::new(Arc::clone(&e.storage));
                    decompress_ncz(&mut reader, &tmp_nca, lang, |m| reporter.log(m))?;
                    Ok(Arc::new(FileStorage::open(&tmp_nca)?))
                } else {
                    Ok(Arc::clone(&e.storage))
                };

                match storage_res.and_then(|st| Nca::open(Arc::clone(&keys), st)) {
                    Ok(nca) => {
                        reporter.log(&format!(
                            "  {}: {} {:016X}",
                            e.name,
                            nca.content_type.as_str(),
                            nca.title_id
                        ));
                        ncas.push(LoadedNca { nca, kind });
                    }
                    Err(err) => {
                        reporter.log(&format!("  [!] {}: {err}", e.name));
                    }
                }
            }
        }

        // Split program NCAs into base vs patch (BKTR)
        let mut base_indices = Vec::new();
        let mut patch_indices = Vec::new();
        for (i, entry) in ncas.iter().enumerate() {
            if entry.nca.content_type == NcaContentType::Program {
                if entry.nca.is_patch() {
                    patch_indices.push(i);
                } else {
                    base_indices.push(i);
                }
            }
        }

        for &bi in &base_indices {
            let base = &ncas[bi];
            // Prefer an explicit Update source (and the latest loaded patch) over an older patch bundled inside a super-XCI.
            let patch = patch_indices
                .iter()
                .rev()
                .map(|&pi| &ncas[pi])
                .filter(|p| p.nca.title_id == base.nca.title_id)
                .max_by_key(|p| u8::from(p.kind == SourceKind::Update));
            extract_program(&base.nca, patch.map(|p| &p.nca), opts, &filter, reporter);
        }

        // Update without base game: extract ExeFS only
        for &pi in &patch_indices {
            let pp = &ncas[pi];
            let has_base = base_indices
                .iter()
                .any(|&bi| ncas[bi].nca.title_id == pp.nca.title_id);
            if has_base {
                continue;
            }
            let tid_hex = format!("{:016X}", pp.nca.title_id);
            reporter.log(&lang.fmt("updateNoBase", &[&tid_hex]));
            if opts.exefs {
                let out_dir = game_dir(&opts.output_dir, pp.nca.title_id).join("exefs");
                extract_pfs0_section(
                    &pp.nca,
                    NcaSectionType::Code,
                    &out_dir,
                    "ExeFS (update)",
                    &filter,
                    lang,
                    reporter,
                );
            }
        }

        if opts.nacp {
            extract_controls(&ncas, opts, reporter);
        }
        if opts.dlc_romfs {
            extract_dlcs(&ncas, opts, &filter, reporter);
        }

        reporter.log(lang.t("logDone"));
        Ok(())
    })();

    let _ = fs::remove_dir_all(&temp_dir);
    result
}

fn game_dir(output_dir: &Path, title_id: u64) -> PathBuf {
    output_dir.join(format!("{title_id:016X}"))
}

fn extract_nx(path: &Path, opts: &ExtractOptions, reporter: &dyn TaskReporter) -> CoreResult<()> {
    let lang = opts.lang;
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    let stem = path
        .file_stem()
        .and_then(|n| n.to_str())
        .unwrap_or("extracted");
    reporter.log(&lang.fmt("logOpening", &["NX", fname]));

    let mut dir = opts.output_dir.join(stem);
    let mut counter = 2usize;
    while dir.exists() {
        dir = opts.output_dir.join(format!("{stem} ({counter})"));
        counter += 1;
    }
    let dir_str = dir.to_string_lossy().into_owned();
    reporter.log(&lang.fmt("logExtracting", &["NX", &dir_str]));
    if let Err(err) = nxformat::extract(path, &dir, lang, reporter) {
        let _ = fs::remove_dir_all(&dir);
        return Err(err);
    }
    Ok(())
}

fn extract_nup(
    path: &Path,
    opts: &ExtractOptions,
    filter: &PathFilter,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let lang = opts.lang;
    let fname = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    reporter.log(&lang.fmt("logOpening", &["NUP", fname]));
    let mut nup = NupPackage::open(path, lang)?;
    for t in &nup.titles {
        reporter.log(&lang.fmt(
            "logNupTitle",
            &[
                &t.index.to_string(),
                &format!("{:016X}", t.id),
                &t.version.to_string(),
            ],
        ));
    }

    let mut program_groups: BTreeMap<u64, Vec<_>> = BTreeMap::new();
    let mut addons = Vec::new();
    for t in nup.titles.clone() {
        if t.kind == KIND_ADDON {
            if t.romfs != NUP_NONE {
                addons.push(t);
            }
        } else {
            program_groups.entry(t.id).or_default().push(t);
        }
    }

    if program_groups.is_empty() && addons.is_empty() {
        return Err(CoreError::Message(lang.t("badNup").into()));
    }

    for (_, mut titles) in program_groups {
        titles.sort_by_key(|t| (t.kind, t.version));
        let newest = titles.last().unwrap();
        let dir = game_dir(&opts.output_dir, newest.id);
        reporter.log(&lang.fmt(
            "logNupExtracting",
            &[&format!("{:016X}", newest.id), &newest.version.to_string()],
        ));

        if opts.exefs
            && let Some(exe_title) = titles.iter().rev().find(|t| t.exefs != NUP_NONE)
        {
            let files: Vec<_> = nup
                .walk(exe_title.exefs, lang)?
                .into_iter()
                .filter(|(rel, _)| filter.matches(rel))
                .collect();
            if !files.is_empty() {
                write_nup_files(
                    &mut nup,
                    &files,
                    &dir.join("exefs"),
                    "exefs",
                    lang,
                    reporter,
                )?;
            }
        }

        if opts.romfs {
            let mut merged: HashMap<String, NupFileRec> = HashMap::new();
            for t in titles.iter().filter(|t| t.romfs != NUP_NONE) {
                for (rel, rec) in nup.walk(t.romfs, lang)? {
                    merged.insert(rel, rec);
                }
            }
            let mut files: Vec<(String, NupFileRec)> = merged
                .into_iter()
                .filter(|(rel, _)| filter.matches(rel))
                .collect();
            if !files.is_empty() {
                files.sort_by(|a, b| a.0.cmp(&b.0));
                write_nup_files(
                    &mut nup,
                    &files,
                    &dir.join("romfs"),
                    "romfs",
                    lang,
                    reporter,
                )?;
            }
        }
    }

    if opts.dlc_romfs {
        for t in addons {
            let app_id = t.id.wrapping_sub(0x1000) & !0xFFF;
            let out_dir = game_dir(&opts.output_dir, app_id)
                .join("dlc")
                .join(format!("{:016X}", t.id))
                .join("romfs");
            let files: Vec<_> = nup
                .walk(t.romfs, lang)?
                .into_iter()
                .filter(|(rel, _)| filter.matches(rel))
                .collect();
            if !files.is_empty() {
                write_nup_files(
                    &mut nup,
                    &files,
                    &out_dir,
                    &format!("DLC {:016X}", t.id),
                    lang,
                    reporter,
                )?;
            }
        }
    }
    Ok(())
}

fn write_nup_files(
    nup: &mut NupPackage,
    files: &[(String, NupFileRec)],
    out_root: &Path,
    label: &str,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let lbl = format!("{label} ({})", files.len());
    let root_str = out_root.to_string_lossy();
    reporter.log(&lang.fmt("logExtracting", &[&lbl, &root_str]));
    let total: u64 = files.iter().map(|(_, r)| r.size).sum();
    reporter.set_total(total.max(1));
    let mut done = 0u64;

    for (rel, rec) in files {
        let dst = safe_join(out_root, rel, lang)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut out = BufWriter::with_capacity(1 << 20, File::create(&dst)?);
        nup.extract_file(rec, rel, &mut out, lang, |n| {
            done += n;
            reporter.report(done);
        })?;
        out.flush()?;
    }
    Ok(())
}

fn extract_program(
    base: &Nca,
    patch: Option<&Nca>,
    opts: &ExtractOptions,
    filter: &PathFilter,
    reporter: &dyn TaskReporter,
) {
    let lang = opts.lang;
    let dir = game_dir(&opts.output_dir, base.title_id);
    let tid = format!("{:016X}", base.title_id);
    let suffix = if patch.is_some() {
        lang.t("logPlusUpdate")
    } else {
        ""
    };
    reporter.log(&format!("{}{suffix}", lang.fmt("logGame", &[&tid])));

    if opts.exefs {
        let src = match patch {
            Some(p) if p.can_open_section(NcaSectionType::Code) => p,
            _ => base,
        };
        extract_pfs0_section(
            src,
            NcaSectionType::Code,
            &dir.join("exefs"),
            "ExeFS",
            filter,
            lang,
            reporter,
        );
    }

    if opts.romfs && base.can_open_section(NcaSectionType::Data) {
        let out_dir = dir.join("romfs");
        let label = if patch.is_some() {
            lang.t("romfsWithUpdate")
        } else {
            "RomFS"
        };
        let romfs_res = match patch {
            Some(p) => base.open_romfs_with_patch(p, NcaSectionType::Data),
            None => base.open_romfs(NcaSectionType::Data),
        };
        match romfs_res {
            Ok(romfs) => {
                reporter.log(&lang.fmt("logExtracting", &[label, &out_dir.to_string_lossy()]));
                match romfs.extract_filtered(&out_dir, filter, lang, reporter) {
                    Ok(count) if filter.is_active() => {
                        reporter.log(&format!(
                            "    ({count}/{} files matched)",
                            romfs.file_count()
                        ));
                    }
                    Ok(_) => {}
                    Err(err) => reporter.log(&format!("  [!] RomFS: {err}")),
                }
            }
            Err(err) => {
                reporter.log(&format!("  [!] RomFS: {err}"));
            }
        }
    }
}

fn extract_pfs0_section(
    nca: &Nca,
    section: NcaSectionType,
    out_dir: &Path,
    label: &str,
    filter: &PathFilter,
    lang: Language,
    reporter: &dyn TaskReporter,
) {
    if !nca.can_open_section(section) {
        reporter.log(&lang.fmt("noSection", &[label]));
        return;
    }
    reporter.log(&lang.fmt("logExtracting", &[label, &out_dir.to_string_lossy()]));
    match nca.open_pfs0(section) {
        Ok(pfs) => match pfs.extract_filtered(out_dir, filter, lang, reporter) {
            Ok(count) if filter.is_active() => {
                reporter.log(&format!(
                    "    ({count}/{} files matched)",
                    pfs.entries().len()
                ));
            }
            Ok(_) => {}
            Err(err) => reporter.log(&format!("  [!] {label}: {err}")),
        },
        Err(err) => reporter.log(&format!("  [!] {label}: {err}")),
    }
}

fn extract_controls(ncas: &[LoadedNca], opts: &ExtractOptions, reporter: &dyn TaskReporter) {
    let lang = opts.lang;
    let mut by_title: BTreeMap<u64, Vec<&LoadedNca>> = BTreeMap::new();
    for entry in ncas
        .iter()
        .filter(|e| e.nca.content_type == NcaContentType::Control)
    {
        by_title.entry(entry.nca.title_id).or_default().push(entry);
    }

    for (tid, mut group) in by_title {
        // Update control wins over base control
        group.sort_by_key(|e| u8::from(e.kind != SourceKind::Update));
        let ctrl = group[0];
        let dir = game_dir(&opts.output_dir, tid);
        let ctrl_dir = dir.join("control");

        match ctrl
            .nca
            .open_romfs(NcaSectionType::Data)
            .and_then(|romfs| romfs.extract_all(&ctrl_dir, lang, reporter))
        {
            Ok(_) => {
                let nacp_src = ctrl_dir.join("control.nacp");
                if nacp_src.is_file() {
                    let _ = fs::copy(&nacp_src, dir.join("control.nacp"));
                    if let Ok((name, ver)) = read_nacp(&nacp_src) {
                        reporter.log(&format!(
                            "  control.nacp -> {}  ({name} v{ver})",
                            dir.display()
                        ));
                        let info = format!(
                            "Title ID: {tid:016X}\n{}: {name}\n{}: {ver}\n",
                            lang.t("infoName"),
                            lang.t("infoVersion")
                        );
                        let _ = fs::write(dir.join("info.txt"), info);
                    }
                }
            }
            Err(err) => {
                reporter.log(&format!("  [!] Control {tid:016X}: {err}"));
            }
        }
    }
}

fn extract_dlcs(
    ncas: &[LoadedNca],
    opts: &ExtractOptions,
    filter: &PathFilter,
    reporter: &dyn TaskReporter,
) {
    let lang = opts.lang;
    for dlc in ncas
        .iter()
        .filter(|e| e.nca.content_type == NcaContentType::PublicData)
    {
        let app_id = dlc.nca.title_id.wrapping_sub(0x1000) & !0xFFF;
        let out_dir = game_dir(&opts.output_dir, app_id)
            .join("dlc")
            .join(format!("{:016X}", dlc.nca.title_id))
            .join("romfs");
        let label = format!("DLC {:016X}", dlc.nca.title_id);
        if !dlc.nca.can_open_section(NcaSectionType::Data) {
            reporter.log(&lang.fmt("noSection", &[&label]));
            continue;
        }
        reporter.log(&lang.fmt("logExtracting", &[&label, &out_dir.to_string_lossy()]));
        match dlc
            .nca
            .open_romfs(NcaSectionType::Data)
            .and_then(|romfs| romfs.extract_filtered(&out_dir, filter, lang, reporter))
        {
            Ok(_) => {}
            Err(err) => reporter.log(&format!("  [!] {label}: {err}")),
        }
    }
}
