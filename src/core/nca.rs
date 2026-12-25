use std::fs;
use std::path::Path;
use std::sync::Arc;

use crate::core::bktr::{
    AesCtrExStorage, AesCtrStorage, IndirectStorage, parse_ctr_ex_table, parse_indirect_table,
};
use crate::core::crypto::{KeySet, aes_ecb_decrypt_block, aes_xts_nintendo, is_zero};
use crate::core::pfs0::Pfs0Reader;
use crate::core::romfs::RomFsReader;
use crate::core::{CoreError, CoreResult, ReadStorage, SubStorage};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NcaContentType {
    Program = 0,
    Meta = 1,
    Control = 2,
    Manual = 3,
    Data = 4,
    PublicData = 5,
}

impl NcaContentType {
    pub fn from_u8(v: u8) -> CoreResult<Self> {
        match v {
            0 => Ok(Self::Program),
            1 => Ok(Self::Meta),
            2 => Ok(Self::Control),
            3 => Ok(Self::Manual),
            4 => Ok(Self::Data),
            5 => Ok(Self::PublicData),
            other => Err(CoreError::Message(format!(
                "Unknown NCA content type: {other}"
            ))),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Program => "Program",
            Self::Meta => "Meta",
            Self::Control => "Control",
            Self::Manual => "Manual",
            Self::Data => "Data",
            Self::PublicData => "PublicData",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NcaSectionType {
    Code,
    Data,
    Logo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum NcaEncryptionType {
    Auto = 0,
    None = 1,
    AesXts = 2,
    AesCtr = 3,
    AesCtrEx = 4,
}

impl NcaEncryptionType {
    pub fn from_u8(v: u8) -> u8 {
        v
    }
}

#[derive(Debug, Clone)]
pub struct NcaSectionEntry {
    pub start_offset: u64,
    pub end_offset: u64,
    pub enabled: bool,
}

impl NcaSectionEntry {
    pub fn size(&self) -> u64 {
        self.end_offset.saturating_sub(self.start_offset)
    }
}

#[derive(Debug, Clone)]
pub struct NcaFsHeader {
    pub raw: [u8; 0x200],
    pub fs_type: u8,         // 0 = RomFs, 1 = PartitionFs (PFS0)
    pub hash_type: u8,       // 2 = HierarchicalSha256, 3 = HierarchicalIntegrity (IVFC)
    pub encryption_type: u8, // 1 = None, 2 = XTS, 3 = CTR, 4 = CTR-EX (BKTR)
    pub section_ctr: u64,
}

impl NcaFsHeader {
    pub fn parse(raw: &[u8]) -> Self {
        let mut arr = [0u8; 0x200];
        arr.copy_from_slice(&raw[..0x200]);
        let fs_type = arr[0x02];
        let hash_type = arr[0x03];
        let encryption_type = arr[0x04];
        let section_ctr = u64::from_le_bytes(arr[0x140..0x148].try_into().unwrap());
        Self {
            raw: arr,
            fs_type,
            hash_type,
            encryption_type,
            section_ctr,
        }
    }

    pub fn is_patch_section(&self) -> bool {
        self.encryption_type == NcaEncryptionType::AesCtrEx as u8
            && self.indirect_size() > 0
            && &self.raw[0x110..0x114] == b"BKTR"
    }

    pub fn pfs0_offset(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x40..0x48].try_into().unwrap())
    }

    pub fn pfs0_size(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x48..0x50].try_into().unwrap())
    }

    /// Extract the RomFS data layer `(offset, size)` from an IVFC (HierarchicalIntegrity) hash header.
    pub fn ivfc_data_layer(&self) -> CoreResult<(u64, u64)> {
        if &self.raw[0x08..0x0C] != b"IVFC" {
            return Err(CoreError::Message(
                "Missing IVFC magic in RomFS section header".into(),
            ));
        }
        let max_layers = u32::from_le_bytes(self.raw[0x14..0x18].try_into().unwrap()) as usize;
        if !(2..=7).contains(&max_layers) {
            return Err(CoreError::Message(format!(
                "Invalid IVFC max_layers: {max_layers}"
            )));
        }
        let data_level = max_layers - 2;
        let level_off = 0x18 + data_level * 0x18;
        let logical_offset =
            u64::from_le_bytes(self.raw[level_off..level_off + 8].try_into().unwrap());
        let size = u64::from_le_bytes(self.raw[level_off + 8..level_off + 16].try_into().unwrap());
        Ok((logical_offset, size))
    }

