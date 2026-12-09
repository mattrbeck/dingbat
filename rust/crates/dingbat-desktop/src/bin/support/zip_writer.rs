//! The zip archives the desktop tests write (the Nim tests use zippy), laid
//! out as zippy 0.10's writers lay them out, so game_load's reader sees the
//! same bytes it sees in the Nim tests:
//!
//! - `create_zip_archive` (zippy/ziparchives `createZipArchive`): every
//!   entry deflated at BestSpeed (stored when empty), its sizes and offset
//!   in a zip64 extra field, zip64 end records;
//! - `write_zip_archive` (zippy/ziparchives_v1 `writeZipArchive`): classic
//!   32-bit layout, DefaultCompression, entries in the given order.
//!
//! Deflate is miniz_oxide's, not zippy's: the compressed bytes differ, the
//! layout does not. Pulled in with `#[path = "support/zip_writer.rs"] mod zip_writer;`.
#![allow(dead_code)]

use dingbat_core::common::linkproto::crc32;

// zippy's levels; DefaultCompression is zlib's 6.
pub const BEST_SPEED: u8 = 1;
pub const BEST_COMPRESSION: u8 = 9;
pub const DEFAULT_COMPRESSION: u8 = 6;

// PORT: zippy stamps entries with the local time (MS-DOS fields); nothing
// reads them, so these are fixed at 1980-01-01 00:00.
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = (1 << 5) | 1;

fn add16(r: &mut Vec<u8>, v: u16) {
    r.extend_from_slice(&v.to_le_bytes());
}
fn add32(r: &mut Vec<u8>, v: u32) {
    r.extend_from_slice(&v.to_le_bytes());
}
fn add64(r: &mut Vec<u8>, v: u64) {
    r.extend_from_slice(&v.to_le_bytes());
}

/// zippy `compress(data, level, dfDeflate)`: a bare deflate stream.
pub fn compress(data: &[u8], level: u8) -> Vec<u8> {
    miniz_oxide::deflate::compress_to_vec(data, level)
}

/// zippy `createZipArchive(entries)`: the archive's bytes.
// PORT: zippy takes a Table (hash order); the entries go in the given order.
pub fn create_zip_archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    struct Rec {
        file_header_offset: u64,
        uncompressed_len: u64,
        compressed_len: u64,
        compression_method: u16,
        uncompressed_crc32: u32,
    }
    let mut result: Vec<u8> = Vec::new();
    let mut records: Vec<(String, Rec)> = Vec::new();
    for &(file_name, contents) in entries {
        assert!(!file_name.is_empty() && !file_name.starts_with('/') && file_name.len() <= u16::MAX as usize);
        let uncompressed_crc32 = crc32(contents);
        let (compressed, compression_method) =
            if contents.is_empty() { (Vec::new(), 0u16) } else { (compress(contents, BEST_SPEED), 8u16) };
        records.push((
            file_name.to_string(),
            Rec {
                file_header_offset: result.len() as u64,
                uncompressed_len: contents.len() as u64,
                compressed_len: compressed.len() as u64,
                compression_method,
                uncompressed_crc32,
            },
        ));
        add32(&mut result, 0x04034b50);
        add16(&mut result, 45); // Min version to extract
        add16(&mut result, 1 << 11); // General purpose flags (UTF-8)
        add16(&mut result, compression_method);
        add16(&mut result, DOS_TIME);
        add16(&mut result, DOS_DATE);
        add32(&mut result, uncompressed_crc32);
        add32(&mut result, u32::MAX); // Compressed size (zip64)
        add32(&mut result, u32::MAX); // Uncompressed size (zip64)
        add16(&mut result, file_name.len() as u16);
        add16(&mut result, 20); // Extra field length
        result.extend_from_slice(file_name.as_bytes());
        add16(&mut result, 1); // zip64 extra field
        add16(&mut result, 16);
        add64(&mut result, contents.len() as u64);
        add64(&mut result, compressed.len() as u64);
        result.extend_from_slice(&compressed);
    }

    let central_directory_start = result.len() as u64;
    for (name, entry) in &records {
        add32(&mut result, 0x02014b50);
        add16(&mut result, 45); // Version made by
        add16(&mut result, 45); // Min version to extract
        add16(&mut result, 1 << 11);
        add16(&mut result, entry.compression_method);
        add16(&mut result, DOS_TIME);
        add16(&mut result, DOS_DATE);
        add32(&mut result, entry.uncompressed_crc32);
        add32(&mut result, u32::MAX);
        add32(&mut result, u32::MAX);
        add16(&mut result, name.len() as u16);
        add16(&mut result, 28); // Extra field length
        add16(&mut result, 0); // File comment length
        add16(&mut result, 0); // Disk number where file starts
        add16(&mut result, 0); // Internal file attributes
        add32(&mut result, 0); // External file attributes
        add32(&mut result, u32::MAX); // Local header offset (zip64)
        result.extend_from_slice(name.as_bytes());
        add16(&mut result, 1);
        add16(&mut result, 24);
        add64(&mut result, entry.uncompressed_len);
        add64(&mut result, entry.compressed_len);
        add64(&mut result, entry.file_header_offset);
    }
    let central_directory_end = result.len() as u64;

    add32(&mut result, 0x06064b50); // zip64 end of central directory
    add64(&mut result, 44);
    add16(&mut result, 45);
    add16(&mut result, 45);
    add32(&mut result, 0);
    add32(&mut result, 0);
    add64(&mut result, records.len() as u64);
    add64(&mut result, records.len() as u64);
    add64(&mut result, central_directory_end - central_directory_start);
    add64(&mut result, central_directory_start);

    add32(&mut result, 0x07064b50); // its locator
    add32(&mut result, 0);
    add64(&mut result, central_directory_end);
    add32(&mut result, 1);

    add32(&mut result, 0x06054b50); // end of central directory
    add16(&mut result, 0);
    add16(&mut result, 0);
    add16(&mut result, u16::MAX);
    add16(&mut result, u16::MAX);
    add32(&mut result, u32::MAX);
    add32(&mut result, u32::MAX);
    add16(&mut result, 0);
    result
}

