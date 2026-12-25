use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use crate::core::crypto::KeySet;
use crate::core::hfs0::open_xci_secure_partition;
use crate::core::nca::{Nca, NcaEncryptionType};
use crate::core::ncz::{NczSection, compress_nca_to_ncz, decompress_ncz};
use crate::core::nup::{KIND_ADDON, KIND_BASE, NupWriter, detect_nup_sources, is_nup};
use crate::core::nxformat;
use crate::core::pfs0::{Pfs0Reader, Pfs0Writer};
use crate::core::ticket::Ticket;
use crate::core::{CoreError, CoreResult, FileStorage, ReadStorage, StorageReader, TaskReporter};
use crate::lang::Language;
use crate::platform;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvertTarget {
    Nsp,
    Nsz,
    Nup,
    Nx,
}

#[derive(Debug, Clone)]
pub struct ConvertOptions {
    pub prod_keys: Option<PathBuf>,
    pub title_keys: Option<PathBuf>,
    pub output_dir: PathBuf,
    pub target: ConvertTarget,
    pub zstd_level: i32,
    pub lang: Language,
}

pub fn convert_item(
    input: &Path,
    opts: &ConvertOptions,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    match opts.target {
        ConvertTarget::Nx => pack_nx(input, &opts.output_dir, opts.lang, reporter),
        ConvertTarget::Nup => {
            if nxformat::is_nx(input) {
                nx_to_nup(input, &opts.output_dir, opts.lang, reporter)
            } else {
                pack_nup(input, &opts.output_dir, opts.lang, reporter)
            }
        }
        ConvertTarget::Nsp | ConvertTarget::Nsz => convert_switch1(input, opts, reporter),
    }
}

