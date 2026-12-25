use std::io;
use std::sync::Arc;

use crate::core::crypto::aes_ctr_xor;
use crate::core::{CoreError, CoreResult, ReadStorage};

const NODE_SIZE: usize = 0x4000;

/// Random-access AES-128-CTR decrypted view over a section storage.
pub struct AesCtrStorage {
    inner: Arc<dyn ReadStorage>,
    key: [u8; 16],
    counter_base: [u8; 8],
    nca_base_offset: u64,
}

impl AesCtrStorage {
    pub fn new(
        inner: Arc<dyn ReadStorage>,
        key: [u8; 16],
        counter_base: [u8; 8],
        nca_base_offset: u64,
    ) -> Self {
        Self {
            inner,
            key,
            counter_base,
            nca_base_offset,
        }
    }
}

impl ReadStorage for AesCtrStorage {
    fn len(&self) -> u64 {
        self.inner.len()
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read_at(offset, buf)?;
        if n > 0 {
            aes_ctr_xor(
                &self.key,
                &self.counter_base,
                &mut buf[..n],
                self.nca_base_offset + offset,
            );
        }
        Ok(n)
    }
}

/// Entry inside a Switch BKTR AES-CTR-EX subsection table.
#[derive(Debug, Clone, Copy)]
pub struct CtrExEntry {
    pub offset: u64,
    pub generation: u32,
}

/// Entry inside a Switch BKTR IndirectStorage (relocation) table.
#[derive(Debug, Clone, Copy)]
pub struct IndirectEntry {
    pub virtual_offset: u64,
    pub physical_offset: u64,
    pub storage_index: u32,
}

/// Parse a Switch BucketTree table (header + 0x4000-byte nodes) into a flat sorted list of entries.
fn parse_bucket_tree<T>(
    table_bytes: &[u8],
    entry_size: usize,
    parse_entry: impl Fn(&[u8]) -> T,
) -> CoreResult<(Vec<T>, u64)> {
    if table_bytes.len() < NODE_SIZE {
        return Err(CoreError::Message(
            "BKTR table smaller than one node".into(),
        ));
    }
    // Offset header node (0x4000 bytes):
    //   0x00: u32 padding/zero
    //   0x04: u32 bucket_count
    //   0x08: u64 end_offset
    //   0x10..: u64 bucket_start_offsets[bucket_count]
    let bucket_count = u32::from_le_bytes(table_bytes[4..8].try_into().unwrap()) as usize;
    let total_end_offset = u64::from_le_bytes(table_bytes[8..16].try_into().unwrap());

    if bucket_count == 0 {
        return Ok((Vec::new(), total_end_offset));
    }

    let mut entries = Vec::new();
    for b in 0..bucket_count {
        let node_off = NODE_SIZE * (b + 1);
        if node_off + 0x10 > table_bytes.len() {
            return Err(CoreError::Message("BKTR bucket node out of bounds".into()));
        }
        let node = &table_bytes[node_off..];
        let count = u32::from_le_bytes(node[4..8].try_into().unwrap()) as usize;
        let max_entries = (node.len().min(NODE_SIZE) - 0x10) / entry_size;
        if count > max_entries {
            return Err(CoreError::Message(
                "BKTR bucket entry count overflow".into(),
            ));
        }
        for i in 0..count {
            let e = &node[0x10 + i * entry_size..0x10 + (i + 1) * entry_size];
            entries.push(parse_entry(e));
        }
    }
    Ok((entries, total_end_offset))
}

/// Parse a BKTR AES-CTR-EX table (subsection entries are 0x10 bytes: `u64 offset, u32 reserved, u32 generation`).
pub fn parse_ctr_ex_table(table_bytes: &[u8]) -> CoreResult<(Vec<CtrExEntry>, u64)> {
    parse_bucket_tree(table_bytes, 0x10, |e| CtrExEntry {
        offset: u64::from_le_bytes(e[0..8].try_into().unwrap()),
        generation: u32::from_le_bytes(e[12..16].try_into().unwrap()),
    })
}

/// Parse a BKTR IndirectStorage relocation table (entries are 0x14 bytes: `u64 virt, u64 phys, u32 storage_idx`).
pub fn parse_indirect_table(table_bytes: &[u8]) -> CoreResult<(Vec<IndirectEntry>, u64)> {
    parse_bucket_tree(table_bytes, 0x14, |e| IndirectEntry {
        virtual_offset: u64::from_le_bytes(e[0..8].try_into().unwrap()),
        physical_offset: u64::from_le_bytes(e[8..16].try_into().unwrap()),
        storage_index: u32::from_le_bytes(e[16..20].try_into().unwrap()),
    })
}

