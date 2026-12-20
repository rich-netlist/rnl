//! Bounded pure-Rust ZIP archive reader for Format 1 and Format 3 project archives.
//!
//! Uses only `flate2` (already in the workspace lockfile) with Stored (0) and Deflate (8) methods,
//! CRC-32 verification, path traversal rejection, and hard member-count / byte limits.

use std::collections::HashMap;
use std::io::Read;

use flate2::read::DeflateDecoder;
use flate2::Crc;
use rnl_runtime::source::MOST_FILE_BYTES;

const EOCD_SIG: u32 = 0x0605_4b50;
const CD_SIG: u32 = 0x0201_4b50;
const LFH_SIG: u32 = 0x0403_4b50;

/// Maximum members permitted in an archive (matching Format 1/3 project limits).
// ZIP32 structural entries (directories and the manifest) do not consume
// the project's file or expanded payload allowance.
pub const PROJECT_MANIFEST_MEMBER: &str = "rnl-project.json";
const MAX_PROJECT_FILES: usize = 5000;
/// Maximum cumulative uncompressed bytes declared in an archive (1 GiB).
pub const MAX_ARCHIVE_UNCOMPRESSED_BYTES: u64 = 1024 * 1024 * 1024;

#[derive(Clone, Debug)]
struct EntryMeta {
    method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

/// A parsed, bounded ZIP archive kept in memory for on-demand member extraction.
pub struct ZipArchive {
    bytes: Vec<u8>,
    entries: HashMap<String, EntryMeta>,
    data_end: usize,
}

/// Return true if `bytes` starts with a standard ZIP signature.
pub fn is_zip_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06")
}

