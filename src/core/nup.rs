use std::collections::{HashMap, VecDeque};
use std::fs::{self, File};
use std::io::{self, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use rayon::prelude::*;
use sha2::{Digest, Sha256};

use crate::core::{CoreError, CoreResult, TaskReporter};
use crate::lang::Language;

pub const NUP_NONE: u32 = 0xFFFF_FFFF;
pub const NUP_HEADER_SIZE: usize = 0x80;
pub const NUP_TOC_HEADER_SIZE: usize = 0x30;
pub const NUP_PACKAGE_SIZE: usize = 0x40;
pub const NUP_DIR_SIZE: usize = 0x18;
pub const NUP_FILE_SIZE: usize = 0x50;

pub const KIND_BASE: u8 = 0;
pub const KIND_UPDATE: u8 = 1;
pub const KIND_ADDON: u8 = 2;

pub const CODEC_RAW: u8 = 0;
pub const CODEC_ZSTD: u8 = 1;

const SMALL_FILE_LIMIT: u64 = 16 << 20;
const BATCH_LIMIT: u64 = 256 << 20;

const RAW_EXTENSIONS: &[&str] = &[
    "zs", "zst", "webm", "mp4", "bwav", "bfstm", "bfwav", "png", "jpg", "jpeg", "ogg", "opus",
];

pub const fn align16(v: u64) -> u64 {
    (v + 15) & !15
}

pub fn is_nup(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("nup"))
}

#[derive(Debug, Clone)]
pub struct NupTitle {
    pub index: usize,
    pub id: u64,
    pub root: u32,
    pub exefs: u32,
    pub romfs: u32,
    pub version: u32,
    pub kind: u8,
}

#[derive(Debug, Clone)]
pub struct NupFileRec {
    pub name_off: u32,
    pub name_len: u32,
    pub size: u64,
    pub offset: u64,
    pub stored_size: u64,
    pub sha256: [u8; 32],
    pub codec: u8,
}

#[derive(Debug, Clone, Copy)]
struct NupDirRec {
    name_off: u32,
    name_len: u32,
    first: u32,
    count: u32,
}

/// Reader for Switch 2 `.nup` decrypted packages (matching Lichii / Eglantine layout).
pub struct NupPackage {
    file: File,
    pool: Vec<u8>,
    dirs: Vec<NupDirRec>,
    files: Vec<NupFileRec>,
    kids: Vec<u32>,
    pub titles: Vec<NupTitle>,
}

