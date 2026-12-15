//! The part of zippy/ziparchives the runner uses: openZipArchive, walkFiles,
//! extractFile and extractAll, over miniz_oxide's raw inflate.
// PORT: zippy -> this central-directory reader. Entry names without the
// UTF-8 flag are taken as UTF-8 (zippy maps CP437 bytes); extracted files'
// modification times are not set (zippy sets them from the DOS timestamps).

use crate::nimlib::*;
use std::os::unix::fs::PermissionsExt;

pub struct ZipArchiveRecord {
    pub is_dir: bool,
    pub file_header_offset: usize,
    pub path: String,
    pub uncompressed_crc32: u32,
    pub compressed_size: usize,
    pub uncompressed_size: usize,
    pub file_permissions: u32,
}

pub struct ZipArchiveReader {
    data: Vec<u8>,
    records: Vec<ZipArchiveRecord>,
}

fn rd16(b: &[u8], p: usize) -> Result<u64, String> {
    if p + 2 > b.len() {
        return Err("Attempted to read past end of archive".into());
    }
    Ok(u16::from_le_bytes([b[p], b[p + 1]]) as u64)
}

fn rd32(b: &[u8], p: usize) -> Result<u64, String> {
    if p + 4 > b.len() {
        return Err("Attempted to read past end of archive".into());
    }
    Ok(u32::from_le_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]) as u64)
}

fn rd64(b: &[u8], p: usize) -> Result<u64, String> {
    if p + 8 > b.len() {
        return Err("Attempted to read past end of archive".into());
    }
    let mut a = [0u8; 8];
    a.copy_from_slice(&b[p..p + 8]);
    Ok(u64::from_le_bytes(a))
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFFFFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            crc = if crc & 1 != 0 { (crc >> 1) ^ 0xEDB88320 } else { crc >> 1 };
        }
    }
    !crc
}

pub fn open_zip_archive(zip_path: &str) -> Result<ZipArchiveReader, String> {
    let data = std::fs::read(zip_path).map_err(|e| format!("{}: {}", e, zip_path))?;
    let b = &data[..];
    if b.len() < 22 {
        return Err("Attempted to read past end of archive".into());
    }
    let mut eocd: isize = b.len() as isize - 22;
    while eocd >= 0 && rd32(b, eocd as usize)? != 0x06054b50 {
        eocd -= 1;
    }
    if eocd < 0 {
        return Err("Unable to find end of central directory".into());
    }
    let eocd = eocd as usize;
    let zip64 = eocd >= 20 && rd32(b, eocd - 20)? == 0x07064b50;
    let (num_records, cd_start);
    if zip64 {
        let pos = rd64(b, eocd - 20 + 8)? as usize;
        if rd32(b, pos)? != 0x06064b50 {
            return Err("Invalid central directory file header".into());
        }
        num_records = rd64(b, pos + 32)? as usize;
        cd_start = rd64(b, pos + 48)? as usize;
    } else {
        num_records = rd16(b, eocd + 10)? as usize;
        cd_start = rd32(b, eocd + 16)? as usize;
    }
    let mut records: Vec<ZipArchiveRecord> = Vec::new();
    let mut pos = cd_start;
    for _ in 0..num_records {
        if rd32(b, pos)? != 0x02014b50 {
            return Err("Invalid central directory file header".into());
        }
        let compression = rd16(b, pos + 10)?;
        if compression != 0 && compression != 8 {
            return Err("Unsupported archive, compression method".into());
        }
        let crc = rd32(b, pos + 16)? as u32;
        let mut compressed_size = rd32(b, pos + 20)?;
        let mut uncompressed_size = rd32(b, pos + 24)?;
        let name_len = rd16(b, pos + 28)? as usize;
        let extra_len = rd16(b, pos + 30)? as usize;
        let comment_len = rd16(b, pos + 32)? as usize;
        let external_attr = rd32(b, pos + 38)? as u32;
        let mut header_offset = rd32(b, pos + 42)?;
        pos += 46;
        if pos + name_len > b.len() {
            return Err("Attempted to read past end of archive".into());
        }
        let name = String::from_utf8_lossy(&b[pos..pos + name_len]).into_owned();
        if records.iter().any(|r| r.path == name) {
            return Err("Unsupported archive, duplicate entry".into());
        }
        pos += name_len;
        let mut e = pos;
        while e + 4 <= pos + extra_len {
            let id = rd16(b, e)?;
            let len = rd16(b, e + 2)? as usize;
            if id == 1 {
                let mut z = e + 4;
                if uncompressed_size == 0xffffffff {
                    uncompressed_size = rd64(b, z)?;
                    z += 8;
                }
                if compressed_size == 0xffffffff {
                    compressed_size = rd64(b, z)?;
                    z += 8;
                }
                if header_offset == 0xffffffff {
                    header_offset = rd64(b, z)?;
                }
                break;
            }
            e += 4 + len;
        }
        pos += extra_len + comment_len;
        let is_dir = (external_attr & 0x10) != 0 || (external_attr & (0o040000 << 16)) != 0 || name.ends_with('/');
        records.push(ZipArchiveRecord {
            is_dir,
            file_header_offset: header_offset as usize,
            path: name,
            uncompressed_crc32: crc,
            compressed_size: compressed_size as usize,
            uncompressed_size: uncompressed_size as usize,
            // Archives not made on Unix (GitHub's) carry no mode.
            file_permissions: match (external_attr >> 16) & 0o777 {
                0 => 0o644,
                mode => mode,
            },
        });
    }
    Ok(ZipArchiveReader { data, records })
}