    pub fn indirect_offset(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x100..0x108].try_into().unwrap())
    }

    pub fn indirect_size(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x108..0x110].try_into().unwrap())
    }

    pub fn aes_ctr_ex_offset(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x120..0x128].try_into().unwrap())
    }

    pub fn aes_ctr_ex_size(&self) -> u64 {
        u64::from_le_bytes(self.raw[0x128..0x130].try_into().unwrap())
    }
}

/// Decrypted NCA header and backing storage.
pub struct Nca {
    storage: Arc<dyn ReadStorage>,
    pub raw_header: [u8; 0xC00],
    pub magic: [u8; 4],
    pub content_type: NcaContentType,
    pub key_generation: u8,
    pub key_area_key_index: u8,
    pub title_id: u64,
    pub rights_id: [u8; 16],
    pub sections: [NcaSectionEntry; 4],
    pub fs_headers: [NcaFsHeader; 4],
    keys: Arc<KeySet>,
}

impl Nca {
    pub fn open(keys: Arc<KeySet>, storage: Arc<dyn ReadStorage>) -> CoreResult<Self> {
        if is_zero(&keys.header_key) {
            return Err(CoreError::Message("Missing header_key in prod.keys".into()));
        }
        if storage.len() < 0xC00 {
            return Err(CoreError::Message(
                "NCA file is smaller than 0xC00 bytes".into(),
            ));
        }
        let mut header = [0u8; 0xC00];
        storage.read_exact_at(0, &mut header)?;

        // Decrypt first 0x400 (NCA3 encrypts full 0xC00 with sequential sectors; NCA2 resets tweak per section header).
        aes_xts_nintendo(&keys.header_key, &mut header[..0x400], 0x200, 0, true);
        let magic: [u8; 4] = header[0x200..0x204].try_into().unwrap();
        if &magic == b"NCA3" {
            aes_xts_nintendo(&keys.header_key, &mut header[0x400..0xC00], 0x200, 2, true);
        } else if &magic == b"NCA2" {
            for i in 0..4 {
                let start = 0x400 + i * 0x200;
                aes_xts_nintendo(
                    &keys.header_key,
                    &mut header[start..start + 0x200],
                    0x200,
                    0,
                    true,
                );
            }
        } else {
            return Err(CoreError::Message(
                "Invalid NCA header (bad header_key or corrupt file)".into(),
            ));
        }

        let content_type = NcaContentType::from_u8(header[0x205])?;
        let key_generation = header[0x206].max(header[0x220]);
        let key_area_key_index = header[0x207];
        let title_id = u64::from_le_bytes(header[0x210..0x218].try_into().unwrap());
        let mut rights_id = [0u8; 16];
        rights_id.copy_from_slice(&header[0x230..0x240]);

        let sections = std::array::from_fn(|i| {
            let off = 0x240 + i * 0x10;
            let start_u = u32::from_le_bytes(header[off..off + 4].try_into().unwrap()) as u64;
            let end_u = u32::from_le_bytes(header[off + 4..off + 8].try_into().unwrap()) as u64;
            let enabled = u32::from_le_bytes(header[off + 8..off + 12].try_into().unwrap()) != 0
                && end_u > start_u;
            NcaSectionEntry {
                start_offset: start_u * 0x200,
                end_offset: end_u * 0x200,
                enabled,
            }
        });

        let fs_headers = std::array::from_fn(|i| {
            let off = 0x400 + i * 0x200;
            NcaFsHeader::parse(&header[off..off + 0x200])
        });

        Ok(Self {
            storage,
            raw_header: header,
            magic,
            content_type,
            key_generation,
            key_area_key_index,
            title_id,
            rights_id,
            sections,
            fs_headers,
            keys,
        })
    }

    pub fn has_rights_id(&self) -> bool {
        !is_zero(&self.rights_id)
    }

    pub fn is_patch(&self) -> bool {
        (0..4).any(|i| self.sections[i].enabled && self.fs_headers[i].is_patch_section())
    }

    /// Decrypt one of the 4 key-area keys (`0..4`) using `key_area_key[keygen][key_index]`.
    pub fn decrypt_key_area_key(&self, slot: usize) -> CoreResult<[u8; 16]> {
        let kaek = self
            .keys
            .get_key_area_key(self.key_generation, self.key_area_key_index)?;
        let off = 0x300 + slot * 0x10;
        let mut enc = [0u8; 16];
        enc.copy_from_slice(&self.raw_header[off..off + 16]);
        Ok(aes_ecb_decrypt_block(&kaek, &enc))
    }