impl NupPackage {
    pub fn open(path: &Path, lang: Language) -> CoreResult<Self> {
        let mut file = File::open(path)?;
        let file_len = file.metadata()?.len();
        let mut head = [0u8; NUP_HEADER_SIZE];
        file.read_exact(&mut head)
            .map_err(|_| CoreError::Message(lang.t("badNup").into()))?;

        if &head[0..4] != b"NUP\x01" {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }
        let toc_offset = u64::from_le_bytes(head[0x08..0x10].try_into().unwrap());
        let toc_size = u64::from_le_bytes(head[0x10..0x18].try_into().unwrap());
        if toc_offset < NUP_HEADER_SIZE as u64
            || toc_size < NUP_TOC_HEADER_SIZE as u64
            || toc_offset.saturating_add(toc_size) > file_len
            || toc_size > i32::MAX as u64
        {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }

        let mut toc = vec![0u8; toc_size as usize];
        file.seek(SeekFrom::Start(toc_offset))?;
        file.read_exact(&mut toc)?;

        let toc_hash = Sha256::digest(&toc);
        if toc_hash.as_slice() != &head[0x18..0x38] || &toc[0..4] != b"TOC\x01" {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }

        let np = u32::from_le_bytes(toc[4..8].try_into().unwrap()) as usize;
        let nd = u64::from_le_bytes(toc[8..16].try_into().unwrap()) as usize;
        let nf = u64::from_le_bytes(toc[16..24].try_into().unwrap()) as usize;
        let pool_off = u64::from_le_bytes(toc[24..32].try_into().unwrap()) as usize;
        let pool_size = u64::from_le_bytes(toc[32..40].try_into().unwrap()) as usize;

        let pkgs_at = NUP_TOC_HEADER_SIZE;
        let dirs_at = pkgs_at + NUP_PACKAGE_SIZE * np;
        let files_at = dirs_at + NUP_DIR_SIZE * nd;
        let kids_at = files_at + NUP_FILE_SIZE * nf;
        if np == 0 || kids_at > pool_off || pool_off.saturating_add(pool_size) > toc.len() {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }

        let mut titles = Vec::with_capacity(np);
        for i in 0..np {
            let p = &toc[pkgs_at + i * NUP_PACKAGE_SIZE..];
            titles.push(NupTitle {
                index: i,
                id: u64::from_le_bytes(p[0..8].try_into().unwrap()),
                root: u32::from_le_bytes(p[8..12].try_into().unwrap()),
                exefs: u32::from_le_bytes(p[12..16].try_into().unwrap()),
                romfs: u32::from_le_bytes(p[16..20].try_into().unwrap()),
                version: u32::from_le_bytes(p[20..24].try_into().unwrap()),
                kind: p[24],
            });
        }

        let mut dirs = Vec::with_capacity(nd);
        for i in 0..nd {
            let d = &toc[dirs_at + i * NUP_DIR_SIZE..];
            dirs.push(NupDirRec {
                name_off: u32::from_le_bytes(d[0..4].try_into().unwrap()),
                name_len: u32::from_le_bytes(d[4..8].try_into().unwrap()),
                first: u32::from_le_bytes(d[8..12].try_into().unwrap()),
                count: u32::from_le_bytes(d[12..16].try_into().unwrap()),
            });
        }

        let mut files = Vec::with_capacity(nf);
        for i in 0..nf {
            let r = &toc[files_at + i * NUP_FILE_SIZE..];
            let mut sha = [0u8; 32];
            sha.copy_from_slice(&r[32..64]);
            files.push(NupFileRec {
                name_off: u32::from_le_bytes(r[0..4].try_into().unwrap()),
                name_len: u32::from_le_bytes(r[4..8].try_into().unwrap()),
                size: u64::from_le_bytes(r[8..16].try_into().unwrap()),
                offset: u64::from_le_bytes(r[16..24].try_into().unwrap()),
                stored_size: u64::from_le_bytes(r[24..32].try_into().unwrap()),
                sha256: sha,
                codec: r[64],
            });
        }

        let nk = (pool_off - kids_at) / 4;
        let mut kids = Vec::with_capacity(nk);
        for i in 0..nk {
            let off = kids_at + i * 4;
            kids.push(u32::from_le_bytes(toc[off..off + 4].try_into().unwrap()));
        }

        let pool = toc[pool_off..pool_off + pool_size].to_vec();
        Ok(Self {
            file,
            pool,
            dirs,
            files,
            kids,
            titles,
        })
    }

    fn name(&self, off: u32, len: u32, lang: Language) -> CoreResult<&str> {
        let start = off as usize;
        let end = start.saturating_add(len as usize);
        let bytes = self
            .pool
            .get(start..end)
            .ok_or_else(|| CoreError::Message(lang.t("badNup").into()))?;
        std::str::from_utf8(bytes).map_err(|_| CoreError::Message(lang.t("badNup").into()))
    }

    pub fn walk(&self, dir: u32, lang: Language) -> CoreResult<Vec<(String, NupFileRec)>> {
        let mut out = Vec::new();
        self.walk_rec(dir, "", 0, lang, &mut out)?;
        Ok(out)
    }

    fn walk_rec(
        &self,
        dir: u32,
        prefix: &str,
        depth: usize,
        lang: Language,
        out: &mut Vec<(String, NupFileRec)>,
    ) -> CoreResult<()> {
        if dir == NUP_NONE {
            return Ok(());
        }
        let nd = self.dirs.len();
        if dir as usize >= nd || depth > 128 {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }
        let d = self.dirs[dir as usize];
        let first = d.first as usize;
        let end = first.saturating_add(d.count as usize);
        if end > self.kids.len() {
            return Err(CoreError::Message(lang.t("badNup").into()));
        }
        for &node in &self.kids[first..end] {
            let node_idx = node as usize;
            if node_idx < nd {
                let sub = self.dirs[node_idx];
                let sub_name = self.name(sub.name_off, sub.name_len, lang)?;
                let next_prefix = format!("{prefix}{sub_name}/");
                self.walk_rec(node, &next_prefix, depth + 1, lang, out)?;
            } else if node_idx - nd < self.files.len() {
                let rec = &self.files[node_idx - nd];
                let fname = self.name(rec.name_off, rec.name_len, lang)?;
                out.push((format!("{prefix}{fname}"), rec.clone()));
            } else {
                return Err(CoreError::Message(lang.t("badNup").into()));
            }
        }
        Ok(())
    }