impl ZipArchiveReader {
    /// `walkFiles`: every file entry's name, in archive order.
    pub fn walk_files(&self) -> Vec<String> {
        self.records.iter().filter(|r| !r.is_dir).map(|r| r.path.clone()).collect()
    }

    fn extract_record(&self, record: &ZipArchiveRecord) -> Result<Vec<u8>, String> {
        let b = &self.data[..];
        let mut pos = record.file_header_offset;
        if rd32(b, pos)? != 0x04034b50 {
            return Err("Invalid file header".into());
        }
        let compression = rd16(b, pos + 8)?;
        let name_len = rd16(b, pos + 26)? as usize;
        let extra_len = rd16(b, pos + 28)? as usize;
        pos += 30 + name_len + extra_len;
        if pos + record.compressed_size > b.len() {
            return Err("Attempted to read past end of archive".into());
        }
        let src = &b[pos..pos + record.compressed_size];
        let result = if compression == 0 {
            src.to_vec()
        } else if compression == 8 {
            miniz_oxide::inflate::decompress_to_vec(src).map_err(|e| format!("Invalid deflate data: {:?}", e))?
        } else {
            return Err("Unsupported archive, compression method".into());
        };
        if crc32(&result) != record.uncompressed_crc32 {
            return Err("Verifying crc32 failed".into());
        }
        Ok(result)
    }

    pub fn extract_file(&self, path: &str) -> Result<Vec<u8>, String> {
        match self.records.iter().find(|r| r.path == path && !r.is_dir) {
            Some(r) => self.extract_record(r),
            None => Err(format!("No file record found for {}", path)),
        }
    }
}

fn verify_path_is_safe_to_extract(path: &str) -> Result<(), String> {
    if path.starts_with('/') {
        return Err(format!("Extracting absolute paths is not supported ({})", path));
    }
    if path.starts_with("../") || path.contains("/../") {
        return Err(format!("Extracting paths with `..` is not supported ({})", path));
    }
    Ok(())
}

/// zippy's extractAll: `dest` must not exist yet; on any error it is removed.
pub fn extract_all(zip_path: &str, dest: &str) -> Result<(), String> {
    if dest.is_empty() || dir_exists(dest) {
        return Err(format!("Destination {} already exists", dest));
    }
    let head = parent_dir(dest);
    if !head.is_empty() && !dir_exists(&head) {
        return Err(format!("Path to {} does not exist", dest));
    }
    let reader = open_zip_archive(zip_path)?;
    for r in &reader.records {
        verify_path_is_safe_to_extract(&r.path)?;
    }
    let run = || -> Result<(), String> {
        for r in &reader.records {
            if r.is_dir {
                try_create_dir(&join(dest, &r.path))?;
            } else {
                let target = join(dest, &r.path);
                try_create_dir(&join(dest, &split_file(&r.path).0))?;
                try_write_file(&target, &reader.extract_record(r)?)?;
                std::fs::set_permissions(&target, std::fs::Permissions::from_mode(r.file_permissions))
                    .map_err(|e| format!("{}: {}", e, target))?;
            }
        }
        Ok(())
    };
    if let Err(e) = run() {
        remove_dir(dest);
        return Err(e);
    }
    Ok(())
}