/// Random-access AES-CTR-EX decrypted storage for Switch update patch NCAs.
pub struct AesCtrExStorage {
    inner: Arc<dyn ReadStorage>,
    key: [u8; 16],
    section_ctr_base: [u8; 8],
    nca_base_offset: u64,
    entries: Vec<CtrExEntry>,
    end_offset: u64,
}

impl AesCtrExStorage {
    pub fn new(
        inner: Arc<dyn ReadStorage>,
        key: [u8; 16],
        section_ctr_base: [u8; 8],
        nca_base_offset: u64,
        entries: Vec<CtrExEntry>,
        end_offset: u64,
    ) -> Self {
        Self {
            inner,
            key,
            section_ctr_base,
            nca_base_offset,
            entries,
            end_offset,
        }
    }
}

impl ReadStorage for AesCtrExStorage {
    fn len(&self) -> u64 {
        self.end_offset.min(self.inner.len())
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let max_len = self.len().saturating_sub(offset).min(buf.len() as u64) as usize;
        if max_len == 0 {
            return Ok(0);
        }
        let mut pos = 0usize;
        while pos < max_len {
            let cur_off = offset + pos as u64;
            let idx = self
                .entries
                .partition_point(|e| e.offset <= cur_off)
                .saturating_sub(1);
            let entry = self.entries.get(idx).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "BKTR CTR-EX entry missing")
            })?;
            let next_off = self
                .entries
                .get(idx + 1)
                .map_or(self.end_offset, |e| e.offset);
            let chunk_len = ((next_off.saturating_sub(cur_off)) as usize).min(max_len - pos);
            if chunk_len == 0 {
                break;
            }
            self.inner
                .read_exact_at(cur_off, &mut buf[pos..pos + chunk_len])?;

            // Build per-subsection counter: upper 4 bytes from section_ctr_base[0..4],
            // lower 4 bytes = big-endian generation (matches Switch AES-CTR-EX counter layout).
            let mut ctr_base = self.section_ctr_base;
            ctr_base[4..8].copy_from_slice(&entry.generation.to_be_bytes());
            aes_ctr_xor(
                &self.key,
                &ctr_base,
                &mut buf[pos..pos + chunk_len],
                self.nca_base_offset + cur_off,
            );
            pos += chunk_len;
        }
        Ok(pos)
    }
}

/// IndirectStorage combining a Base NCA Data storage (index 0) and a Patch NCA storage (index 1).
pub struct IndirectStorage {
    base: Arc<dyn ReadStorage>,
    patch: Arc<dyn ReadStorage>,
    entries: Vec<IndirectEntry>,
    end_offset: u64,
}

impl IndirectStorage {
    pub fn new(
        base: Arc<dyn ReadStorage>,
        patch: Arc<dyn ReadStorage>,
        entries: Vec<IndirectEntry>,
        end_offset: u64,
    ) -> Self {
        Self {
            base,
            patch,
            entries,
            end_offset,
        }
    }
}

impl ReadStorage for IndirectStorage {
    fn len(&self) -> u64 {
        self.end_offset
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let max_len = self.end_offset.saturating_sub(offset).min(buf.len() as u64) as usize;
        if max_len == 0 {
            return Ok(0);
        }
        let mut pos = 0usize;
        while pos < max_len {
            let cur_off = offset + pos as u64;
            let idx = self
                .entries
                .partition_point(|e| e.virtual_offset <= cur_off)
                .saturating_sub(1);
            let entry = self.entries.get(idx).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "BKTR indirect entry missing")
            })?;
            let next_off = self
                .entries
                .get(idx + 1)
                .map_or(self.end_offset, |e| e.virtual_offset);
            let chunk_len = ((next_off.saturating_sub(cur_off)) as usize).min(max_len - pos);
            if chunk_len == 0 {
                break;
            }
            let phys_off = entry.physical_offset + (cur_off - entry.virtual_offset);
            let target = match entry.storage_index {
                0 => &self.base,
                1 => &self.patch,
                other => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("Invalid BKTR storage index {other}"),
                    ));
                }
            };
            target.read_exact_at(phys_off, &mut buf[pos..pos + chunk_len])?;
            pos += chunk_len;
        }
        Ok(pos)
    }
}
