use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use sha2::{Digest, Sha256};

use crate::core::crypto::{
    KeySet, aes_ctr_xor, aes_ecb_decrypt_block, aes_ecb_encrypt_block, aes_xts_nintendo, is_zero,
};
use crate::core::hfs0::open_xci_secure_partition;
use crate::core::nca::{Nca, NcaContentType};
use crate::core::ncz::decompress_ncz;
use crate::core::nup::is_nup;
use crate::core::pfs0::{Pfs0Reader, Pfs0Writer};
use crate::core::ticket::Ticket;
use crate::core::{
    CoreError, CoreResult, FileStorage, MemoryStorage, ReadStorage, StorageReader, TaskReporter,
};
use crate::lang::Language;

/// Target firmware key generations (keygen -> minimum firmware version).
pub const TARGETS: &[(u8, &str)] = &[
    (0, "1.0.0"),
    (1, "2.0.0"),
    (2, "3.0.0"),
    (3, "3.0.1"),
    (4, "4.0.0"),
    (5, "5.0.0"),
    (6, "6.0.0"),
    (7, "6.2.0"),
    (8, "7.0.0"),
    (9, "8.1.0"),
    (10, "9.0.0"),
    (11, "9.1.0"),
    (12, "12.1.0"),
    (13, "13.0.0"),
    (14, "14.0.0"),
    (15, "15.0.0"),
    (16, "16.0.0"),
    (17, "17.0.0"),
    (18, "18.0.0"),
    (19, "19.0.0"),
    (20, "20.0.0"),
];

pub fn encode_version(fw: &str) -> u32 {
    let parts: Vec<u32> = fw.split('.').filter_map(|p| p.parse().ok()).collect();
    if parts.len() < 3 {
        return 0;
    }
    (parts[0] << 26) | (parts[1] << 20) | (parts[2] << 16)
}

pub fn decode_version(v: u32) -> String {
    format!("{}.{}.{}", v >> 26, (v >> 20) & 0x3F, (v >> 16) & 0xF)
}

#[derive(Debug, Clone)]
pub struct FirmwarePatchOptions {
    pub prod_keys: PathBuf,
    pub title_keys: Option<PathBuf>,
    pub output_dir: PathBuf,
    pub target_key_gen: u8,
    pub patch_required_system_version: bool,
    pub lang: Language,
}

struct PatchedNca {
    old_id: [u8; 16],
    new_hash: [u8; 32],
}