    /// Look up the titlekey for this NCA's `rights_id` in `KeySet::external_keys`.
    pub fn get_title_key(&self) -> CoreResult<[u8; 16]> {
        self.keys
            .external_keys
            .get(&self.rights_id)
            .copied()
            .ok_or_else(|| {
                CoreError::Message(format!(
                    "Missing titlekey for rights ID {}",
                    hex::encode(self.rights_id)
                ))
            })
    }

    /// Key used to decrypt CTR / CTR-EX sections.
    pub fn section_ctr_key(&self) -> CoreResult<[u8; 16]> {
        if self.has_rights_id() {
            self.get_title_key()
        } else {
            self.decrypt_key_area_key(2)
        }
    }

    pub fn section_index(&self, kind: NcaSectionType) -> Option<usize> {
        let idx = match (self.content_type, kind) {
            (NcaContentType::Program, NcaSectionType::Code) => 0,
            (NcaContentType::Program, NcaSectionType::Data) => 1,
            (NcaContentType::Program, NcaSectionType::Logo) => 2,
            (NcaContentType::Meta, NcaSectionType::Data) => 0,
            (NcaContentType::Control, NcaSectionType::Data) => 0,
            (NcaContentType::Manual, NcaSectionType::Data) => 0,
            (NcaContentType::Data, NcaSectionType::Data) => 0,
            (NcaContentType::PublicData, NcaSectionType::Data) => 0,
            _ => return None,
        };
        self.sections[idx].enabled.then_some(idx)
    }

    pub fn can_open_section(&self, kind: NcaSectionType) -> bool {
        self.section_index(kind).is_some()
    }

    /// Open a decrypted raw section storage (for None or AesCtr).
    fn open_decrypted_section(&self, index: usize) -> CoreResult<Arc<dyn ReadStorage>> {
        let entry = &self.sections[index];
        let fsh = &self.fs_headers[index];
        if !entry.enabled {
            return Err(CoreError::Message(format!(
                "NCA section {index} is disabled"
            )));
        }
        let raw_slice: Arc<dyn ReadStorage> = Arc::new(SubStorage::new(
            Arc::clone(&self.storage),
            entry.start_offset,
            entry.size(),
        ));

        match fsh.encryption_type {
            1 => Ok(raw_slice), // None
            3 => {
                let key = self.section_ctr_key()?;
                let counter_base = fsh.section_ctr.to_be_bytes();
                Ok(Arc::new(AesCtrStorage::new(
                    raw_slice,
                    key,
                    counter_base,
                    entry.start_offset,
                )))
            }
            other => Err(CoreError::Message(format!(
                "Unsupported NCA section encryption type: {other}"
            ))),
        }
    }

    /// Open an ExeFS / PFS0 section (`Code` or `Meta`).
    pub fn open_pfs0(&self, kind: NcaSectionType) -> CoreResult<Pfs0Reader> {
        let idx = self
            .section_index(kind)
            .ok_or_else(|| CoreError::Message("NCA does not have requested PFS0 section".into()))?;
        let fsh = &self.fs_headers[idx];
        let sec = self.open_decrypted_section(idx)?;
        let pfs_slice: Arc<dyn ReadStorage> =
            Arc::new(SubStorage::new(sec, fsh.pfs0_offset(), fsh.pfs0_size()));
        Pfs0Reader::open(pfs_slice)
    }

    /// Open a RomFS section (`Data`) without a patch.
    pub fn open_romfs(&self, kind: NcaSectionType) -> CoreResult<RomFsReader> {
        let idx = self.section_index(kind).ok_or_else(|| {
            CoreError::Message("NCA does not have requested RomFS section".into())
        })?;
        let fsh = &self.fs_headers[idx];
        let sec = self.open_decrypted_section(idx)?;
        let (off, size) = fsh.ivfc_data_layer()?;
        let rom_slice: Arc<dyn ReadStorage> = Arc::new(SubStorage::new(sec, off, size));
        RomFsReader::open(rom_slice)
    }

