use std::fs::{self, File};
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;

use crate::core::{
    CoreError, CoreResult, PathFilter, ReadStorage, SubStorage, TaskReporter, safe_join,
};
use crate::lang::Language;

/// Single file entry inside a PFS0 archive (NSP / NSZ / ExeFS / Meta section).
#[derive(Debug, Clone)]
pub struct Pfs0Entry {
    pub name: String,
    pub offset: u64,
    pub size: u64,
}

/// Reader for Partition File System (PFS0) containers.
pub struct Pfs0Reader {
    storage: Arc<dyn ReadStorage>,
    data_offset: u64,
    entries: Vec<Pfs0Entry>,
}

impl Pfs0Reader {
    pub fn open(storage: Arc<dyn ReadStorage>) -> CoreResult<Self> {
        let mut head = [0u8; 16];
        storage.read_exact_at(0, &mut head)?;
        if &head[0..4] != b"PFS0" {
            return Err(CoreError::Message("Invalid PFS0 header".into()));
        }
        let file_count = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let str_table_size = u32::from_le_bytes([head[8], head[9], head[10], head[11]]) as usize;

        let table_size = file_count
            .checked_mul(0x18)
            .ok_or_else(|| CoreError::Message("PFS0 entry table overflow".into()))?;
        let data_offset = 0x10u64 + table_size as u64 + str_table_size as u64;
        if data_offset > storage.len() {
            return Err(CoreError::Message("Truncated PFS0 header".into()));
        }

        let mut table_bytes = vec![0u8; table_size];
        storage.read_exact_at(0x10, &mut table_bytes)?;

        let mut str_table = vec![0u8; str_table_size];
        storage.read_exact_at(0x10 + table_size as u64, &mut str_table)?;

        let mut entries = Vec::with_capacity(file_count);
        for i in 0..file_count {
            let row = &table_bytes[i * 0x18..(i + 1) * 0x18];
            let offset = u64::from_le_bytes(row[0..8].try_into().unwrap());
            let size = u64::from_le_bytes(row[8..16].try_into().unwrap());
            let name_off = u32::from_le_bytes(row[16..20].try_into().unwrap()) as usize;
            if name_off >= str_table.len() {
                return Err(CoreError::Message("Invalid PFS0 string offset".into()));
            }
            let end = str_table[name_off..]
                .iter()
                .position(|&b| b == 0)
                .map_or(str_table.len(), |p| name_off + p);
            let name = String::from_utf8_lossy(&str_table[name_off..end]).into_owned();
            entries.push(Pfs0Entry { name, offset, size });
        }

        Ok(Self {
            storage,
            data_offset,
            entries,
        })
    }

    pub fn entries(&self) -> &[Pfs0Entry] {
        &self.entries
    }

    pub fn open_entry(&self, entry: &Pfs0Entry) -> Arc<dyn ReadStorage> {
        Arc::new(SubStorage::new(
            Arc::clone(&self.storage),
            self.data_offset + entry.offset,
            entry.size,
        ))
    }

