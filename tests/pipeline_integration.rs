use std::fs;
use std::io::Write;
use std::sync::Arc;

use nx_extractor_rs::core::converter::{ConvertOptions, ConvertTarget, convert_item};
use nx_extractor_rs::core::crypto::{aes_ctr_xor, aes_ecb_encrypt_block, aes_xts_nintendo};
use nx_extractor_rs::core::extractor::{ExtractOptions, run_extract};
use nx_extractor_rs::core::firmware_patcher::{FirmwarePatchOptions, patch_firmware_file};
use nx_extractor_rs::core::pfs0::{Pfs0Reader, Pfs0Writer};
use nx_extractor_rs::core::{FileStorage, NullReporter, ReadStorage};
use nx_extractor_rs::lang::Language;
use sha2::{Digest, Sha256};

fn build_pfs0_bytes(files: &[(&str, &[u8])]) -> Vec<u8> {
    let mut strings = Vec::new();
    let mut name_offs = Vec::new();
    for (name, _) in files {
        name_offs.push(strings.len() as u32);
        strings.extend_from_slice(name.as_bytes());
        strings.push(0);
    }
    while strings.len() % 16 != 0 {
        strings.push(0);
    }

    let mut out = Vec::new();
    out.extend_from_slice(b"PFS0");
    out.extend_from_slice(&(files.len() as u32).to_le_bytes());
    out.extend_from_slice(&(strings.len() as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let mut data_off = 0u64;
    for (i, (_, data)) in files.iter().enumerate() {
        out.extend_from_slice(&data_off.to_le_bytes());
        out.extend_from_slice(&(data.len() as u64).to_le_bytes());
        out.extend_from_slice(&name_offs[i].to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        data_off += data.len() as u64;
    }
    out.extend_from_slice(&strings);
    for (_, data) in files {
        out.extend_from_slice(data);
    }
    out
}

fn build_romfs_bytes(filename: &str, payload: &[u8]) -> Vec<u8> {
    let sentinel = 0xFFFF_FFFFu32;
    let mut img = vec![0u8; 0x200 + payload.len()];
    img[0x00..0x08].copy_from_slice(&0x50u64.to_le_bytes());
    img[0x18..0x20].copy_from_slice(&0x50u64.to_le_bytes());
    img[0x20..0x28].copy_from_slice(&0x18u64.to_le_bytes());
    img[0x38..0x40].copy_from_slice(&0x80u64.to_le_bytes());
    img[0x40..0x48].copy_from_slice(&0x60u64.to_le_bytes());
    img[0x48..0x50].copy_from_slice(&0x100u64.to_le_bytes());

    img[0x50..0x54].copy_from_slice(&0u32.to_le_bytes());
    img[0x54..0x58].copy_from_slice(&sentinel.to_le_bytes());
    img[0x58..0x5C].copy_from_slice(&sentinel.to_le_bytes());
    img[0x5C..0x60].copy_from_slice(&0u32.to_le_bytes());
    img[0x60..0x64].copy_from_slice(&sentinel.to_le_bytes());

    let fname = filename.as_bytes();
    img[0x80..0x84].copy_from_slice(&0u32.to_le_bytes());
    img[0x84..0x88].copy_from_slice(&sentinel.to_le_bytes());
    img[0x88..0x90].copy_from_slice(&0u64.to_le_bytes());
    img[0x90..0x98].copy_from_slice(&(payload.len() as u64).to_le_bytes());
    img[0x98..0x9C].copy_from_slice(&sentinel.to_le_bytes());
    img[0x9C..0xA0].copy_from_slice(&(fname.len() as u32).to_le_bytes());
    img[0xA0..0xA0 + fname.len()].copy_from_slice(fname);
    img[0x100..0x100 + payload.len()].copy_from_slice(payload);
    img
}

/// Build an encrypted NCA3 (Program with ExeFS + RomFS, or Meta with `.cnmt`).
fn build_program_nca(
    header_key: &[u8; 32],
    kaek: &[u8; 16],
    key_gen: u8,
    title_id: u64,
    exefs_payload: &[u8],
    romfs_payload: &[u8],
) -> Vec<u8> {
    let ctr_key = [0x77u8; 16];
    let sec0_start = 0x4000usize;
    let sec0_size = 0x2000usize;
    let sec1_start = sec0_start + sec0_size;
    let sec1_size = 0x2000usize;
    let total_size = sec1_start + sec1_size;

    let mut nca = vec![0u8; total_size];
    let mut hdr = [0u8; 0xC00];
    hdr[0x200..0x204].copy_from_slice(b"NCA3");
    hdr[0x205] = 0; // Program
    hdr[0x206] = 2;
    hdr[0x207] = 0; // Application key index
    hdr[0x208..0x210].copy_from_slice(&(total_size as u64).to_le_bytes());
    hdr[0x210..0x218].copy_from_slice(&title_id.to_le_bytes());
    hdr[0x220] = key_gen;

    // Section 0: ExeFS PFS0
    hdr[0x240..0x244].copy_from_slice(&((sec0_start / 0x200) as u32).to_le_bytes());
    hdr[0x244..0x248].copy_from_slice(&(((sec0_start + sec0_size) / 0x200) as u32).to_le_bytes());
    hdr[0x248..0x24C].copy_from_slice(&1u32.to_le_bytes());

    // Section 1: RomFS IVFC
    hdr[0x250..0x254].copy_from_slice(&((sec1_start / 0x200) as u32).to_le_bytes());
    hdr[0x254..0x258].copy_from_slice(&(((sec1_start + sec1_size) / 0x200) as u32).to_le_bytes());
    hdr[0x258..0x25C].copy_from_slice(&1u32.to_le_bytes());

    // Encrypted key area (slot 2 = CTR key)
    let enc_ctr = aes_ecb_encrypt_block(kaek, &ctr_key);
    hdr[0x320..0x330].copy_from_slice(&enc_ctr);

    // FsHeader 0 (ExeFS PFS0, AES-CTR)
    let fsh0 = 0x400;
    hdr[fsh0 + 0x02] = 1; // PartitionFs
    hdr[fsh0 + 0x03] = 2; // HierarchicalSha256
    hdr[fsh0 + 0x04] = 3; // AesCtr
    let pfs0_off = 0x200u64;
    hdr[fsh0 + 0x40..fsh0 + 0x48].copy_from_slice(&pfs0_off.to_le_bytes());
    hdr[fsh0 + 0x48..fsh0 + 0x50].copy_from_slice(&(exefs_payload.len() as u64).to_le_bytes());
    let sec0_ctr = 0x0102_0304_0506_0708u64;
    hdr[fsh0 + 0x140..fsh0 + 0x148].copy_from_slice(&sec0_ctr.to_le_bytes());

    // FsHeader 1 (RomFS IVFC, AES-CTR)
    let fsh1 = 0x600;
    hdr[fsh1 + 0x02] = 0; // RomFs
    hdr[fsh1 + 0x03] = 3; // IVFC
    hdr[fsh1 + 0x04] = 3; // AesCtr
    hdr[fsh1 + 0x08..fsh1 + 0x0C].copy_from_slice(b"IVFC");
    hdr[fsh1 + 0x14..fsh1 + 0x18].copy_from_slice(&7u32.to_le_bytes()); // max_layers = 7 -> level 5
    let lvl5 = fsh1 + 0x18 + 5 * 0x18;
    let romfs_off = 0x200u64;
    hdr[lvl5..lvl5 + 8].copy_from_slice(&romfs_off.to_le_bytes());
    hdr[lvl5 + 8..lvl5 + 16].copy_from_slice(&(romfs_payload.len() as u64).to_le_bytes());
    let sec1_ctr = 0x1112_1314_1516_1718u64;
    hdr[fsh1 + 0x140..fsh1 + 0x148].copy_from_slice(&sec1_ctr.to_le_bytes());

    // Write section payloads and encrypt them with AES-CTR
    nca[sec0_start + pfs0_off as usize..sec0_start + pfs0_off as usize + exefs_payload.len()]
        .copy_from_slice(exefs_payload);
    aes_ctr_xor(
        &ctr_key,
        &sec0_ctr.to_be_bytes(),
        &mut nca[sec0_start..sec0_start + sec0_size],
        sec0_start as u64,
    );

    nca[sec1_start + romfs_off as usize..sec1_start + romfs_off as usize + romfs_payload.len()]
        .copy_from_slice(romfs_payload);
    aes_ctr_xor(
        &ctr_key,
        &sec1_ctr.to_be_bytes(),
        &mut nca[sec1_start..sec1_start + sec1_size],
        sec1_start as u64,
    );

    aes_xts_nintendo(header_key, &mut hdr, 0x200, 0, false);
    nca[..0xC00].copy_from_slice(&hdr);
    nca
}

fn build_meta_nca(
    header_key: &[u8; 32],
    kaek: &[u8; 16],
    key_gen: u8,
    title_id: u64,
    program_hash: &[u8; 32],
    rsv: u32,
) -> Vec<u8> {
    let ctr_key = [0x88u8; 16];
    let sec0_start = 0x4000usize;
    let sec0_size = 0x2000usize;
    let total_size = sec0_start + sec0_size;

    // Minimal Application CNMT with 1 content record
    let mut cnmt = vec![0u8; 0x30 + 0x38];
    cnmt[0x00..0x08].copy_from_slice(&title_id.to_le_bytes());
    cnmt[0x0C] = 0x80; // Application
    cnmt[0x0E..0x10].copy_from_slice(&0x10u16.to_le_bytes()); // ext_size = 0x10
    cnmt[0x10..0x12].copy_from_slice(&1u16.to_le_bytes()); // content_count = 1
    cnmt[0x28..0x2C].copy_from_slice(&rsv.to_le_bytes());
    cnmt[0x30..0x50].copy_from_slice(program_hash);
    cnmt[0x50..0x60].copy_from_slice(&program_hash[..16]);

    let pfs0 = build_pfs0_bytes(&[("Application_0100.cnmt", &cnmt)]);

    let mut nca = vec![0u8; total_size];
    let mut hdr = [0u8; 0xC00];
    hdr[0x200..0x204].copy_from_slice(b"NCA3");
    hdr[0x205] = 1; // Meta
    hdr[0x206] = 2;
    hdr[0x207] = 0;
    hdr[0x208..0x210].copy_from_slice(&(total_size as u64).to_le_bytes());
    hdr[0x210..0x218].copy_from_slice(&title_id.to_le_bytes());
    hdr[0x220] = key_gen;
    hdr[0x240..0x244].copy_from_slice(&((sec0_start / 0x200) as u32).to_le_bytes());
    hdr[0x244..0x248].copy_from_slice(&(((sec0_start + sec0_size) / 0x200) as u32).to_le_bytes());
    hdr[0x248..0x24C].copy_from_slice(&1u32.to_le_bytes());

    let enc_ctr = aes_ecb_encrypt_block(kaek, &ctr_key);
    hdr[0x320..0x330].copy_from_slice(&enc_ctr);

    let fsh0 = 0x400;
    hdr[fsh0 + 0x02] = 1; // PartitionFs
    hdr[fsh0 + 0x03] = 2; // HierarchicalSha256
    hdr[fsh0 + 0x04] = 3; // AesCtr
    hdr[fsh0 + 0x28..fsh0 + 0x2C].copy_from_slice(&0x1000u32.to_le_bytes()); // block_size
    hdr[fsh0 + 0x30..fsh0 + 0x38].copy_from_slice(&0x0u64.to_le_bytes()); // ht_off
    hdr[fsh0 + 0x38..fsh0 + 0x40].copy_from_slice(&0x20u64.to_le_bytes()); // ht_size
    hdr[fsh0 + 0x40..fsh0 + 0x48].copy_from_slice(&0x200u64.to_le_bytes()); // pfs_off
    hdr[fsh0 + 0x48..fsh0 + 0x50].copy_from_slice(&(pfs0.len() as u64).to_le_bytes());
    let sec0_ctr = 0x2122_2324_2526_2728u64;
    hdr[fsh0 + 0x140..fsh0 + 0x148].copy_from_slice(&sec0_ctr.to_le_bytes());

    nca[sec0_start + 0x200..sec0_start + 0x200 + pfs0.len()].copy_from_slice(&pfs0);
    let block_hash = Sha256::digest(&pfs0);
    nca[sec0_start..sec0_start + 0x20].copy_from_slice(&block_hash);
    hdr[fsh0 + 0x08..fsh0 + 0x28]
        .copy_from_slice(&Sha256::digest(&nca[sec0_start..sec0_start + 0x20]));
    let fsh_hash = Sha256::digest(&hdr[fsh0..fsh0 + 0x200]);
    hdr[0x280..0x2A0].copy_from_slice(&fsh_hash);

    aes_ctr_xor(
        &ctr_key,
        &sec0_ctr.to_be_bytes(),
        &mut nca[sec0_start..sec0_start + sec0_size],
        sec0_start as u64,
    );

    aes_xts_nintendo(header_key, &mut hdr, 0x200, 0, false);
    nca[..0xC00].copy_from_slice(&hdr);
    nca
}

#[test]
fn full_nsp_extract_nsz_convert_and_firmware_patch_pipeline() {
    let tmp = tempfile::tempdir().unwrap();
    let header_key = [0x33u8; 32];
    let kaek_16 = [0x55u8; 16]; // keygen 17 -> index 16
    let kaek_10 = [0x66u8; 16]; // keygen 11 -> index 10
    let title_id = 0x0100_ABCD_EF01_2000u64;

    // Write prod.keys
    let prod_keys = tmp.path().join("prod.keys");
    fs::write(
        &prod_keys,
        format!(
            "header_key = {}\nkey_area_key_application_10 = {}\nkey_area_key_application_0a = {}\n",
            hex::encode(header_key),
            hex::encode(kaek_16),
            hex::encode(kaek_10),
        ),
    )
    .unwrap();

    // Build Program NCA (keygen 17) + Meta NCA (keygen 17, RSV 17.0.0)
    let exefs = build_pfs0_bytes(&[("main.npdm", b"META_STUB_DATA")]);
    let romfs = build_romfs_bytes("readme.txt", b"Hello from Rust NX Extractor!");
    let prog_nca = build_program_nca(&header_key, &kaek_16, 17, title_id, &exefs, &romfs);
    let prog_hash: [u8; 32] = Sha256::digest(&prog_nca).into();
    let prog_name = format!("{}.nca", hex::encode(&prog_hash[..16]));

    let meta_nca = build_meta_nca(
        &header_key,
        &kaek_16,
        17,
        title_id,
        &prog_hash,
        nx_extractor_rs::core::firmware_patcher::encode_version("17.0.0"),
    );
    let meta_hash: [u8; 32] = Sha256::digest(&meta_nca).into();
    let meta_name = format!("{}.cnmt.nca", hex::encode(&meta_hash[..16]));

    let nsp_path = tmp.path().join("game.nsp");
    let mut writer = Pfs0Writer::create(&nsp_path, Language::En).unwrap();
    writer
        .add_file(prog_name, |f| {
            f.write_all(&prog_nca)?;
            Ok(())
        })
        .unwrap();
    writer
        .add_file(meta_name, |f| {
            f.write_all(&meta_nca)?;
            Ok(())
        })
        .unwrap();
    writer.finish().unwrap();

    // 1. Convert NSP -> NSZ
    let nsz_dir = tmp.path().join("nsz_out");
    convert_item(
        &nsp_path,
        &ConvertOptions {
            prod_keys: Some(prod_keys.clone()),
            title_keys: None,
            output_dir: nsz_dir.clone(),
            target: ConvertTarget::Nsz,
            zstd_level: 3,
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();
    let nsz_path = nsz_dir.join("game.nsz");
    assert!(nsz_path.is_file());

    // 2. Extract directly from the compressed NSZ!
    let ext_dir = tmp.path().join("extracted");
    run_extract(
        &ExtractOptions {
            prod_keys: Some(prod_keys.clone()),
            title_keys: None,
            output_dir: ext_dir.clone(),
            base_file: Some(nsz_path.clone()),
            update_file: None,
            dlc_files: Vec::new(),
            exefs: true,
            romfs: true,
            nacp: true,
            dlc_romfs: true,
            path_filters: Vec::new(),
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();

    let game_out = ext_dir.join(format!("{title_id:016X}"));
    assert_eq!(
        fs::read(game_out.join("exefs/main.npdm")).unwrap(),
        b"META_STUB_DATA"
    );
    assert_eq!(
        fs::read(game_out.join("romfs/readme.txt")).unwrap(),
        b"Hello from Rust NX Extractor!"
    );

    // 3. Firmware-patch the NSZ down to keygen 11 (9.1.0), then extract with a prod.keys that ONLY has keygen 11!
    let fw_dir = tmp.path().join("patched");
    patch_firmware_file(
        &nsz_path,
        &FirmwarePatchOptions {
            prod_keys: prod_keys.clone(),
            title_keys: None,
            output_dir: fw_dir.clone(),
            target_key_gen: 11,
            patch_required_system_version: true,
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();
    let patched_nsp = fw_dir.join("game [FW 9.1.0].nsp");
    assert!(patched_nsp.is_file());

    // Verify patched NSP has valid PFS0 entries and extracts using ONLY keygen 11 keys!
    let patched_storage: Arc<dyn ReadStorage> = Arc::new(FileStorage::open(&patched_nsp).unwrap());
    let patched_pfs = Pfs0Reader::open(patched_storage).unwrap();
    assert_eq!(patched_pfs.entries().len(), 2);

    let old_fw_keys = tmp.path().join("old_prod.keys");
    fs::write(
        &old_fw_keys,
        format!(
            "header_key = {}\nkey_area_key_application_0a = {}\n",
            hex::encode(header_key),
            hex::encode(kaek_10),
        ),
    )
    .unwrap();

    let ext_patched = tmp.path().join("extracted_patched");
    run_extract(
        &ExtractOptions {
            prod_keys: Some(old_fw_keys),
            title_keys: None,
            output_dir: ext_patched.clone(),
            base_file: Some(patched_nsp),
            update_file: None,
            dlc_files: Vec::new(),
            exefs: true,
            romfs: true,
            nacp: false,
            dlc_romfs: false,
            path_filters: vec!["*.txt".into()],
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();

    let patched_game_out = ext_patched.join(format!("{title_id:016X}"));
    assert_eq!(
        fs::read(patched_game_out.join("romfs/readme.txt")).unwrap(),
        b"Hello from Rust NX Extractor!"
    );
    // Selective filter `*.txt` must skip `exefs/main.npdm`
    assert!(!patched_game_out.join("exefs/main.npdm").exists());
}

fn build_valid_switch1_npdm(program_id: u64) -> Vec<u8> {
    let aci_at = 0x80usize;
    let aci_len = 0x60usize;
    let acid_at = aci_at + aci_len;
    let acid_magic = 0x200usize;
    let acid_len = acid_magic + 0x70;
    let mut b = vec![0u8; acid_at + acid_len];

    b[0..4].copy_from_slice(b"META");
    b[0x70..0x74].copy_from_slice(&(aci_at as u32).to_le_bytes());
    b[0x74..0x78].copy_from_slice(&(aci_len as u32).to_le_bytes());
    b[0x78..0x7C].copy_from_slice(&(acid_at as u32).to_le_bytes());
    b[0x7C..0x80].copy_from_slice(&(acid_len as u32).to_le_bytes());

    let aci = &mut b[aci_at..aci_at + aci_len];
    aci[0..4].copy_from_slice(b"ACI0");
    aci[0x10..0x18].copy_from_slice(&program_id.to_le_bytes());
    aci[0x20..0x24].copy_from_slice(&0x40u32.to_le_bytes());
    aci[0x24..0x28].copy_from_slice(&0x1Cu32.to_le_bytes());
    aci[0x40] = 1;

    let acid = &mut b[acid_at..acid_at + acid_len];
    acid[acid_magic..acid_magic + 4].copy_from_slice(b"ACID");
    let signed_size = (acid_len - acid_magic / 2) as u32;
    acid[acid_magic + 4..acid_magic + 8].copy_from_slice(&signed_size.to_le_bytes());
    acid[acid_magic + 0x10..acid_magic + 0x18].copy_from_slice(&program_id.to_le_bytes());
    acid[acid_magic + 0x18..acid_magic + 0x20].copy_from_slice(&program_id.to_le_bytes());
    acid[acid_magic + 0x20..acid_magic + 0x24].copy_from_slice(&0x240u32.to_le_bytes());
    acid[acid_magic + 0x24..acid_magic + 0x28].copy_from_slice(&0x2Cu32.to_le_bytes());
    acid[acid_magic + 0x40] = 1;

    b
}

fn build_valid_nso() -> Vec<u8> {
    let mut b = vec![0u8; 0x130];
    b[0..4].copy_from_slice(b"NSO0");
    // flags = 0 (uncompressed, no hash flags)
    // text: file_off=0x100, mem_off=0x0, size=0x10
    b[0x10..0x14].copy_from_slice(&0x100u32.to_le_bytes());
    b[0x14..0x18].copy_from_slice(&0x0000u32.to_le_bytes());
    b[0x18..0x1C].copy_from_slice(&0x10u32.to_le_bytes());
    // ro: file_off=0x110, mem_off=0x1000, size=0x10
    b[0x20..0x24].copy_from_slice(&0x110u32.to_le_bytes());
    b[0x24..0x28].copy_from_slice(&0x1000u32.to_le_bytes());
    b[0x28..0x2C].copy_from_slice(&0x10u32.to_le_bytes());
    // data: file_off=0x120, mem_off=0x2000, size=0x10
    b[0x30..0x34].copy_from_slice(&0x120u32.to_le_bytes());
    b[0x34..0x38].copy_from_slice(&0x2000u32.to_le_bytes());
    b[0x38..0x3C].copy_from_slice(&0x10u32.to_le_bytes());
    // file sizes (text, ro, data)
    b[0x60..0x64].copy_from_slice(&0x10u32.to_le_bytes());
    b[0x64..0x68].copy_from_slice(&0x10u32.to_le_bytes());
    b[0x68..0x6C].copy_from_slice(&0x10u32.to_le_bytes());
    b
}

#[test]
fn native_nxformat_packer_roundtrip_without_external_dll() {
    let tmp = tempfile::tempdir().unwrap();
    let game_dir = tmp.path().join("switch_sample");
    let exefs = game_dir.join("exefs");
    let romfs = game_dir.join("romfs");
    fs::create_dir_all(&exefs).unwrap();
    fs::create_dir_all(&romfs).unwrap();

    let npdm = build_valid_switch1_npdm(0x0100_5555_6666_0000);
    fs::write(exefs.join("main.npdm"), &npdm).unwrap();
    fs::write(exefs.join("main"), build_valid_nso()).unwrap();
    fs::write(
        romfs.join("hello.bin"),
        b"native nxformat in rust!".repeat(64),
    )
    .unwrap();

    let out_dir = tmp.path().join("nx_out");
    convert_item(
        &game_dir,
        &ConvertOptions {
            prod_keys: None,
            title_keys: None,
            output_dir: out_dir.clone(),
            target: ConvertTarget::Nx,
            zstd_level: 3,
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();

    let nx_file = out_dir.join("switch_sample.nx");
    assert!(nx_file.is_file());

    // Extract the .nx archive back and verify contents
    let ext_dir = tmp.path().join("nx_extracted");
    run_extract(
        &ExtractOptions {
            prod_keys: None,
            title_keys: None,
            output_dir: ext_dir.clone(),
            base_file: Some(nx_file),
            update_file: None,
            dlc_files: Vec::new(),
            exefs: true,
            romfs: true,
            nacp: false,
            dlc_romfs: false,
            path_filters: Vec::new(),
            lang: Language::En,
        },
        &NullReporter,
    )
    .unwrap();

    let extracted_rom = ext_dir.join("switch_sample/base/romfs/hello.bin");
    assert_eq!(
        fs::read(&extracted_rom).unwrap(),
        b"native nxformat in rust!".repeat(64)
    );
}