/// zippy v1 `ZipArchive` + `writeZipArchive(path)`: files only, in order.
pub fn write_zip_archive(entries: &[(&str, &[u8])], path: &str) -> std::io::Result<()> {
    assert!(!entries.is_empty(), "Zip archive has no contents");
    struct Values {
        offset: u32,
        crc32: u32,
        compressed_len: u32,
        uncompressed_len: u32,
        compression_method: u16,
    }
    let mut data: Vec<u8> = Vec::new();
    let mut values: Vec<Values> = Vec::new();
    for &(path_in, contents) in entries {
        let offset = data.len() as u32;
        add32(&mut data, 0x04034b50);
        add16(&mut data, 20); // Min version to extract
        add16(&mut data, 1 << 11); // UTF-8
        // A name with no file part (a folder) or an empty file is stored
        let name_empty = path_in.is_empty() || path_in.ends_with('/');
        let compression_method: u16 = if name_empty || contents.is_empty() { 0 } else { 8 };
        add16(&mut data, compression_method);
        add16(&mut data, DOS_TIME);
        add16(&mut data, DOS_DATE);
        let crc = crc32(contents);
        add32(&mut data, crc);
        let compressed = if !contents.is_empty() { compress(contents, DEFAULT_COMPRESSION) } else { Vec::new() };
        add32(&mut data, compressed.len() as u32);
        add32(&mut data, contents.len() as u32);
        add16(&mut data, path_in.len() as u16);
        add16(&mut data, 0); // Extra field len
        data.extend_from_slice(path_in.as_bytes());
        data.extend_from_slice(&compressed);
        values.push(Values {
            offset,
            crc32: crc,
            compressed_len: compressed.len() as u32,
            uncompressed_len: contents.len() as u32,
            compression_method,
        });
    }
    let central_directory_offset = data.len();
    let mut central_directory_size = 0usize;
    for (i, &(path_in, _)) in entries.iter().enumerate() {
        let v = &values[i];
        add32(&mut data, 0x02014b50);
        add16(&mut data, 63); // Version made by
        add16(&mut data, 20); // Min version to extract
        add16(&mut data, 1 << 11);
        add16(&mut data, v.compression_method);
        add16(&mut data, DOS_TIME);
        add16(&mut data, DOS_DATE);
        add32(&mut data, v.crc32);
        add32(&mut data, v.compressed_len);
        add32(&mut data, v.uncompressed_len);
        add16(&mut data, path_in.len() as u16);
        add16(&mut data, 0); // Extra field len
        add16(&mut data, 0); // File comment len
        add16(&mut data, 0); // Disk number
        add16(&mut data, 0); // Internal file attrib
        add32(&mut data, 0x20); // External file attrib: a file
        add32(&mut data, v.offset);
        data.extend_from_slice(path_in.as_bytes());
        central_directory_size += 46 + path_in.len();
    }
    add32(&mut data, 0x06054b50);
    add16(&mut data, 0);
    add16(&mut data, 0);
    add16(&mut data, entries.len() as u16);
    add16(&mut data, entries.len() as u16);
    add32(&mut data, central_directory_size as u32);
    add32(&mut data, central_directory_offset as u32);
    add16(&mut data, 0);
    std::fs::write(path, data)
}