fn convert_switch1(
    input: &Path,
    opts: &ConvertOptions,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let lang = opts.lang;
    let in_name = input
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if is_nup(input) || nxformat::is_nx(input) {
        return Err(CoreError::Message(lang.fmt("nupNoConvert", &[in_name])));
    }

    let ext = if opts.target == ConvertTarget::Nsp {
        "nsp"
    } else {
        "nsz"
    };
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("output");
    let mut output = opts.output_dir.join(format!("{stem}.{ext}"));
    if same_path(&output, input) {
        output = opts
            .output_dir
            .join(format!("{stem} ({}).{ext}", lang.t("converted")));
    }

    let out_name = output
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    reporter.log(&format!("{in_name} -> {out_name}"));

    let temp_dir = opts.output_dir.join(".nxconvert_tmp");
    fs::create_dir_all(&opts.output_dir)?;
    fs::create_dir_all(&temp_dir)?;

    let res = (|| -> CoreResult<()> {
        let mut keys = KeySet::from_files(opts.prod_keys.as_deref(), opts.title_keys.as_deref())?;
        let file_storage: Arc<dyn ReadStorage> = Arc::new(FileStorage::open(input)?);

        let in_ext = input
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        let entries: Vec<(String, u64, Arc<dyn ReadStorage>)> =
            if in_ext == "xci" || in_ext == "xcz" {
                let hfs = open_xci_secure_partition(file_storage, lang)?;
                hfs.entries()
                    .iter()
                    .map(|e| (e.name.clone(), e.size, hfs.open_entry(e)))
                    .collect()
            } else {
                let pfs = Pfs0Reader::open(file_storage)?;
                pfs.entries()
                    .iter()
                    .map(|e| (e.name.clone(), e.size, pfs.open_entry(e)))
                    .collect()
            };

        for (name, _, st) in &entries {
            if name.to_ascii_lowercase().ends_with(".tik") {
                let mut raw = vec![0u8; st.len() as usize];
                if st.read_exact_at(0, &mut raw).is_ok() {
                    match Ticket::parse(&raw) {
                        Ok(tik) => {
                            if let Some(tk) = tik.decrypt_title_key(&keys) {
                                keys.add_external_key(tik.rights_id, tk);
                            }
                        }
                        Err(err) => reporter.log(&format!("  [!] Ticket {name}: {err}")),
                    }
                }
            }
        }
        let keys = Arc::new(keys);

        let mut ordered = entries;
        ordered.sort_by(|a, b| {
            let ca = u8::from(!is_content_name(&a.0));
            let cb = u8::from(!is_content_name(&b.0));
            ca.cmp(&cb).then_with(|| a.0.cmp(&b.0))
        });

        let mut pfs_out = Pfs0Writer::create(&output, lang)?;
        for (name, size, st) in ordered {
            let lower = name.to_ascii_lowercase();
            if opts.target == ConvertTarget::Nsp && lower.ends_with(".ncz") {
                reporter.log(&lang.fmt("logDecompressing", &[&name]));
                let stem_n = Path::new(&name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("content");
                let tmp_nca = temp_dir.join(format!("{stem_n}.nca"));
                let mut reader = StorageReader::new(Arc::clone(&st));
                decompress_ncz(&mut reader, &tmp_nca, lang, |_| {})?;
                let new_name = format!("{stem_n}.nca");
                pfs_out.add_file(new_name, |dst| {
                    let mut src = File::open(&tmp_nca)?;
                    io::copy(&mut src, dst)?;
                    Ok(())
                })?;
                let _ = fs::remove_file(&tmp_nca);
            } else if opts.target == ConvertTarget::Nsz
                && lower.ends_with(".nca")
                && !lower.ends_with(".cnmt.nca")
                && let Some(sections) = try_prepare_compress(Arc::clone(&keys), Arc::clone(&st))
            {
                reporter.log(&lang.fmt("logCompressing", &[&name, &opts.zstd_level.to_string()]));
                let stem_n = Path::new(&name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("content");
                let new_name = format!("{stem_n}.ncz");
                let mut reader = StorageReader::new(Arc::clone(&st));
                pfs_out.add_file(new_name, |dst| {
                    compress_nca_to_ncz(
                        &mut reader,
                        size,
                        &sections,
                        opts.zstd_level,
                        dst,
                        reporter,
                    )
                })?;
            } else {
                reporter.log(&lang.fmt("logCopying", &[&name]));
                let mut reader = StorageReader::new(Arc::clone(&st));
                pfs_out.add_file(name, |dst| {
                    copy_with_progress(&mut reader, dst, size, reporter)
                })?;
            }
        }
        pfs_out.finish()?;
        let out_mib = fs::metadata(&output)?.len() / (1024 * 1024);
        reporter.log(&format!("  OK ({out_mib} MiB)"));
        Ok(())
    })();

    let _ = fs::remove_dir_all(&temp_dir);
    if res.is_err() {
        let _ = fs::remove_file(&output);
    }
    res
}

fn try_prepare_compress(keys: Arc<KeySet>, st: Arc<dyn ReadStorage>) -> Option<Vec<NczSection>> {
    let nca = Nca::open(keys, st).ok()?;
    let mut sections = Vec::new();
    let mut cached_key: Option<[u8; 16]> = None;

    for i in 0..4 {
        if !nca.sections[i].enabled {
            continue;
        }
        let fsh = &nca.fs_headers[i];
        let enc = fsh.encryption_type;
        if enc != NcaEncryptionType::None as u8 && enc != NcaEncryptionType::AesCtr as u8 {
            return None;
        }
        let mut key = [0u8; 16];
        let mut counter = [0u8; 16];
        if enc == NcaEncryptionType::AesCtr as u8 {
            let k = match cached_key {
                Some(k) => k,
                None => {
                    let k = nca.section_ctr_key().ok()?;
                    cached_key = Some(k);
                    k
                }
            };
            key = k;
            counter[..8].copy_from_slice(&fsh.section_ctr.to_be_bytes());
        }
        sections.push(NczSection {
            offset: nca.sections[i].start_offset,
            size: nca.sections[i].size(),
            crypto_type: enc as u64,
            key,
            counter,
        });
    }
    (!sections.is_empty()).then_some(sections)
}

fn pack_nx(
    input: &Path,
    output_dir: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let is_folder = input.is_dir();
    if !is_folder && !is_nup(input) {
        let name = input
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        return Err(CoreError::Message(lang.fmt("nxOnlyDecrypted", &[name])));
    }

    let base_name = if is_folder {
        input.file_name().and_then(|n| n.to_str()).unwrap_or("game")
    } else {
        input.file_stem().and_then(|n| n.to_str()).unwrap_or("game")
    };
    let out_name = format!("{base_name}.nx");
    let output = output_dir.join(&out_name);

    if is_folder && is_subpath(output_dir, input) {
        return Err(CoreError::Message(lang.t("errOutInsideInput").into()));
    }

    reporter.log(&format!("{} -> {out_name}", input.display()));

    let existing_len = fs::metadata(&output).map_or(0, |m| m.len());
    let needed = if is_folder {
        dir_size(input).saturating_mul(2)
    } else {
        fs::metadata(input).map_or(0, |m| m.len())
    }
    .saturating_sub(existing_len);
    ensure_disk_space(output_dir, needed, lang)?;

    if output.is_file() {
        let _ = fs::remove_file(&output);
    }

    if is_folder {
        nxformat::from_folder(input, &output, lang, reporter)?;
    } else {
        nxformat::from_nup(input, &output, lang, reporter)?;
    }
    reporter.log(lang.t("logNxVerify"));
    nxformat::verify(&output, lang, reporter)?;
    let out_mib = fs::metadata(&output)?.len() / (1024 * 1024);
    reporter.log(&format!("  OK ({out_mib} MiB)"));
    Ok(())
}

fn nx_to_nup(
    nx: &Path,
    output_dir: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let temp = output_dir.join(".nx_to_nup_tmp");
    let stem = nx.file_stem().and_then(|s| s.to_str()).unwrap_or("game");
    let dump = temp.join(stem);
    if temp.exists() {
        let _ = fs::remove_dir_all(&temp);
    }
    fs::create_dir_all(&temp)?;
    let nx_size = fs::metadata(nx).map_or(0, |m| m.len());
    ensure_disk_space(output_dir, nx_size.saturating_mul(2), lang)?;

    let res = (|| -> CoreResult<()> {
        let nx_name = nx.file_name().and_then(|n| n.to_str()).unwrap_or_default();
        reporter.log(&lang.fmt("logExtracting", &[nx_name, &dump.to_string_lossy()]));
        nxformat::extract(nx, &dump, lang, reporter)?;
        pack_nup(&dump, output_dir, lang, reporter)
    })();
    let _ = fs::remove_dir_all(&temp);
    res
}

fn pack_nup(
    folder: &Path,
    output_dir: &Path,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    if !folder.is_dir() {
        return Err(CoreError::Message(lang.t("errNotFolder").into()));
    }
    ensure_disk_space(output_dir, dir_size(folder), lang)?;
    let packages = detect_nup_sources(folder, lang)?;
    let top = packages
        .iter()
        .rev()
        .find(|p| p.kind != KIND_ADDON)
        .unwrap_or(&packages[0]);

    let dir_name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("game");
    let out_name = format!("{dir_name} [{:016X}][v{}].nup", top.title_id, top.version);
    let output = output_dir.join(&out_name);
    reporter.log(&format!("{} -> {out_name}", folder.display()));

    for p in &packages {
        let kind_label = lang.t(match p.kind {
            KIND_BASE => "kindBaseNup",
            KIND_ADDON => "kindDlc",
            _ => "kindUpdateNup",
        });
        reporter.log(&lang.fmt(
            "logNupPkg",
            &[
                kind_label,
                &format!("{:016X}", p.title_id),
                &p.version.to_string(),
                if p.exefs_dir.is_some() { "✓" } else { "-" },
                if p.romfs_dir.is_some() { "✓" } else { "-" },
            ],
        ));
    }

    if let Err(err) = NupWriter::new(lang).write(&packages, &output, reporter) {
        let _ = fs::remove_file(&output);
        return Err(err);
    }
    let out_mib = fs::metadata(&output)?.len() / (1024 * 1024);
    reporter.log(&format!("  OK ({out_mib} MiB)"));
    Ok(())
}

fn copy_with_progress<R: Read, W: Write>(
    src: &mut R,
    dst: &mut W,
    size: u64,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    reporter.set_total(size.max(1));
    let mut buf = vec![0u8; 4 << 20];
    let mut done = 0u64;
    loop {
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        done += n as u64;
        reporter.report(done);
    }
    Ok(())
}

fn is_content_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".nca") || lower.ends_with(".ncz")
}

fn same_path(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a == b,
    }
}

fn is_subpath(child: &Path, parent: &Path) -> bool {
    let Ok(p) = fs::canonicalize(parent) else {
        return false;
    };
    let c = fs::canonicalize(child).unwrap_or_else(|_| child.to_path_buf());
    c.starts_with(p)
}

fn dir_size(dir: &Path) -> u64 {
    let mut total = 0u64;
    let Ok(rd) = fs::read_dir(dir) else {
        return 0;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.is_dir() {
            total = total.saturating_add(dir_size(&p));
        } else if let Ok(meta) = entry.metadata() {
            total = total.saturating_add(meta.len());
        }
    }
    total
}

fn ensure_disk_space(dir: &Path, needed: u64, lang: Language) -> CoreResult<()> {
    fs::create_dir_all(dir)?;
    if let Some(free) = platform::available_disk_space(dir)
        && free < needed
    {
        let root_str = dir.to_string_lossy();
        let need_gb = format!("{:.1}", needed as f64 / 1e9);
        let free_gb = format!("{:.1}", free as f64 / 1e9);
        return Err(CoreError::Message(
            lang.fmt("errDiskSpace", &[&root_str, &need_gb, &free_gb]),
        ));
    }
    Ok(())
}