    pub fn extract_file<W: Write>(
        &mut self,
        rec: &NupFileRec,
        name: &str,
        dst: &mut W,
        lang: Language,
        mut on_progress: impl FnMut(u64),
    ) -> CoreResult<()> {
        if rec.size == 0 {
            return Ok(());
        }
        self.file.seek(SeekFrom::Start(rec.offset))?;
        let mut buf = vec![0u8; 1 << 20];

        if rec.codec == CODEC_ZSTD {
            let bounded = (&mut self.file).take(rec.stored_size);
            let mut dec = zstd::stream::read::Decoder::new(bounded)?;
            let mut got = 0u64;
            while got < rec.size {
                let want = ((rec.size - got) as usize).min(buf.len());
                let n = dec.read(&mut buf[..want])?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n])?;
                got += n as u64;
                on_progress(n as u64);
            }
            if got != rec.size {
                return Err(CoreError::Message(lang.fmt(
                    "nupBadFrame",
                    &[name, &got.to_string(), &rec.size.to_string()],
                )));
            }
            return Ok(());
        }

        let mut remaining = rec.size;
        while remaining > 0 {
            let want = (remaining as usize).min(buf.len());
            let n = self.file.read(&mut buf[..want])?;
            if n == 0 {
                return Err(CoreError::Io(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    name.to_owned(),
                )));
            }
            dst.write_all(&buf[..n])?;
            remaining -= n as u64;
            on_progress(n as u64);
        }
        Ok(())
    }
}

/// Source directory descriptor for one title inside a NUP archive.
#[derive(Debug, Clone)]
pub struct PackageSource {
    pub title_id: u64,
    pub version: u32,
    pub kind: u8,
    pub flags: u8,
    pub exefs_dir: Option<PathBuf>,
    pub romfs_dir: Option<PathBuf>,
}

/// Read the 64-bit Program ID from the `ACI0` section of a Switch `main.npdm`.
pub fn read_program_id(npdm_path: &Path, lang: Language) -> CoreResult<u64> {
    let bytes = fs::read(npdm_path)?;
    let path_str = npdm_path.to_string_lossy();
    if bytes.len() < 0x80 || &bytes[0..4] != b"META" {
        return Err(CoreError::Message(lang.fmt("badNpdm", &[&path_str])));
    }
    let aci = u32::from_le_bytes(bytes[0x70..0x74].try_into().unwrap()) as usize;
    if aci + 0x18 > bytes.len() || &bytes[aci..aci + 4] != b"ACI0" {
        return Err(CoreError::Message(lang.fmt("badNpdm", &[&path_str])));
    }
    Ok(u64::from_le_bytes(
        bytes[aci + 0x10..aci + 0x18].try_into().unwrap(),
    ))
}

/// Detect base, updates, and DLC folders under an extracted Switch 2 game directory.
pub fn detect_nup_sources(folder: &Path, lang: Language) -> CoreResult<Vec<PackageSource>> {
    let mut list = Vec::new();

    let from_dir = |dir: &Path, version: u32, kind: u8| -> Option<PackageSource> {
        let exe = dir.join("exefs");
        let rom = dir.join("romfs");
        let has_exe = exe.is_dir();
        let has_rom = rom.is_dir();
        if !has_exe && !has_rom {
            return None;
        }
        Some(PackageSource {
            title_id: 0,
            version,
            kind,
            flags: 0,
            exefs_dir: has_exe.then_some(exe),
            romfs_dir: has_rom.then_some(rom),
        })
    };

    if let Some(base) = from_dir(&folder.join("base"), 0, KIND_BASE) {
        list.push(base);
    }

    let upd_dir = folder.join("updates");
    if upd_dir.is_dir() {
        for entry in fs::read_dir(&upd_dir)?.flatten() {
            if !entry.path().is_dir() {
                continue;
            }
            if let Some(v) = entry
                .file_name()
                .to_str()
                .and_then(|s| s.parse::<u32>().ok())
                && let Some(pkg) = from_dir(&entry.path(), v, KIND_UPDATE)
            {
                list.push(pkg);
            }
        }
    }

    if list.is_empty()
        && let Some(single) = from_dir(folder, 0, KIND_BASE)
    {
        list.push(single);
    }

    let folder_str = folder.to_string_lossy();
    if list.is_empty() {
        return Err(CoreError::Message(lang.fmt("nupNoGame", &[&folder_str])));
    }

    let npdm = list
        .iter()
        .filter_map(|p| p.exefs_dir.as_ref().map(|d| d.join("main.npdm")))
        .find(|p| p.is_file())
        .ok_or_else(|| CoreError::Message(lang.fmt("nupNoNpdm", &[&folder_str])))?;

    let title_id = read_program_id(&npdm, lang)?;
    for p in &mut list {
        p.title_id = title_id;
    }

    if !list.iter().any(|p| p.kind == KIND_BASE) {
        for p in &mut list {
            p.flags = 0x01;
        }
    }

    let dlc_dir = folder.join("dlc");
    if dlc_dir.is_dir() {
        for id_entry in fs::read_dir(&dlc_dir)?.flatten() {
            if !id_entry.path().is_dir() {
                continue;
            }
            let Some(dlc_id) = id_entry
                .file_name()
                .to_str()
                .and_then(|s| u64::from_str_radix(s, 16).ok())
            else {
                continue;
            };
            for ver_entry in fs::read_dir(id_entry.path())?.flatten() {
                if !ver_entry.path().is_dir() {
                    continue;
                }
                if let Some(v) = ver_entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u32>().ok())
                    && let Some(mut pkg) = from_dir(&ver_entry.path(), v, KIND_ADDON)
                {
                    pkg.title_id = dlc_id;
                    list.push(pkg);
                }
            }
        }
    }

    list.sort_by_key(|p| (p.kind, p.version));
    Ok(list)
}

