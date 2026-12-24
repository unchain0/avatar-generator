//! A ZIP archive produced as a stream.
//!
//! The archive is never materialised: headers, each PNG's chunks and the
//! central directory are yielded in order, and the CRC32 of each entry is
//! computed while its bytes pass through. Peak memory is therefore one chunk,
//! which is what keeps a 100 MiB archive inside the 128 MB isolate limit.
//!
//! Entries are stored (method 0) and use a data descriptor (flag bit 3), so the
//! local header carries no CRC and no sizes.

use async_stream::try_stream;
use chrono::{DateTime, Datelike, Timelike, Utc};
use futures_util::Stream;
use std::pin::Pin;
use thiserror::Error;

const LOCAL_HEADER: u32 = 0x0403_4b50;
const DATA_DESCRIPTOR: u32 = 0x0807_4b50;
const CENTRAL_HEADER: u32 = 0x0201_4b50;
const END_OF_CENTRAL: u32 = 0x0605_4b50;
const FLAG_DATA_DESCRIPTOR_AND_UTF8: u16 = 0x0808;
const METHOD_STORED: u16 = 0;

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ZipError {
    #[error("archive source failed: {0}")]
    Source(String),
    #[error("entry {name} is {actual} bytes, expected {expected}")]
    SizeMismatch {
        name: String,
        expected: u64,
        actual: u64,
    },
    #[error("archive cannot hold more than 65535 entries")]
    TooManyEntries,
    #[error("archive is larger than 4 GiB")]
    TooLarge,
}

pub type ChunkStream<'a> = Pin<Box<dyn Stream<Item = Result<Vec<u8>, ZipError>> + 'a>>;

/// Where the archive reads its bytes. The worker implements it over R2, tests
/// over memory.
pub trait BlobSource {
    fn open(&self, key: &str) -> ChunkStream<'_>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntry {
    /// R2 object key.
    pub key: String,
    /// File name inside the archive, for example `<uuid>.png`.
    pub name: String,
    /// Object size in bytes, known before the body is read.
    pub size: u64,
    /// Creation time, written to the DOS timestamp.
    pub created_at: DateTime<Utc>,
}

impl ZipEntry {
    pub fn new(key: impl Into<String>, name: impl Into<String>, size: u64) -> Self {
        Self {
            key: key.into(),
            name: name.into(),
            size,
            created_at: Utc::now(),
        }
    }
}

/// Builds the archive stream. The source is owned, so the returned stream is
/// `'static` and can be handed to `Response::from_stream`.
pub fn zip_stream<S: BlobSource + 'static>(
    source: S,
    entries: Vec<ZipEntry>,
) -> impl Stream<Item = Result<Vec<u8>, ZipError>> + 'static {
    try_stream! {
        let count = u16::try_from(entries.len()).map_err(|_| ZipError::TooManyEntries)?;

        let mut central = Vec::with_capacity(entries.len());
        let mut offset: u64 = 0;

        for entry in &entries {
            let (dos_time, dos_date) = dos_timestamp(entry.created_at);
            let local = local_header(&entry.name, dos_time, dos_date);
            let entry_offset = offset;
            offset += local.len() as u64;
            yield local;

            let mut crc = Crc32::new();
            let mut written: u64 = 0;
            let mut chunks = source.open(&entry.key);
            while let Some(chunk) = futures_util::StreamExt::next(&mut chunks).await {
                let chunk = chunk?;
                crc.update(&chunk);
                written += chunk.len() as u64;
                if written > entry.size {
                    Err(ZipError::SizeMismatch {
                        name: entry.name.clone(),
                        expected: entry.size,
                        actual: written,
                    })?;
                }
                yield chunk;
            }
            if written != entry.size {
                Err(ZipError::SizeMismatch {
                    name: entry.name.clone(),
                    expected: entry.size,
                    actual: written,
                })?;
            }

            offset += written;
            let descriptor = data_descriptor(crc.finish(), written);
            let descriptor_len = descriptor.len() as u64;
            offset += descriptor_len;
            yield descriptor;

            central.push(CentralEntry {
                name: entry.name.clone(),
                crc: crc.finish(),
                size: written,
                offset: entry_offset,
                dos_time,
                dos_date,
            });
        }

        let central_offset = offset;
        let mut central_bytes = Vec::new();
        for entry in &central {
            central_bytes.extend_from_slice(&central_header(entry));
        }
        offset += central_bytes.len() as u64;
        yield central_bytes;

        let end = end_of_central_directory(count, central_offset, offset - central_offset);
        yield end;
    }
}

