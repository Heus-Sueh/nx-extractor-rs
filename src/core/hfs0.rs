use std::sync::Arc;

use crate::core::{CoreError, CoreResult, ReadStorage, SubStorage};
use crate::lang::Language;

/// Single file entry inside an HFS0 container (XCI root / secure partition).
#[derive(Debug, Clone)]
pub struct Hfs0Entry {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

/// Reader for Hashed File System (HFS0) partitions.
pub struct Hfs0Reader {
    storage: Arc<dyn ReadStorage>,
    data_offset: u64,
    entries: Vec<Hfs0Entry>,
}

impl Hfs0Reader {
    pub fn open(storage: Arc<dyn ReadStorage>) -> CoreResult<Self> {
        let mut head = [0u8; 16];
        storage.read_exact_at(0, &mut head)?;
        if &head[0..4] != b"HFS0" {
            return Err(CoreError::Message("Invalid HFS0 header".into()));
        }
        let file_count = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let str_table_size = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as usize;

        let table_size = file_count
            .checked_mul(0x40)
            .ok_or_else(|| CoreError::Message("HFS0 entry table overflow".into()))?;
        let data_offset = 0x10u64 + table_size as u64 + str_table_size as u64;
        if data_offset > storage.len() {
            return Err(CoreError::Message("Truncated HFS0 header".into()));
        }

        let mut table_bytes = vec![0u8; table_size];
        storage.read_exact_at(0x10, &mut table_bytes)?;

        let mut str_table = vec![0u8; str_table_size];
        storage.read_exact_at(0x10 + table_size as u64, &mut str_table)?;

        let mut entries = Vec::with_capacity(file_count);
        for i in 0..file_count {
            let row = &table_bytes[i * 0x40..(i + 1) * 0x40];
            let offset = u64::from_le_bytes(row[0..8].try_into().unwrap());
            let size = u64::from_le_bytes(row[8..16].try_into().unwrap());
            let name_off = u32::from_le_bytes(row[16..20].try_into().unwrap()) as usize;
            if name_off >= str_table.len() {
                return Err(CoreError::Message("Invalid HFS0 string offset".into()));
            }
            let end = str_table[name_off..]
                .iter()
                .position(|&b| b == 0)
                .map_or(str_table.len(), |p| name_off + p);
            let name = String::from_utf8_lossy(&str_table[name_off..end]).into_owned();
            entries.push(Hfs0Entry { name, offset, size });
        }

        Ok(Self {
            storage,
            data_offset,
            entries,
        })
    }

    pub fn entries(&self) -> &[Hfs0Entry] {
        &self.entries
    }

    pub fn open_entry(&self, entry: &Hfs0Entry) -> Arc<dyn ReadStorage> {
        Arc::new(SubStorage::new(
            Arc::clone(&self.storage),
            self.data_offset + entry.offset,
            entry.size,
        ))
    }

    pub fn find(&self, name: &str) -> Option<&Hfs0Entry> {
        self.entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }
}

/// Open the `secure` HFS0 partition of an XCI/XCZ container (supporting both standard and
/// key-area-prefixed 0x1000-byte XCI dumps).
pub fn open_xci_secure_partition(
    storage: Arc<dyn ReadStorage>,
    lang: Language,
) -> CoreResult<Hfs0Reader> {
    let mut magic = [0u8; 4];
    let base_offset = if storage.len() >= 0x200
        && storage.read_exact_at(0x100, &mut magic).is_ok()
        && &magic == b"HEAD"
    {
        0u64
    } else if storage.len() >= 0x1200
        && storage.read_exact_at(0x1100, &mut magic).is_ok()
        && &magic == b"HEAD"
    {
        0x1000u64
    } else {
        return Err(CoreError::Message(
            "Invalid XCI header (HEAD magic missing)".into(),
        ));
    };

    let mut off_buf = [0u8; 8];
    storage.read_exact_at(base_offset + 0x130, &mut off_buf)?;
    let root_hfs0_offset = u64::from_le_bytes(off_buf);

    let root_slice: Arc<dyn ReadStorage> = Arc::new(SubStorage::new(
        storage,
        base_offset + root_hfs0_offset,
        u64::MAX,
    ));
    let root_hfs0 = Hfs0Reader::open(root_slice)?;
    let secure_entry = root_hfs0
        .find("secure")
        .ok_or_else(|| CoreError::Message(lang.t("noSecure").into()))?;
    Hfs0Reader::open(root_hfs0.open_entry(secure_entry))
}