pub fn patch_firmware_file(
    input: &Path,
    opts: &FirmwarePatchOptions,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let lang = opts.lang;
    let in_name = input
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if is_nup(input) {
        return Err(CoreError::Message(lang.fmt("nupNoConvert", &[in_name])));
    }

    let target_fw = TARGETS
        .iter()
        .find(|(kg, _)| *kg == opts.target_key_gen)
        .map(|(_, fw)| *fw)
        .ok_or_else(|| CoreError::Message("Invalid target key generation".into()))?;

    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("patched");
    let out_name = format!("{stem} [FW {target_fw}].nsp");
    let output = opts.output_dir.join(&out_name);
    reporter.log(&format!("{in_name} -> {out_name}"));

    let mut keys = KeySet::from_files(Some(&opts.prod_keys), opts.title_keys.as_deref())?;
    check_target_keys(&keys, opts.target_key_gen, lang)?;

    let temp_dir = opts.output_dir.join(".nxfirmware_tmp");
    fs::create_dir_all(&opts.output_dir)?;
    fs::create_dir_all(&temp_dir)?;

    let res = (|| -> CoreResult<()> {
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

        let mut ncas: Vec<(String, u64, Arc<dyn ReadStorage>)> = Vec::new();
        for (name, size, st) in &entries {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".ncz") {
                reporter.log(&lang.fmt("logDecompressing", &[name]));
                let stem_n = Path::new(name)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("content");
                let tmp = temp_dir.join(format!("{stem_n}.nca"));
                let mut reader = StorageReader::new(Arc::clone(st));
                decompress_ncz(&mut reader, &tmp, lang, |_| {})?;
                let len = fs::metadata(&tmp)?.len();
                let fst: Arc<dyn ReadStorage> = Arc::new(FileStorage::open(&tmp)?);
                ncas.push((format!("{stem_n}.nca"), len, fst));
            } else if lower.ends_with(".nca") {
                ncas.push((name.clone(), *size, Arc::clone(st)));
            }
        }

        let total: u64 = ncas.iter().map(|(_, s, _)| *s).sum();
        reporter.set_total(total.max(1));
        let mut done = 0u64;

        let mut writer = Pfs0Writer::create(&output, lang)?;
        let mut patched: Vec<PatchedNca> = Vec::new();
        let mut rights_removed = false;
        let mut metas: Vec<(String, u64, Arc<dyn ReadStorage>)> = Vec::new();

        for (name, size, st) in ncas {
            let mut enc_hdr = [0u8; 0xC00];
            st.read_exact_at(0, &mut enc_hdr)?;
            let plain_hdr = decrypt_header(&keys.header_key, &enc_hdr);
            if plain_hdr[0x205] == NcaContentType::Meta as u8 {
                metas.push((name, size, st));
                continue;
            }

            let (new_hdr, changed, had_rights) = patch_header(
                &keys,
                &plain_hdr,
                Arc::clone(&st),
                &name,
                opts.target_key_gen,
                lang,
                reporter,
            )?;
            rights_removed |= had_rights;

            let mut hash_out = [0u8; 32];
            let idx = writer.add_file(name.clone(), |dst| {
                let mut hasher = Sha256::new();
                let enc = encrypt_header(&keys.header_key, &new_hdr);
                hasher.update(enc);
                dst.write_all(&enc)?;

                let mut pos = 0xC00u64;
                let mut buf = vec![0u8; 4 << 20];
                while pos < size {
                    let want = (size - pos).min(buf.len() as u64) as usize;
                    st.read_exact_at(pos, &mut buf[..want])?;
                    hasher.update(&buf[..want]);
                    dst.write_all(&buf[..want])?;
                    pos += want as u64;
                    done += want as u64;
                    reporter.report(done);
                }
                hash_out = hasher.finalize().into();
                Ok(())
            })?;

            if changed {
                let new_name = format!("{}.nca", hex::encode(&hash_out[..16]));
                writer.rename(idx, new_name);
                if let Some(old_id) = id_from_name(&name) {
                    patched.push(PatchedNca {
                        old_id,
                        new_hash: hash_out,
                    });
                }
            }
        }

        for (name, size, st) in metas {
            let mut raw = vec![0u8; size as usize];
            st.read_exact_at(0, &mut raw)?;
            let plain_hdr = decrypt_header(&keys.header_key, &raw[..0xC00]);
            let mem_st: Arc<dyn ReadStorage> = Arc::new(MemoryStorage::new(raw.clone()));
            let (mut new_hdr, _, had_rights) = patch_header(
                &keys,
                &plain_hdr,
                mem_st,
                &name,
                opts.target_key_gen,
                lang,
                reporter,
            )?;
            rights_removed |= had_rights;

            patch_meta(
                &keys,
                &mut raw,
                &mut new_hdr,
                &patched,
                opts.target_key_gen,
                opts.patch_required_system_version,
                lang,
                reporter,
            )?;
            let enc = encrypt_header(&keys.header_key, &new_hdr);
            raw[..0xC00].copy_from_slice(&enc);

            let hash: [u8; 32] = Sha256::digest(&raw).into();
            let new_name = format!("{}.cnmt.nca", hex::encode(&hash[..16]));
            writer.add_file(new_name, |dst| {
                dst.write_all(&raw)?;
                Ok(())
            })?;
            done += size;
            reporter.report(done);
        }

        for (name, _, st) in entries {
            let lower = name.to_ascii_lowercase();
            let keep = if lower.ends_with(".tik") || lower.ends_with(".cert") {
                !rights_removed
            } else {
                !lower.ends_with(".nca") && !lower.ends_with(".ncz") && !lower.ends_with(".xml")
            };
            if !keep {
                continue;
            }
            let mut reader = StorageReader::new(st);
            writer.add_file(name, |dst| {
                io::copy(&mut reader, dst)?;
                Ok(())
            })?;
        }

        writer.finish()?;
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

fn check_target_keys(keys: &KeySet, target_key_gen: u8, lang: Language) -> CoreResult<()> {
    let idx = if target_key_gen > 0 {
        (target_key_gen - 1) as usize
    } else {
        0
    };
    if idx >= keys.key_area_keys.len()
        || is_zero(&keys.key_area_keys[idx][0])
        || is_zero(&keys.header_key)
    {
        return Err(CoreError::Message(
            lang.fmt("fwMissingKeys", &[&target_key_gen.to_string()]),
        ));
    }
    Ok(())
}

fn id_from_name(name: &str) -> Option<[u8; 16]> {
    if name.len() < 32 {
        return None;
    }
    let bytes = hex::decode(&name[..32]).ok()?;
    bytes.try_into().ok()
}

fn decrypt_header(header_key: &[u8; 32], raw: &[u8]) -> [u8; 0xC00] {
    let mut out = [0u8; 0xC00];
    out.copy_from_slice(&raw[..0xC00]);
    aes_xts_nintendo(header_key, &mut out, 0x200, 0, true);
    out
}

fn encrypt_header(header_key: &[u8; 32], plain: &[u8; 0xC00]) -> [u8; 0xC00] {
    let mut out = *plain;
    aes_xts_nintendo(header_key, &mut out, 0x200, 0, false);
    out
}

fn patch_header(
    keys: &Arc<KeySet>,
    h: &[u8; 0xC00],
    storage: Arc<dyn ReadStorage>,
    name: &str,
    target_key_gen: u8,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<([u8; 0xC00], bool, bool)> {
    if &h[0x200..0x204] != b"NCA3" {
        reporter.log(&lang.fmt("fwSkipNca", &[name]));
        return Ok((*h, false, false));
    }

    let cur_gen = h[0x206].max(h[0x220]);
    let has_rights = !is_zero(&h[0x230..0x240]);
    let new_gen = cur_gen.min(target_key_gen);
    if new_gen == cur_gen && !has_rights {
        return Ok((*h, false, false));
    }

    let nca = Nca::open(Arc::clone(keys), storage)?;
    let mut plain_keys = [[0u8; 16]; 4];
    if has_rights {
        let tk = nca
            .get_title_key()
            .map_err(|_| CoreError::Message(lang.fmt("fwNoTitleKey", &[name])))?;
        plain_keys = [tk; 4];
    } else {
        for (i, slot) in plain_keys.iter_mut().enumerate() {
            *slot = nca.decrypt_key_area_key(i)?;
        }
    }

    let mut out = *h;
    let key_index = out[0x207];
    let kaek = keys.get_key_area_key(new_gen, key_index)?;
    for (i, pk) in plain_keys.iter().enumerate() {
        let enc = aes_ecb_encrypt_block(&kaek, pk);
        out[0x300 + i * 0x10..0x300 + (i + 1) * 0x10].copy_from_slice(&enc);
    }

    if new_gen >= 3 {
        out[0x206] = 2;
        out[0x220] = new_gen;
    } else if new_gen == 2 {
        out[0x206] = 2;
        out[0x220] = 0;
    } else {
        out[0x206] = new_gen;
        out[0x220] = 0;
    }
    out[0x230..0x240].fill(0);

    let suffix = if has_rights {
        lang.t("fwRightsRemoved")
    } else {
        ""
    };
    reporter.log(&lang.fmt(
        "fwLogNca",
        &[name, &cur_gen.to_string(), &new_gen.to_string(), suffix],
    ));
    Ok((out, true, has_rights))
}

#[allow(clippy::too_many_arguments)]
fn patch_meta(
    keys: &KeySet,
    raw: &mut [u8],
    header: &mut [u8; 0xC00],
    patched: &[PatchedNca],
    target_key_gen: u8,
    patch_rsv: bool,
    lang: Language,
    reporter: &dyn TaskReporter,
) -> CoreResult<()> {
    let section = 0usize;
    let start = u32::from_le_bytes(header[0x240..0x244].try_into().unwrap()) as usize * 0x200;
    let end = u32::from_le_bytes(header[0x244..0x248].try_into().unwrap()) as usize * 0x200;
    let fsh = 0x400 + 0x200 * section;
    let enc_type = header[fsh + 0x04];
    if header[fsh + 0x03] != 2 || end > raw.len() || end <= start {
        return Err(CoreError::Message(lang.t("fwBadMeta").into()));
    }

    let ctr_info: Option<([u8; 16], [u8; 8])> = if enc_type == 3 {
        let key_gen = header[0x206].max(header[0x220]);
        let kaek = keys.get_key_area_key(key_gen, header[0x207])?;
        let mut enc_ctr_key = [0u8; 16];
        enc_ctr_key.copy_from_slice(&header[0x320..0x330]);
        let ctr_key = aes_ecb_decrypt_block(&kaek, &enc_ctr_key);
        let section_ctr = u64::from_le_bytes(header[fsh + 0x140..fsh + 0x148].try_into().unwrap());
        Some((ctr_key, section_ctr.to_be_bytes()))
    } else if enc_type == 1 {
        None
    } else {
        return Err(CoreError::Message(lang.t("fwBadMeta").into()));
    };

    let sec = &mut raw[start..end];
    if let Some((ctr_key, ctr_base)) = ctr_info {
        aes_ctr_xor(&ctr_key, &ctr_base, sec, start as u64);
    }

    let block_size =
        u32::from_le_bytes(header[fsh + 0x28..fsh + 0x2C].try_into().unwrap()) as usize;
    let ht_off = u64::from_le_bytes(header[fsh + 0x30..fsh + 0x38].try_into().unwrap()) as usize;
    let ht_size = u64::from_le_bytes(header[fsh + 0x38..fsh + 0x40].try_into().unwrap()) as usize;
    let pfs_off = u64::from_le_bytes(header[fsh + 0x40..fsh + 0x48].try_into().unwrap()) as usize;
    let pfs_size = u64::from_le_bytes(header[fsh + 0x48..fsh + 0x50].try_into().unwrap()) as usize;

    if block_size == 0 || pfs_off + pfs_size > sec.len() || ht_off + ht_size > sec.len() {
        return Err(CoreError::Message(lang.t("fwBadMeta").into()));
    }

    {
        let pfs = &mut sec[pfs_off..pfs_off + pfs_size];
        if pfs.len() < 0x10 || &pfs[0..4] != b"PFS0" {
            return Err(CoreError::Message(lang.t("fwBadMeta").into()));
        }
        let count = u32::from_le_bytes(pfs[4..8].try_into().unwrap()) as usize;
        let str_size = u32::from_le_bytes(pfs[8..12].try_into().unwrap()) as usize;
        let data_start = 0x10 + 0x18 * count + str_size;

        let mut cnmt_range: Option<(usize, usize)> = None;
        for i in 0..count {
            let e_off = 0x10 + 0x18 * i;
            let f_off = u64::from_le_bytes(pfs[e_off..e_off + 8].try_into().unwrap()) as usize;
            let f_size =
                u64::from_le_bytes(pfs[e_off + 8..e_off + 16].try_into().unwrap()) as usize;
            let name_off =
                u32::from_le_bytes(pfs[e_off + 16..e_off + 20].try_into().unwrap()) as usize;
            let str_start = 0x10 + 0x18 * count + name_off;
            let str_end = pfs[str_start..]
                .iter()
                .position(|&b| b == 0)
                .map_or(pfs.len(), |p| str_start + p);
            let fname = String::from_utf8_lossy(&pfs[str_start..str_end]);
            if fname.to_ascii_lowercase().ends_with(".cnmt") {
                cnmt_range = Some((data_start + f_off, data_start + f_off + f_size));
                break;
            }
        }

        let (c_start, c_end) =
            cnmt_range.ok_or_else(|| CoreError::Message(lang.t("fwBadMeta").into()))?;
        if c_end > pfs.len() || c_end - c_start < 0x20 {
            return Err(CoreError::Message(lang.t("fwBadMeta").into()));
        }

        let cnmt = &mut pfs[c_start..c_end];
        let title_type = cnmt[0x0C];
        let ext_size = u16::from_le_bytes(cnmt[0x0E..0x10].try_into().unwrap()) as usize;
        let content_count = u16::from_le_bytes(cnmt[0x10..0x12].try_into().unwrap()) as usize;

        if patch_rsv && (title_type == 0x80 || title_type == 0x81) && cnmt.len() >= 0x2C {
            let rsv = u32::from_le_bytes(cnmt[0x28..0x2C].try_into().unwrap());
            let target_fw = TARGETS
                .iter()
                .find(|(kg, _)| *kg == target_key_gen)
                .map(|(_, fw)| *fw)
                .unwrap_or("9.1.0");
            let target_ver = encode_version(target_fw);
            if rsv > target_ver {
                cnmt[0x28..0x2C].copy_from_slice(&target_ver.to_le_bytes());
                reporter.log(&lang.fmt(
                    "fwLogRsv",
                    &[&decode_version(rsv), &decode_version(target_ver)],
                ));
            }
        }

        for i in 0..content_count {
            let rec_off = 0x20 + ext_size + 0x38 * i;
            if rec_off + 0x38 > cnmt.len() {
                break;
            }
            let rec = &mut cnmt[rec_off..rec_off + 0x38];
            let old_id = &rec[0x20..0x30];
            if let Some(p) = patched.iter().find(|x| x.old_id == old_id) {
                rec[0x00..0x20].copy_from_slice(&p.new_hash);
                rec[0x20..0x30].copy_from_slice(&p.new_hash[..16]);
            }
        }
    }

    // Recompute HierarchicalSha256 block hashes, master hash, and section header hash
    let blocks = pfs_size.div_ceil(block_size);
    let mut new_table = vec![0u8; ht_size];
    for b in 0..blocks {
        let b_start = pfs_off + b * block_size;
        let b_len = block_size.min(pfs_size - b * block_size);
        let h = Sha256::digest(&sec[b_start..b_start + b_len]);
        if (b + 1) * 32 <= new_table.len() {
            new_table[b * 32..(b + 1) * 32].copy_from_slice(&h);
        }
    }
    sec[ht_off..ht_off + ht_size].copy_from_slice(&new_table);

    let master_hash = Sha256::digest(&new_table);
    header[fsh + 0x08..fsh + 0x28].copy_from_slice(&master_hash);
    let fsh_hash = Sha256::digest(&header[fsh..fsh + 0x200]);
    header[0x280 + 0x20 * section..0x280 + 0x20 * (section + 1)].copy_from_slice(&fsh_hash);

    if let Some((ctr_key, ctr_base)) = ctr_info {
        aes_ctr_xor(&ctr_key, &ctr_base, sec, start as u64);
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_firmware_versions() {
        for &(_, fw) in TARGETS {
            let enc = encode_version(fw);
            assert_eq!(decode_version(enc), fw);
        }
    }
}