fn le_u16(b: &[u8], off: usize) -> Result<u16, String> {
    let slice = b.get(off..off + 2).ok_or_else(|| "ZIP archive is truncated".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn le_u32(b: &[u8], off: usize) -> Result<u32, String> {
    let slice = b.get(off..off + 4).ok_or_else(|| "ZIP archive is truncated".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn validate_member_name(name: &str) -> Result<String, String> {
    if name.is_empty() || name.contains(['\0', ':']) || name.contains('\\') || name.starts_with('/') {
        return Err(format!("ZIP archive contains invalid member path {name:?}"));
    }
    for part in name.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(format!("ZIP archive contains unsafe member path {name:?}"));
        }
    }
    Ok(name.to_string())
}

impl ZipArchive {
    /// Parse and validate a ZIP archive's Central Directory without decompressing member data.
    pub fn parse(bytes: Vec<u8>) -> Result<Self, String> {
        if bytes.len() < 22 {
            return Err("ZIP archive is too small to be valid".to_string());
        }
        let search_start = bytes.len().saturating_sub(22 + 65535);
        let mut eocd_off = None;
        for off in (search_start..=bytes.len() - 22).rev() {
            if le_u32(&bytes, off)? == EOCD_SIG {
                let comment_len = le_u16(&bytes, off + 20)? as usize;
                if off + 22 + comment_len == bytes.len() {
                    eocd_off = Some(off);
                    break;
                }
            }
        }
        let eocd = eocd_off.ok_or_else(|| "ZIP archive is missing its End of Central Directory record".to_string())?;
        let disk_no = le_u16(&bytes, eocd + 4)?;
        let cd_disk = le_u16(&bytes, eocd + 6)?;
        if disk_no != 0 || cd_disk != 0 {
            return Err("multi-disk ZIP archives are not supported".to_string());
        }
        let entry_count = le_u16(&bytes, eocd + 10)? as usize;
        let cd_size = le_u32(&bytes, eocd + 12)? as usize;
        let cd_offset = le_u32(&bytes, eocd + 16)? as usize;
        if entry_count == 0xffff || cd_size == 0xffff_ffff || cd_offset == 0xffff_ffff {
            return Err("ZIP64 archives are not supported".to_string());
        }
        if entry_count != le_u16(&bytes, eocd + 8)? as usize {
            return Err("ZIP central directory entry count mismatch".into());
        }
        let cd_end =
            cd_offset.checked_add(cd_size).ok_or_else(|| "ZIP central directory range overflowed".to_string())?;
        if cd_end != eocd {
            return Err("ZIP central directory size mismatch".to_string());
        }

        let mut entries = HashMap::with_capacity(entry_count);
        let mut cursor = cd_offset;
        let mut project_files = 0;
        let mut directories = std::collections::HashSet::new();
        let mut total_uncompressed: u64 = 0;

        for _ in 0..entry_count {
            if cursor + 46 > cd_end {
                return Err("ZIP central directory entry is truncated".to_string());
            }
            if le_u32(&bytes, cursor)? != CD_SIG {
                return Err("ZIP central directory entry has invalid signature".to_string());
            }
            let flags = le_u16(&bytes, cursor + 8)?;
            if (flags & 0x0001) != 0 {
                return Err("encrypted ZIP archives are not supported".to_string());
            }
            let method = le_u16(&bytes, cursor + 10)?;
            let crc32 = le_u32(&bytes, cursor + 16)?;
            let compressed_size = le_u32(&bytes, cursor + 20)? as u64;
            let uncompressed_size = le_u32(&bytes, cursor + 24)? as u64;
            let name_len = le_u16(&bytes, cursor + 28)? as usize;
            let extra_len = le_u16(&bytes, cursor + 30)? as usize;
            let comment_len = le_u16(&bytes, cursor + 32)? as usize;
            let local_header_offset = le_u32(&bytes, cursor + 42)? as u64;

            if [compressed_size, uncompressed_size, local_header_offset].contains(&u64::from(u32::MAX)) {
                return Err("ZIP64 archives are not supported".into());
            }
            let name_start = cursor + 46;
            let name_end = name_start + name_len;
            let next_cursor = name_end + extra_len + comment_len;
            if next_cursor > cd_end {
                return Err("ZIP central directory entry extends past central directory".to_string());
            }
            let raw_name = std::str::from_utf8(&bytes[name_start..name_end])
                .map_err(|_| "ZIP archive member name is not valid UTF-8".to_string())?;
            cursor = next_cursor;

            // Skip explicit directory entries.
            if let Some(dir) = raw_name.strip_suffix('/') {
                if !directories.insert(validate_member_name(dir)?) || uncompressed_size != 0 {
                    return Err(format!("Invalid or duplicate ZIP directory {raw_name:?}"));
                }
                continue;
            }
            if uncompressed_size > MOST_FILE_BYTES as u64 {
                return Err(format!(
                    "ZIP member {raw_name:?} is {uncompressed_size} bytes, exceeding the {MOST_FILE_BYTES}-byte limit"
                ));
            }
            if raw_name != PROJECT_MANIFEST_MEMBER {
                project_files += 1;
                if project_files > MAX_PROJECT_FILES {
                    return Err(format!("ZIP archive exceeds the {MAX_PROJECT_FILES} project file limit"));
                }
                total_uncompressed = total_uncompressed
                    .checked_add(uncompressed_size)
                    .ok_or_else(|| "ZIP archive total uncompressed size overflowed".to_string())?;
                if total_uncompressed > MAX_ARCHIVE_UNCOMPRESSED_BYTES {
                    return Err(format!(
                        "ZIP archive total uncompressed size exceeds the {MAX_ARCHIVE_UNCOMPRESSED_BYTES}-byte limit"
                    ));
                }
            }
            let name = validate_member_name(raw_name)?;
            if entries.contains_key(&name) {
                return Err(format!("ZIP archive contains duplicate member {name:?}"));
            }
            entries.insert(name, EntryMeta { method, crc32, compressed_size, uncompressed_size, local_header_offset });
        }

        if cursor != cd_end {
            return Err("ZIP central directory count mismatch".into());
        }
        Ok(Self { bytes, entries, data_end: cd_offset })
    }

    pub fn read_member(&self, name: &str) -> Result<Vec<u8>, String> {
        let meta = self.entries.get(name).ok_or_else(|| format!("ZIP archive has no member {name:?}"))?;
        let lfh = meta.local_header_offset as usize;
        if lfh.saturating_add(30) > self.data_end || le_u32(&self.bytes, lfh)? != LFH_SIG {
            return Err(format!("ZIP member {name:?} has a corrupt local file header"));
        }
        let fname_len = le_u16(&self.bytes, lfh + 26)? as usize;
        let extra_len = le_u16(&self.bytes, lfh + 28)? as usize;
        let data_start = lfh
            .checked_add(30)
            .and_then(|v| v.checked_add(fname_len))
            .and_then(|v| v.checked_add(extra_len))
            .ok_or_else(|| format!("ZIP member {name:?} offset overflowed"))?;
        // Bit 3 allows the sizes and CRC to follow the payload. Use the
        // central directory for those values, but verify the local identity.
        if self.bytes.get(lfh + 30..lfh + 30 + fname_len) != Some(name.as_bytes())
            || le_u16(&self.bytes, lfh + 8)? != meta.method
            || le_u16(&self.bytes, lfh + 6)? & 1 != 0
        {
            return Err(format!("ZIP member {name:?} does not match its local header"));
        }
        let data_end = data_start
            .checked_add(meta.compressed_size as usize)
            .ok_or_else(|| format!("ZIP member {name:?} data range overflowed"))?;
        let slice = self.bytes[..self.data_end]
            .get(data_start..data_end)
            .ok_or_else(|| format!("ZIP member {name:?} data is truncated"))?;

        let out = match meta.method {
            0 => {
                if slice.len() as u64 != meta.uncompressed_size {
                    return Err(format!("ZIP stored member {name:?} size does not match header"));
                }
                slice.to_vec()
            }
            8 => {
                let cap = meta.uncompressed_size;
                let mut decoder = DeflateDecoder::new(slice).take(cap + 1);
                let mut buf = Vec::with_capacity(cap.min(1024 * 1024) as usize);
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("ZIP deflate member {name:?} could not be decompressed: {e}"))?;
                if buf.len() as u64 != cap {
                    return Err(format!(
                        "ZIP deflate member {name:?} decompressed to {} bytes, header declared {cap}",
                        buf.len()
                    ));
                }
                buf
            }
            other => {
                return Err(format!("ZIP member {name:?} uses unsupported compression method {other}"));
            }
        };

        let mut crc = Crc::new();
        crc.update(&out);
        if crc.sum() != meta.crc32 {
            return Err(format!("ZIP member {name:?} failed CRC-32 verification"));
        }
        Ok(out)
    }
}