    pub fn read_entry_bytes(&self, entry: &Pfs0Entry) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; entry.size as usize];
        self.storage
            .read_exact_at(self.data_offset + entry.offset, &mut buf)?;
        Ok(buf)
    }

    /// Extract all files in this PFS0 (e.g., ExeFS) into `out_dir`.
    pub fn extract_all(
        &self,
        out_dir: &Path,
        lang: Language,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<usize> {
        self.extract_filtered(out_dir, &PathFilter::all(), lang, reporter)
    }

    /// Extract files matching `filter` from this PFS0 into `out_dir`. Returns extracted file count.
    pub fn extract_filtered(
        &self,
        out_dir: &Path,
        filter: &PathFilter,
        lang: Language,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<usize> {
        let selected: Vec<&Pfs0Entry> = self
            .entries
            .iter()
            .filter(|e| filter.matches(&e.name))
            .collect();
        if selected.is_empty() {
            return Ok(0);
        }
        fs::create_dir_all(out_dir)?;
        let total: u64 = selected.iter().map(|e| e.size).sum();
        reporter.set_total(total.max(1));
        let mut done = 0u64;
        let mut buf = vec![0u8; 4 << 20];

        for entry in &selected {
            let dst_path = safe_join(out_dir, &entry.name, lang)?;
            if let Some(parent) = dst_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = BufWriter::with_capacity(1 << 20, File::create(&dst_path)?);
            let mut remaining = entry.size;
            let mut pos = self.data_offset + entry.offset;
            while remaining > 0 {
                let to_read = (remaining as usize).min(buf.len());
                self.storage.read_exact_at(pos, &mut buf[..to_read])?;
                out.write_all(&buf[..to_read])?;
                pos += to_read as u64;
                remaining -= to_read as u64;
                done += to_read as u64;
                reporter.report(done);
            }
            out.flush()?;
        }
        Ok(selected.len())
    }
}

/// Streaming PFS0 writer (NSP / NSZ). Reserves a fixed header at the start and fills it on `finish()`.
pub struct Pfs0Writer {
    file: File,
    files: Vec<(String, u64, u64)>,
    data_start: Option<u64>,
    lang: Language,
}

impl Pfs0Writer {
    const RESERVED_HEADER: usize = 0x8000;

    pub fn create(path: &Path, lang: Language) -> io::Result<Self> {
        let file = File::options()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(path)?;
        Ok(Self {
            file,
            files: Vec::new(),
            data_start: None,
            lang,
        })
    }

    pub fn add_file<F>(&mut self, name: impl Into<String>, write_fn: F) -> CoreResult<usize>
    where
        F: FnOnce(&mut File) -> CoreResult<()>,
    {
        let data_start = match self.data_start {
            Some(s) => s,
            None => {
                let s = Self::RESERVED_HEADER as u64;
                self.file.seek(SeekFrom::Start(s))?;
                self.data_start = Some(s);
                s
            }
        };
        let start = self.file.stream_position()?;
        write_fn(&mut self.file)?;
        let end = self.file.stream_position()?;
        self.files
            .push((name.into(), start - data_start, end - start));
        Ok(self.files.len() - 1)
    }

    pub fn rename(&mut self, index: usize, new_name: String) {
        if let Some(entry) = self.files.get_mut(index) {
            entry.0 = new_name;
        }
    }

    pub fn finish(mut self) -> CoreResult<()> {
        let mut strings = Vec::new();
        let mut name_offsets = Vec::with_capacity(self.files.len());
        for (name, _, _) in &self.files {
            name_offsets.push(strings.len() as u32);
            strings.extend_from_slice(name.as_bytes());
            strings.push(0);
        }

        let base_size = 0x10 + 0x18 * self.files.len();
        if base_size + strings.len() > Self::RESERVED_HEADER {
            return Err(CoreError::Message(self.lang.t("tooManyFiles").into()));
        }
        let string_table_size = Self::RESERVED_HEADER - base_size;
        strings.resize(string_table_size, 0);

        let mut header = Vec::with_capacity(Self::RESERVED_HEADER);
        header.extend_from_slice(b"PFS0");
        header.extend_from_slice(&(self.files.len() as u32).to_le_bytes());
        header.extend_from_slice(&(string_table_size as u32).to_le_bytes());
        header.extend_from_slice(&0u32.to_le_bytes());
        for (i, (_, offset, size)) in self.files.iter().enumerate() {
            header.extend_from_slice(&offset.to_le_bytes());
            header.extend_from_slice(&size.to_le_bytes());
            header.extend_from_slice(&name_offsets[i].to_le_bytes());
            header.extend_from_slice(&0u32.to_le_bytes());
        }
        header.extend_from_slice(&strings);

        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header)?;
        self.file.flush()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::FileStorage;

    #[test]
    fn pfs0_write_rename_and_read_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let nsp = tmp.path().join("test.nsp");
        let mut writer = Pfs0Writer::create(&nsp, Language::En).unwrap();
        let idx = writer
            .add_file("orig.nca", |f| {
                f.write_all(b"hello world")?;
                Ok(())
            })
            .unwrap();
        writer.rename(idx, "renamed.nca".into());
        writer
            .add_file("meta.tik", |f| {
                f.write_all(&[1, 2, 3, 4])?;
                Ok(())
            })
            .unwrap();
        writer.finish().unwrap();

        let storage: Arc<dyn ReadStorage> = Arc::new(FileStorage::open(&nsp).unwrap());
        let reader = Pfs0Reader::open(storage).unwrap();
        assert_eq!(reader.entries().len(), 2);
        assert_eq!(reader.entries()[0].name, "renamed.nca");
        assert_eq!(
            reader.read_entry_bytes(&reader.entries()[0]).unwrap(),
            b"hello world"
        );
        assert_eq!(
            reader.read_entry_bytes(&reader.entries()[1]).unwrap(),
            vec![1, 2, 3, 4]
        );
    }
}