#[derive(Debug)]
struct DirNode {
    name: String,
    subdirs: Vec<DirNode>,
    files: Vec<FileNode>,
}

#[derive(Debug)]
struct FileNode {
    name: String,
    source_path: PathBuf,
    size: u64,
}

#[derive(Debug)]
struct FlatFile {
    name: String,
    source_path: PathBuf,
    size: u64,
    offset: u64,
    stored_size: u64,
    sha256: [u8; 32],
    codec: u8,
}

#[derive(Debug)]
struct FlatDir {
    name: String,
    first_child: u32,
    child_count: u32,
}

struct PreparedFile {
    bytes: Vec<u8>,
    sha256: [u8; 32],
    codec: u8,
}

/// Parallel `.nup` writer supporting optional zstd compression.
pub struct NupWriter {
    pub level: i32,
    pub compress: bool,
    pub lang: Language,
}

impl NupWriter {
    pub fn new(lang: Language) -> Self {
        Self {
            level: 3,
            compress: true,
            lang,
        }
    }

    pub fn write(
        &self,
        packages: &[PackageSource],
        output_path: &Path,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<()> {
        let mut root_trees = Vec::with_capacity(packages.len());
        for p in packages {
            let mut root = DirNode {
                name: String::new(),
                subdirs: Vec::new(),
                files: Vec::new(),
            };
            if let Some(exe) = &p.exefs_dir {
                root.subdirs.push(scan_dir(exe, "exefs")?);
            }
            if let Some(rom) = &p.romfs_dir {
                root.subdirs.push(scan_dir(rom, "romfs")?);
            }
            root_trees.push(root);
        }

        // Flatten tree in breadth-first order so children of each dir are contiguous in `kids`.
        let mut flat_dirs: Vec<FlatDir> = Vec::new();
        let mut flat_files: Vec<FlatFile> = Vec::new();
        let mut kids: Vec<u32> = Vec::new();

        // Assign indices via BFS using pointers into `root_trees`
        let mut pkg_root_indices = Vec::with_capacity(packages.len());
        let mut pkg_exe_indices = vec![NUP_NONE; packages.len()];
        let mut pkg_rom_indices = vec![NUP_NONE; packages.len()];

        let mut queue: VecDeque<(&DirNode, usize, Option<usize>)> = VecDeque::new();
        for (pkg_idx, root) in root_trees.iter().enumerate() {
            let idx = flat_dirs.len();
            flat_dirs.push(FlatDir {
                name: root.name.clone(),
                first_child: 0,
                child_count: 0,
            });
            pkg_root_indices.push(idx as u32);
            queue.push_back((root, idx, Some(pkg_idx)));
        }

        let mut dir_child_dirs: Vec<Vec<u32>> = Vec::new();
        let mut dir_child_files: Vec<Vec<u32>> = Vec::new();

        while let Some((node, dir_idx, root_pkg)) = queue.pop_front() {
            if dir_child_dirs.len() <= dir_idx {
                dir_child_dirs.resize(dir_idx + 1, Vec::new());
                dir_child_files.resize(dir_idx + 1, Vec::new());
            }
            let mut sub_refs: Vec<&DirNode> = node.subdirs.iter().collect();
            sub_refs.sort_by(|a, b| a.name.cmp(&b.name));
            for sub in sub_refs {
                let sub_idx = flat_dirs.len();
                flat_dirs.push(FlatDir {
                    name: sub.name.clone(),
                    first_child: 0,
                    child_count: 0,
                });
                if let Some(pidx) = root_pkg {
                    if sub.name == "exefs" {
                        pkg_exe_indices[pidx] = sub_idx as u32;
                    } else if sub.name == "romfs" {
                        pkg_rom_indices[pidx] = sub_idx as u32;
                    }
                }
                dir_child_dirs[dir_idx].push(sub_idx as u32);
                queue.push_back((sub, sub_idx, None));
            }

            let mut file_refs: Vec<&FileNode> = node.files.iter().collect();
            file_refs.sort_by(|a, b| a.name.cmp(&b.name));
            for f in file_refs {
                let f_idx = flat_files.len() as u32;
                flat_files.push(FlatFile {
                    name: f.name.clone(),
                    source_path: f.source_path.clone(),
                    size: f.size,
                    offset: 0,
                    stored_size: 0,
                    sha256: [0u8; 32],
                    codec: CODEC_RAW,
                });
                dir_child_files[dir_idx].push(f_idx);
            }
        }

        let nd = flat_dirs.len() as u32;
        for dir_idx in 0..flat_dirs.len() {
            let first = kids.len() as u32;
            for &sub in &dir_child_dirs[dir_idx] {
                kids.push(sub);
            }
            for &f in &dir_child_files[dir_idx] {
                kids.push(nd + f);
            }
            flat_dirs[dir_idx].first_child = first;
            flat_dirs[dir_idx].child_count = kids.len() as u32 - first;
        }

        // String pool
        let mut pool = Vec::new();
        let mut name_map: HashMap<String, (u32, u32)> = HashMap::new();
        let mut intern = |s: &str| -> (u32, u32) {
            if let Some(&v) = name_map.get(s) {
                return v;
            }
            let off = pool.len() as u32;
            let bytes = s.as_bytes();
            pool.extend_from_slice(bytes);
            let val = (off, bytes.len() as u32);
            name_map.insert(s.to_owned(), val);
            val
        };
        for d in &flat_dirs {
            intern(&d.name);
        }
        for f in &flat_files {
            intern(&f.name);
        }

        let pool_off = NUP_TOC_HEADER_SIZE as u64
            + (NUP_PACKAGE_SIZE * packages.len()) as u64
            + (NUP_DIR_SIZE * flat_dirs.len()) as u64
            + (NUP_FILE_SIZE * flat_files.len()) as u64
            + (4 * kids.len()) as u64;
        let toc_size = align16(pool_off + pool.len() as u64);
        let toc_offset = NUP_HEADER_SIZE as u64;
        let blob_offset = align16(toc_offset + toc_size);
        if toc_size > i32::MAX as u64 {
            return Err(CoreError::Message(self.lang.t("tooManyFiles").into()));
        }

        let total_bytes: u64 = flat_files.iter().map(|f| f.size).sum();
        reporter.log(&self.lang.fmt(
            "logNupPacking",
            &[
                &packages.len().to_string(),
                &flat_files.len().to_string(),
                &(total_bytes / (1024 * 1024)).to_string(),
            ],
        ));
        reporter.set_total(total_bytes.max(1));

        let mut output = File::options()
            .create(true)
            .truncate(true)
            .read(true)
            .write(true)
            .open(output_path)?;
        output.set_len(blob_offset)?;
        output.seek(SeekFrom::Start(blob_offset))?;

        let mut done = 0u64;
        let mut batch_indices: Vec<usize> = Vec::new();
        let mut batch_bytes = 0u64;
        let mut large_buf = vec![0u8; 4 << 20];

        let flush_batch = |batch: &mut Vec<usize>,
                           batch_bytes: &mut u64,
                           flat_files: &mut [FlatFile],
                           output: &mut File,
                           done: &mut u64|
         -> CoreResult<()> {
            if batch.is_empty() {
                return Ok(());
            }
            let prepared: CoreResult<Vec<PreparedFile>> = batch
                .par_iter()
                .map(|&idx| {
                    let f = &flat_files[idx];
                    self.prepare_small_file(f)
                })
                .collect();
            let payloads = prepared?;
            for (i, item) in payloads.into_iter().enumerate() {
                let idx = batch[i];
                let pos = align16(output.stream_position()?);
                output.seek(SeekFrom::Start(pos))?;
                output.write_all(&item.bytes)?;
                flat_files[idx].offset = pos;
                flat_files[idx].stored_size = item.bytes.len() as u64;
                flat_files[idx].sha256 = item.sha256;
                flat_files[idx].codec = item.codec;
                *done += flat_files[idx].size;
            }
            reporter.report(*done);
            batch.clear();
            *batch_bytes = 0;
            Ok(())
        };

        for idx in 0..flat_files.len() {
            let fsize = flat_files[idx].size;
            if fsize == 0 {
                flat_files[idx].offset = 0;
                flat_files[idx].stored_size = 0;
                flat_files[idx].codec = CODEC_RAW;
                flat_files[idx].sha256 = Sha256::digest([]).into();
                continue;
            }
            if fsize <= SMALL_FILE_LIMIT {
                batch_indices.push(idx);
                batch_bytes += fsize;
                if batch_bytes >= BATCH_LIMIT || batch_indices.len() >= 4096 {
                    flush_batch(
                        &mut batch_indices,
                        &mut batch_bytes,
                        &mut flat_files,
                        &mut output,
                        &mut done,
                    )?;
                }
                continue;
            }
            flush_batch(
                &mut batch_indices,
                &mut batch_bytes,
                &mut flat_files,
                &mut output,
                &mut done,
            )?;
            let pos = align16(output.stream_position()?);
            output.seek(SeekFrom::Start(pos))?;
            flat_files[idx].offset = pos;
            let wants_zstd = self.wants_compression(&flat_files[idx])
                && sample_compresses(&flat_files[idx].source_path, fsize, &mut large_buf)?;
            flat_files[idx].codec = if wants_zstd { CODEC_ZSTD } else { CODEC_RAW };
            self.write_large_file(
                &mut flat_files[idx],
                &mut output,
                &mut large_buf,
                &mut done,
                reporter,
            )?;
        }
        flush_batch(
            &mut batch_indices,
            &mut batch_bytes,
            &mut flat_files,
            &mut output,
            &mut done,
        )?;

        // Metadata TLVs (NPDM = type 1)
        let mut meta = vec![(0u64, 0u32); packages.len()];
        for (i, p) in packages.iter().enumerate() {
            let Some(exe) = &p.exefs_dir else {
                continue;
            };
            let npdm_path = exe.join("main.npdm");
            if !npdm_path.is_file() {
                continue;
            }
            let data = fs::read(&npdm_path)?;
            let pos = align16(output.stream_position()?);
            output.seek(SeekFrom::Start(pos))?;
            meta[i] = (pos, (8 + data.len()) as u32);
            let mut tlv = [0u8; 8];
            tlv[0..2].copy_from_slice(&1u16.to_le_bytes());
            tlv[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
            output.write_all(&tlv)?;
            output.write_all(&data)?;
        }
        let file_size = output.stream_position()?;

        // Build TOC
        let mut toc = vec![0u8; toc_size as usize];
        toc[0..4].copy_from_slice(b"TOC\x01");
        toc[4..8].copy_from_slice(&(packages.len() as u32).to_le_bytes());
        toc[8..16].copy_from_slice(&(flat_dirs.len() as u64).to_le_bytes());
        toc[16..24].copy_from_slice(&(flat_files.len() as u64).to_le_bytes());
        toc[24..32].copy_from_slice(&pool_off.to_le_bytes());
        toc[32..40].copy_from_slice(&(pool.len() as u64).to_le_bytes());

        let mut at = NUP_TOC_HEADER_SIZE;
        for (i, p) in packages.iter().enumerate() {
            let r = &mut toc[at..at + NUP_PACKAGE_SIZE];
            r[0..8].copy_from_slice(&p.title_id.to_le_bytes());
            r[8..12].copy_from_slice(&pkg_root_indices[i].to_le_bytes());
            r[12..16].copy_from_slice(&pkg_exe_indices[i].to_le_bytes());
            r[16..20].copy_from_slice(&pkg_rom_indices[i].to_le_bytes());
            r[20..24].copy_from_slice(&p.version.to_le_bytes());
            r[24] = p.kind;
            r[25] = p.flags;
            r[32..40].copy_from_slice(&meta[i].0.to_le_bytes());
            r[40..44].copy_from_slice(&meta[i].1.to_le_bytes());
            at += NUP_PACKAGE_SIZE;
        }
        for d in &flat_dirs {
            let (no, nl) = name_map[&d.name];
            let r = &mut toc[at..at + NUP_DIR_SIZE];
            r[0..4].copy_from_slice(&no.to_le_bytes());
            r[4..8].copy_from_slice(&nl.to_le_bytes());
            r[8..12].copy_from_slice(&d.first_child.to_le_bytes());
            r[12..16].copy_from_slice(&d.child_count.to_le_bytes());
            at += NUP_DIR_SIZE;
        }
        for f in &flat_files {
            let (no, nl) = name_map[&f.name];
            let r = &mut toc[at..at + NUP_FILE_SIZE];
            r[0..4].copy_from_slice(&no.to_le_bytes());
            r[4..8].copy_from_slice(&nl.to_le_bytes());
            r[8..16].copy_from_slice(&f.size.to_le_bytes());
            r[16..24].copy_from_slice(&f.offset.to_le_bytes());
            r[24..32].copy_from_slice(&f.stored_size.to_le_bytes());
            r[32..64].copy_from_slice(&f.sha256);
            r[64] = f.codec;
            at += NUP_FILE_SIZE;
        }
        for &k in &kids {
            toc[at..at + 4].copy_from_slice(&k.to_le_bytes());
            at += 4;
        }
        toc[pool_off as usize..pool_off as usize + pool.len()].copy_from_slice(&pool);

        // Superblock
        let mut head = [0u8; NUP_HEADER_SIZE];
        head[0..4].copy_from_slice(b"NUP\x01");
        head[4..6].copy_from_slice(&(NUP_HEADER_SIZE as u16).to_le_bytes());
        head[6..8].copy_from_slice(&1u16.to_le_bytes());
        head[8..16].copy_from_slice(&toc_offset.to_le_bytes());
        head[16..24].copy_from_slice(&toc_size.to_le_bytes());
        head[24..56].copy_from_slice(&Sha256::digest(&toc));
        head[56..64].copy_from_slice(&blob_offset.to_le_bytes());
        head[64..72].copy_from_slice(&file_size.to_le_bytes());
        head[72..76].copy_from_slice(&(packages.len() as u32).to_le_bytes());
        head[80..96].copy_from_slice(uuid::Uuid::new_v4().as_bytes());

        output.seek(SeekFrom::Start(0))?;
        output.write_all(&head)?;
        output.seek(SeekFrom::Start(toc_offset))?;
        output.write_all(&toc)?;
        output.set_len(file_size)?;
        output.flush()?;
        Ok(())
    }

    fn wants_compression(&self, f: &FlatFile) -> bool {
        if !self.compress || f.size < 64 {
            return false;
        }
        let ext = Path::new(&f.name)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        !RAW_EXTENSIONS.iter().any(|r| r.eq_ignore_ascii_case(ext))
    }

    fn prepare_small_file(&self, f: &FlatFile) -> CoreResult<PreparedFile> {
        let data = fs::read(&f.source_path)?;
        if data.len() as u64 != f.size {
            let p = f.source_path.to_string_lossy();
            return Err(CoreError::Message(self.lang.fmt("nupReadChanged", &[&p])));
        }
        let sha: [u8; 32] = Sha256::digest(&data).into();
        if !self.wants_compression(f) {
            return Ok(PreparedFile {
                bytes: data,
                sha256: sha,
                codec: CODEC_RAW,
            });
        }
        let packed = zstd::bulk::compress(&data, self.level)?;
        if packed.len() >= data.len() {
            return Ok(PreparedFile {
                bytes: data,
                sha256: sha,
                codec: CODEC_RAW,
            });
        }
        Ok(PreparedFile {
            bytes: packed,
            sha256: sha,
            codec: CODEC_ZSTD,
        })
    }

    fn write_large_file(
        &self,
        f: &mut FlatFile,
        output: &mut File,
        buf: &mut [u8],
        done: &mut u64,
        reporter: &dyn TaskReporter,
    ) -> CoreResult<()> {
        let start = output.stream_position()?;
        let mut src = File::open(&f.source_path)?;
        let mut hasher = Sha256::new();

        if f.codec == CODEC_ZSTD {
            {
                let mut encoder = zstd::stream::write::Encoder::new(
                    BufWriter::with_capacity(1 << 20, &mut *output),
                    self.level,
                )?;
                if f.size > (8 << 20) {
                    let workers = std::thread::available_parallelism()
                        .map(|n| n.get().saturating_sub(1).max(1))
                        .unwrap_or(1) as u32;
                    let _ = encoder.multithread(workers);
                }
                let _ = encoder.set_pledged_src_size(Some(f.size));
                loop {
                    let n = src.read(buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    encoder.write_all(&buf[..n])?;
                    *done += n as u64;
                    reporter.report(*done);
                }
                let mut bw = encoder.finish()?;
                bw.flush()?;
            }
            let end = output.stream_position()?;
            f.stored_size = end - start;
            if f.stored_size >= f.size {
                *done = done.saturating_sub(f.size);
                output.seek(SeekFrom::Start(start))?;
                output.set_len(start)?;
                f.codec = CODEC_RAW;
                return self.write_large_file(f, output, buf, done, reporter);
            }
        } else {
            loop {
                let n = src.read(buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                output.write_all(&buf[..n])?;
                *done += n as u64;
                reporter.report(*done);
            }
            f.stored_size = output.stream_position()? - start;
        }

        if f.stored_size == 0 || (f.codec == CODEC_RAW && f.stored_size != f.size) {
            let p = f.source_path.to_string_lossy();
            return Err(CoreError::Message(self.lang.fmt("nupReadChanged", &[&p])));
        }
        f.sha256 = hasher.finalize().into();
        Ok(())
    }
}

fn scan_dir(path: &Path, name: &str) -> io::Result<DirNode> {
    let mut node = DirNode {
        name: name.to_owned(),
        subdirs: Vec::new(),
        files: Vec::new(),
    };
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let p = entry.path();
        let fname = entry.file_name().to_string_lossy().into_owned();
        if p.is_dir() {
            node.subdirs.push(scan_dir(&p, &fname)?);
        } else if !fname.eq_ignore_ascii_case(".listing") {
            let size = entry.metadata()?.len();
            node.files.push(FileNode {
                name: fname,
                source_path: p,
                size,
            });
        }
    }
    Ok(node)
}

fn sample_compresses(path: &Path, size: u64, buf: &mut [u8]) -> io::Result<bool> {
    let mut src = File::open(path)?;
    let n = (1usize << 20).min(size as usize).min(buf.len());
    src.read_exact(&mut buf[..n])?;
    let packed = zstd::bulk::compress(&buf[..n], 1)?;
    Ok((packed.len() as f64) < (n as f64) * 0.95)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::NullReporter;

    #[test]
    fn nup_pack_and_unpack_roundtrip() {
        let tmp = tempfile::tempdir().unwrap();
        let game_dir = tmp.path().join("sample_game");
        let exefs = game_dir.join("exefs");
        let romfs = game_dir.join("romfs").join("sub");
        fs::create_dir_all(&exefs).unwrap();
        fs::create_dir_all(&romfs).unwrap();

        // Synthetic main.npdm with META + ACI0 at 0x80 and title ID 0x0400123456780000
        let mut npdm = vec![0u8; 0x100];
        npdm[0..4].copy_from_slice(b"META");
        npdm[0x70..0x74].copy_from_slice(&0x80u32.to_le_bytes());
        npdm[0x80..0x84].copy_from_slice(b"ACI0");
        npdm[0x90..0x98].copy_from_slice(&0x0400_1234_5678_0000u64.to_le_bytes());
        fs::write(exefs.join("main.npdm"), &npdm).unwrap();
        fs::write(romfs.join("data.txt"), b"hello switch 2 ".repeat(200)).unwrap();

        let sources = detect_nup_sources(&game_dir, Language::En).unwrap();
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].title_id, 0x0400_1234_5678_0000);

        let nup_path = tmp.path().join("game.nup");
        NupWriter::new(Language::En)
            .write(&sources, &nup_path, &NullReporter)
            .unwrap();

        let mut pkg = NupPackage::open(&nup_path, Language::En).unwrap();
        assert_eq!(pkg.titles.len(), 1);
        assert_eq!(pkg.titles[0].id, 0x0400_1234_5678_0000);
        let rom_files = pkg.walk(pkg.titles[0].romfs, Language::En).unwrap();
        assert_eq!(rom_files.len(), 1);
        assert_eq!(rom_files[0].0, "sub/data.txt");

        let mut extracted = Vec::new();
        pkg.extract_file(
            &rom_files[0].1,
            &rom_files[0].0,
            &mut extracted,
            Language::En,
            |_| {},
        )
        .unwrap();
        assert_eq!(extracted, b"hello switch 2 ".repeat(200));
    }
}