    /// Open a RomFS section with an update patch NCA applied on top via BKTR (`IndirectStorage` + `AesCtrExStorage`).
    pub fn open_romfs_with_patch(
        &self,
        patch: &Nca,
        kind: NcaSectionType,
    ) -> CoreResult<RomFsReader> {
        let base_idx = self
            .section_index(kind)
            .ok_or_else(|| CoreError::Message("Base NCA has no Data section".into()))?;
        let patch_idx = patch
            .section_index(kind)
            .ok_or_else(|| CoreError::Message("Patch NCA has no Data section".into()))?;

        let patch_fsh = &patch.fs_headers[patch_idx];
        if !patch_fsh.is_patch_section() {
            // Standalone non-BKTR update RomFS replaces base completely
            return patch.open_romfs(kind);
        }

        let base_sec = self.open_decrypted_section(base_idx)?;
        let patch_entry = &patch.sections[patch_idx];
        let patch_raw: Arc<dyn ReadStorage> = Arc::new(SubStorage::new(
            Arc::clone(&patch.storage),
            patch_entry.start_offset,
            patch_entry.size(),
        ));

        let patch_key = patch.section_ctr_key()?;
        let patch_ctr_base = patch_fsh.section_ctr.to_be_bytes();

        // Both BKTR tables are stored encrypted with regular AES-CTR using the section's base counter.
        let table_ctr_storage = AesCtrStorage::new(
            Arc::clone(&patch_raw),
            patch_key,
            patch_ctr_base,
            patch_entry.start_offset,
        );

        let mut ctr_ex_bytes = vec![0u8; patch_fsh.aes_ctr_ex_size() as usize];
        table_ctr_storage.read_exact_at(patch_fsh.aes_ctr_ex_offset(), &mut ctr_ex_bytes)?;
        let (ctr_ex_entries, ctr_ex_end) = parse_ctr_ex_table(&ctr_ex_bytes)?;

        let mut indirect_bytes = vec![0u8; patch_fsh.indirect_size() as usize];
        table_ctr_storage.read_exact_at(patch_fsh.indirect_offset(), &mut indirect_bytes)?;
        let (indirect_entries, indirect_end) = parse_indirect_table(&indirect_bytes)?;

        let patch_data_storage: Arc<dyn ReadStorage> = Arc::new(AesCtrExStorage::new(
            patch_raw,
            patch_key,
            patch_ctr_base,
            patch_entry.start_offset,
            ctr_ex_entries,
            ctr_ex_end,
        ));

        let merged_section: Arc<dyn ReadStorage> = Arc::new(IndirectStorage::new(
            base_sec,
            patch_data_storage,
            indirect_entries,
            indirect_end,
        ));

        let (rom_off, rom_size) = patch_fsh.ivfc_data_layer()?;
        let rom_slice: Arc<dyn ReadStorage> =
            Arc::new(SubStorage::new(merged_section, rom_off, rom_size));
        RomFsReader::open(rom_slice)
    }
}

/// Extract the first non-empty title name and display version string from a `control.nacp` file.
/// Supports both classic uncompressed NACP title entries and FW 20.0+ deflate-compressed title blocks.
pub fn read_nacp(path: &Path) -> CoreResult<(String, String)> {
    let data = fs::read(path)?;
    let version = read_c_string(&data, 0x3060, 0x10);

    // Classic NACP stores 16 language entries (0x300 bytes each) starting at 0x0000.
    // FW 20.0+ (Switch 2 compatibility updates) can store a u16 LE length + raw deflate stream at 0x0000.
    let title_buf: Vec<u8> = if data.len() >= 0x3000 && looks_compressed_nacp(&data) {
        let comp_len = u16::from_le_bytes([data[0], data[1]]) as usize;
        if 2 + comp_len <= 0x3000 {
            use std::io::Read as _;
            let mut dec = flate2::read::DeflateDecoder::new(&data[2..2 + comp_len]);
            let mut out = Vec::new();
            if dec.read_to_end(&mut out).is_ok() && !out.is_empty() {
                out
            } else {
                data.clone()
            }
        } else {
            data.clone()
        }
    } else {
        data.clone()
    };

    let mut name = "?".to_owned();
    for i in 0..16 {
        let s = read_c_string(&title_buf, i * 0x300, 0x200);
        if !s.is_empty() && !s.chars().any(|c| c.is_control()) {
            name = s;
            break;
        }
    }
    Ok((name, version))
}

fn looks_compressed_nacp(data: &[u8]) -> bool {
    let slice = &data[..0x200.min(data.len())];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    let head = &slice[..end];
    std::str::from_utf8(head).is_err() || head.iter().any(|&b| b < 0x20)
}

fn read_c_string(data: &[u8], offset: usize, max_len: usize) -> String {
    if offset + max_len > data.len() {
        return String::new();
    }
    let slice = &data[offset..offset + max_len];
    let len = slice.iter().position(|&b| b == 0).unwrap_or(max_len);
    String::from_utf8_lossy(&slice[..len]).into_owned()
}