struct CentralEntry {
    name: String,
    crc: u32,
    size: u64,
    offset: u64,
    dos_time: u16,
    dos_date: u16,
}

fn local_header(name: &str, dos_time: u16, dos_date: u16) -> Vec<u8> {
    let mut out = Vec::with_capacity(30 + name.len());
    put_u32(&mut out, LOCAL_HEADER);
    put_u16(&mut out, 20);
    put_u16(&mut out, FLAG_DATA_DESCRIPTOR_AND_UTF8);
    put_u16(&mut out, METHOD_STORED);
    put_u16(&mut out, dos_time);
    put_u16(&mut out, dos_date);
    put_u32(&mut out, 0); // CRC, in the descriptor
    put_u32(&mut out, 0); // compressed size
    put_u32(&mut out, 0); // uncompressed size
    put_u16(&mut out, u16::try_from(name.len()).unwrap_or(u16::MAX));
    put_u16(&mut out, 0);
    out.extend_from_slice(name.as_bytes());
    out
}

fn data_descriptor(crc: u32, size: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    let size32 = u32::try_from(size).unwrap_or(u32::MAX);
    put_u32(&mut out, DATA_DESCRIPTOR);
    put_u32(&mut out, crc);
    put_u32(&mut out, size32);
    put_u32(&mut out, size32);
    out
}

fn central_header(entry: &CentralEntry) -> Vec<u8> {
    let mut out = Vec::with_capacity(46 + entry.name.len());
    put_u32(&mut out, CENTRAL_HEADER);
    put_u16(&mut out, 20);
    put_u16(&mut out, 20);
    put_u16(&mut out, FLAG_DATA_DESCRIPTOR_AND_UTF8);
    put_u16(&mut out, METHOD_STORED);
    put_u16(&mut out, entry.dos_time);
    put_u16(&mut out, entry.dos_date);
    put_u32(&mut out, entry.crc);
    let size = u32::try_from(entry.size).unwrap_or(u32::MAX);
    put_u32(&mut out, size);
    put_u32(&mut out, size);
    put_u16(
        &mut out,
        u16::try_from(entry.name.len()).unwrap_or(u16::MAX),
    );
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u32(&mut out, 0);
    put_u32(&mut out, u32::try_from(entry.offset).unwrap_or(u32::MAX));
    out.extend_from_slice(entry.name.as_bytes());
    out
}

fn end_of_central_directory(count: u16, offset: u64, size: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(22);
    put_u32(&mut out, END_OF_CENTRAL);
    put_u16(&mut out, 0);
    put_u16(&mut out, 0);
    put_u16(&mut out, count);
    put_u16(&mut out, count);
    put_u32(&mut out, u32::try_from(size).unwrap_or(u32::MAX));
    put_u32(&mut out, u32::try_from(offset).unwrap_or(u32::MAX));
    put_u16(&mut out, 0);
    out
}

fn put_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// MS-DOS date and time, from a UTC timestamp. Years before 1980 clamp to 1980.
#[must_use]
pub fn dos_timestamp(created_at: DateTime<Utc>) -> (u16, u16) {
    let year = u16::try_from(created_at.year().clamp(1980, 2107) - 1980).unwrap_or(0);
    let month = u16::try_from(created_at.month()).unwrap_or(0);
    let day = u16::try_from(created_at.day()).unwrap_or(0);
    let hour = u16::try_from(created_at.hour()).unwrap_or(0);
    let minute = u16::try_from(created_at.minute()).unwrap_or(0);
    let second = u16::try_from(created_at.second() / 2).unwrap_or(0);
    let date = (year << 9) | (month << 5) | day;
    let time = (hour << 11) | (minute << 5) | second;
    (time, date)
}

const CRC_TABLE: [u32; 256] = build_crc_table();

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i: u32 = 0;
    while i < 256 {
        let mut value = i;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 {
                0xEDB8_8320 ^ (value >> 1)
            } else {
                value >> 1
            };
            bit += 1;
        }
        table[i as usize] = value;
        i += 1;
    }
    table
}

/// CRC-32 (IEEE 802.3), the checksum ZIP requires.
#[derive(Debug, Clone, Copy, Default)]
pub struct Crc32 {
    value: u32,
}

impl Crc32 {
    #[must_use]
    pub const fn new() -> Self {
        Self { value: 0xFFFF_FFFF }
    }

    pub fn update(&mut self, bytes: &[u8]) {
        for byte in bytes {
            let index = ((self.value ^ u32::from(*byte)) & 0xFF) as usize;
            self.value = CRC_TABLE[index] ^ (self.value >> 8);
        }
    }

    #[must_use]
    pub const fn finish(&self) -> u32 {
        self.value ^ 0xFFFF_FFFF
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use futures::executor::block_on;
    use futures_util::StreamExt;
    use std::collections::HashMap;

    struct MemorySource {
        chunks: HashMap<String, Vec<Vec<u8>>>,
    }

    impl BlobSource for MemorySource {
        fn open(&self, key: &str) -> ChunkStream<'_> {
            let chunks = self.chunks.get(key).cloned().unwrap_or_default();
            Box::pin(futures_util::stream::iter(chunks.into_iter().map(Ok)))
        }
    }

    fn source_with(entries: &[(&str, Vec<u8>, usize)]) -> MemorySource {
        let mut chunks = HashMap::new();
        for (key, bytes, chunk_size) in entries {
            let mut split = Vec::new();
            for part in bytes.chunks(*chunk_size) {
                split.push(part.to_vec());
            }
            chunks.insert((*key).to_string(), split);
        }
        MemorySource { chunks }
    }

    #[test]
    fn crc32_matches_the_standard_check_value() {
        let mut crc = Crc32::new();
        crc.update(b"123456789");
        assert_eq!(crc.finish(), 0xCBF4_3926);
        let mut empty = Crc32::new();
        assert_eq!(empty.finish(), 0);
        empty.update(b"");
        assert_eq!(empty.finish(), 0);
    }

    #[test]
    fn dos_timestamp_encodes_utc_fields() {
        let timestamp = Utc.with_ymd_and_hms(2026, 12, 12, 13, 45, 30).unwrap();
        let (time, date) = dos_timestamp(timestamp);
        assert_eq!(date, (2026 - 1980) * 512 + 12 * 32 + 12);
        assert_eq!(time, 13 * 2048 + 45 * 32 + 15);
    }

    #[test]
    fn streamed_archive_unzips_with_every_entry_intact() {
        let large = vec![7u8; 200 * 1024];
        let source = source_with(&[
            ("avatars/a.png", b"first-png".to_vec(), 3),
            ("avatars/b.png", large.clone(), 32 * 1024),
        ]);
        let entries = vec![
            ZipEntry::new("avatars/a.png", "a.png", 9),
            ZipEntry::new("avatars/b.png", "b.png", large.len() as u64),
        ];

        let stream = zip_stream(source, entries);
        let (chunks, largest) = block_on(async {
            let mut stream = Box::pin(stream);
            let mut chunks = Vec::new();
            let mut largest = 0usize;
            while let Some(item) = stream.next().await {
                let chunk = item.unwrap();
                largest = largest.max(chunk.len());
                chunks.push(chunk);
            }
            (chunks, largest)
        });

        assert!(chunks.len() > 10, "the archive must arrive in many chunks");
        assert!(
            largest <= 32 * 1024 + 128,
            "peak chunk was {largest} bytes; the archive must not be buffered"
        );

        let archive: Vec<u8> = chunks.concat();
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(archive)).unwrap();
        assert_eq!(archive.len(), 2);

        let mut first = Vec::new();
        std::io::Read::read_to_end(&mut archive.by_name("a.png").unwrap(), &mut first).unwrap();
        assert_eq!(first, b"first-png");

        let mut second = Vec::new();
        std::io::Read::read_to_end(&mut archive.by_name("b.png").unwrap(), &mut second).unwrap();
        assert_eq!(second, large);
    }

    #[test]
    fn a_short_body_fails_instead_of_producing_a_corrupt_archive() {
        let source = source_with(&[("avatars/a.png", b"tiny".to_vec(), 2)]);
        let stream = zip_stream(source, vec![ZipEntry::new("avatars/a.png", "a.png", 99)]);
        let error = block_on(async {
            let mut stream = Box::pin(stream);
            let mut error = None;
            while let Some(item) = stream.next().await {
                if let Err(failure) = item {
                    error = Some(failure);
                    break;
                }
            }
            error
        })
        .unwrap();
        assert!(error.to_string().contains("expected 99"));
    }
}
