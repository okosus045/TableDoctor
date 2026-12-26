use crate::{decode, Result};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, Metadata, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
};
pub const DELIMITERS: [(&str, u8); 4] = [
    ("comma", b','),
    ("tab", b'\t'),
    ("semicolon", b';'),
    ("pipe", b'|'),
];
pub const ENCODINGS: [&str; 10] = [
    "auto",
    "utf-8",
    "utf-8-sig",
    "utf-16",
    "utf-16-le",
    "utf-16-be",
    "utf-32",
    "cp1251",
    "cp1252",
    "latin-1",
];

pub const MAX_TOTAL: u64 = 512 * 1024 * 1024;
const MAX_RECORD: usize = 16 * 1024 * 1024;
const MAX_FIELD: usize = 1024 * 1024;
const MAX_COLUMNS: usize = 1024;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature(Vec<u64>);
pub fn check(c: Option<&AtomicBool>) -> Result<()> {
    if c.is_some_and(|x| x.load(Ordering::Relaxed)) {
        return Err("Operation cancelled".into());
    }
    Ok(())
}
pub fn sig(m: &Metadata) -> Signature {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Signature(vec![
            m.dev(),
            m.ino(),
            m.len(),
            m.mtime() as u64,
            m.mtime_nsec() as u64,
            m.ctime() as u64,
            m.ctime_nsec() as u64,
        ])
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        Signature(vec![
            m.file_size(),
            m.last_write_time(),
            m.creation_time(),
            m.file_attributes() as u64,
        ])
    }
    #[cfg(not(any(unix, windows)))]
    {
        Signature(vec![
            m.len(),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|x| x.as_nanos() as u64)
                .unwrap_or(0),
        ])
    }
}
pub fn metadata(p: &Path) -> Result<Metadata> {
    fs::metadata(p).map_err(|_| "Path unavailable".into())
}
pub fn delim(s: &str) -> Result<u8> {
    DELIMITERS
        .iter()
        .find(|(n, _)| *n == s)
        .map(|x| x.1)
        .ok_or("Unsupported delimiter".into())
}
pub fn read_source(
    path: &Path,
    encoding: &str,
    max_bytes: u64,
    c: Option<&AtomicBool>,
) -> Result<(String, String, Signature, u64)> {
    check(c)?;
    let initial = metadata(path)?;
    if !initial.is_file() || initial.len() > max_bytes {
        return Err("Choose regular local table within configured byte limit".into());
    }
    let mut file = File::open(path).map_err(|_| "Unable to read source")?;
    let before = file.metadata().map_err(|_| "Unable to read source")?;
    if sig(&initial) != sig(&before) {
        return Err("Source changed before reading".into());
    }
    let mut raw = Vec::new();
    let mut buf = vec![0; 1024 * 1024];
    loop {
        check(c)?;
        let n = file.read(&mut buf).map_err(|_| "Cannot read source")?;
        if n == 0 {
            break;
        }
        if raw.len() as u64 + n as u64 > max_bytes {
            return Err("Source exceeds configured byte limit".into());
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let after = file.metadata().map_err(|_| "Unable to read source")?;
    if sig(&before) != sig(&after)
        || sig(&after) != sig(&metadata(path)?)
        || raw.len() as u64 != before.len()
    {
        return Err("Source file changed during processing; retry".into());
    }
    let (text, encoding) = decode::decode_owned(raw, encoding)?;
    Ok((text, encoding, sig(&before), before.len()))
}
#[derive(Clone, Copy, PartialEq)]
enum State {
    Start,
    Plain,
    Quoted,
    Closed,
}
pub fn records<F>(
    text: &str,
    delim: u8,
    limit: Option<usize>,
    c: Option<&AtomicBool>,
    mut emit: F,
) -> Result<usize>
where
    F: FnMut(Vec<String>, usize) -> Result<()>,
{
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut state = State::Start;
    let mut field = Vec::new();
    let mut row = Vec::new();
    let mut active = false;
    let mut count = 0usize;
    let mut line = 1usize;
    fn push(field: &mut Vec<u8>, row: &mut Vec<String>) -> Result<()> {
        if row.len() >= MAX_COLUMNS {
            return Err("Record exceeds 1,024 columns".into());
        }
        let s = String::from_utf8(std::mem::take(field)).map_err(|_| "Invalid UTF-8 field")?;
        if s.chars().count() > MAX_FIELD {
            return Err("Parsed field exceeds 1 MiB characters".into());
        }
        row.push(s);
        Ok(())
    }
    while i < bytes.len() {
        if i % 65536 == 0 {
            check(c)?;
        }
        let b = bytes[i];
        let line_end = line;
        if b == b'\r' || (b == b'\n' && (i == 0 || bytes[i - 1] != b'\r')) {
            line += 1;
        }
        i += 1;
        match state {
            State::Quoted => {
                if b == b'"' {
                    if bytes.get(i) == Some(&b'"') {
                        field.push(b'"');
                        i += 1;
                    } else {
                        state = State::Closed;
                    }
                } else {
                    field.push(b)
                }
            }
            _ => {
                if b == delim {
                    push(&mut field, &mut row)?;
                    state = State::Start;
                    active = true;
                } else if b == b'\r' || b == b'\n' {
                    if b == b'\r' && bytes.get(i) == Some(&b'\n') {
                        i += 1;
                    }
                    if active || !row.is_empty() {
                        push(&mut field, &mut row)?;
                    }
                    count += 1;
                    emit(std::mem::take(&mut row), line_end)?;
                    if limit.is_some_and(|n| count >= n) {
                        return Ok(count);
                    }
                    state = State::Start;
                    active = false;
                } else if state == State::Closed {
                    return Err("Malformed CSV: text after closing quote".into());
                } else if state == State::Start && b == b'"' {
                    state = State::Quoted;
                    active = true;
                } else {
                    field.push(b);
                    state = State::Plain;
                    active = true;
                }
            }
        }
        if field.len() > 4 * MAX_FIELD {
            return Err("Parsed field exceeds 1 MiB characters".into());
        }
    }
    if state == State::Quoted {
        return Err("Unterminated quoted CSV field".into());
    }
    if active || !row.is_empty() {
        push(&mut field, &mut row)?;
        count += 1;
        emit(row, line)?;
    }
    Ok(count)
}
pub fn formula_risky(value: &str) -> bool {
    for ch in value.chars() {
        let cat = unicode_general_category::get_general_category(ch);
        if ch.is_whitespace()
            || matches!(
                cat,
                unicode_general_category::GeneralCategory::Control
                    | unicode_general_category::GeneralCategory::Format
            )
        {
            if matches!(ch, '\t' | '\r' | '\n') {
                return true;
            }
            continue;
        }
        return "=+-@＝＋－＠".contains(ch);
    }
    false
}
pub fn serialize(row: &[String], delimiter: u8, escape: bool) -> Result<(Vec<u8>, usize)> {
    let mut data = Vec::new();
    let mut risky = 0;
    for (i, s) in row.iter().enumerate() {
        if i > 0 {
            data.push(delimiter);
        }
        data.push(b'"');
        if formula_risky(s) {
            risky += 1;
            if escape {
                data.push(b'\'');
            }
        }
        for b in s.bytes() {
            if b == b'"' {
                data.push(b'"');
            }
            data.push(b);
        }
        data.push(b'"');
        if data.len() > MAX_RECORD {
            return Err("Encoded logical record exceeds 16 MiB".into());
        }
    }
    data.extend_from_slice(b"\r\n");
    if data.len() > MAX_RECORD {
        return Err("Encoded logical record exceeds 16 MiB".into());
    }
    Ok((data, risky))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Identity(u64, u64);
fn identity(f: &File) -> Result<Identity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let m = f.metadata().map_err(|_| "Identity unavailable")?;
        if m.ino() == 0 {
            return Err("Identity unavailable".into());
        }
        Ok(Identity(m.dev(), m.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        #[repr(C)]
        struct Info {
            attributes: u32,
            creation: [u32; 2],
            access: [u32; 2],
            write: [u32; 2],
            volume: u32,
            size_hi: u32,
            size_lo: u32,
            links: u32,
            index_hi: u32,
            index_lo: u32,
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetFileInformationByHandle(h: *mut std::ffi::c_void, info: *mut Info) -> i32;
        }
        let mut i = std::mem::MaybeUninit::<Info>::uninit();
        if unsafe { GetFileInformationByHandle(f.as_raw_handle(), i.as_mut_ptr()) } == 0 {
            return Err("Identity unavailable".into());
        }
        let i = unsafe { i.assume_init() };
        let ino = ((i.index_hi as u64) << 32) | i.index_lo as u64;
        if ino == 0 {
            return Err("Identity unavailable".into());
        }
        Ok(Identity(i.volume as u64, ino))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = f;
        Err("Identity unavailable".into())
    }
}
fn link(m: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_type().is_symlink() || m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.file_type().is_symlink()
    }
}
fn open_handle(path: &Path, directory: bool) -> Result<File> {
    let m = fs::symlink_metadata(path).map_err(|_| "Path unavailable")?;
    if link(&m) || if directory { !m.is_dir() } else { !m.is_file() } {
        return Err("Unexpected link or file type".into());
    }
    let mut o = OpenOptions::new();
    o.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.custom_flags(
            libc::O_NOFOLLOW | libc::O_NONBLOCK | if directory { libc::O_DIRECTORY } else { 0 },
        );
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        o.custom_flags(0x00200000 | if directory { 0x02000000 } else { 0 });
    }
    let f = o.open(path).map_err(|_| "Cannot open identity handle")?;
    let m2 = f.metadata().map_err(|_| "Cannot inspect handle")?;
    if sig(&m) != sig(&m2) || link(&m2) {
        return Err("Path changed while opening".into());
    }
    Ok(f)
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct Candidate {
    pub rows_sampled: usize,
    pub modal_columns: usize,
    pub matching_rows: usize,
    pub consistency: f64,
}
pub fn candidates(text: &str, c: Option<&AtomicBool>) -> Result<BTreeMap<String, Candidate>> {
    let mut result = BTreeMap::new();
    for (name, b) in DELIMITERS {
        let mut widths = BTreeMap::<usize, usize>::new();
        let mut total = 0usize;
        let _ = records(text, b, Some(40), c, |r, _| {
            if !r.is_empty() {
                *widths.entry(r.len()).or_default() += 1;
                total += 1;
            }
            Ok(())
        });
        let (modal, matching, ratio) = if let Some((w, n)) = widths
            .iter()
            .filter(|(w, _)| **w > 1)
            .max_by_key(|(w, n)| (**n, **w))
        {
            (
                *w,
                *n,
                (*n as f64 / total.max(1) as f64 * 1000.).round() / 1000.,
            )
        } else {
            (
                if total > 0 { 1 } else { 0 },
                total,
                if total > 0 { 1. } else { 0. },
            )
        };
        result.insert(
            name.into(),
            Candidate {
                rows_sampled: total,
                modal_columns: modal,
                matching_rows: matching,
                consistency: ratio,
            },
        );
    }
    check(c)?;
    Ok(result)
}
fn remove_owned(path: &Path, own: &File) -> bool {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Ok(m) if m.is_file() && !link(&m) => {
            open_handle(path, false)
                .and_then(|f| Ok(identity(&f)? == identity(own)?))
                .unwrap_or(false)
                && fs::remove_file(path).is_ok()
        }
        _ => false,
    }
}
fn hash_file(file: &mut File, c: Option<&AtomicBool>) -> Result<(u64, String)> {
    file.seek(SeekFrom::Start(0))
        .map_err(|_| "Cannot seek output")?;
    let mut h = Sha256::new();
    let mut total = 0;
    let mut buf = vec![0; 1024 * 1024];
    loop {
        check(c)?;
        let n = file.read(&mut buf).map_err(|_| "Cannot verify bytes")?;
        if n == 0 {
            break;
        }
        total += n as u64;
        if total > MAX_TOTAL {
            return Err("Output exceeds 512 MiB".into());
        }
        h.update(&buf[..n]);
    }
    Ok((total, format!("{:x}", h.finalize())))
}
pub fn publish_verified<F, T>(dest: &Path, c: Option<&AtomicBool>, write: F) -> Result<T>
where
    F: FnOnce(&mut File) -> Result<(T, u64, String)>,
{
    check(c)?;
    if fs::symlink_metadata(dest).is_ok() {
        return Err("Choose a new output file; existing files are not overwritten".into());
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let (mut stage, stage_path) = tempfile::Builder::new()
        .prefix(".table-stage-")
        .tempfile_in(parent)
        .map_err(|_| "Cannot create staging file")?
        .keep()
        .map_err(|_| "Cannot retain staging file")?;
    let mut dest_own: Option<File> = None;
    let result = (|| -> Result<T> {
        let (value, size, digest) = write(&mut stage)?;
        stage.sync_all().map_err(|_| "Cannot flush staging file")?;
        if hash_file(&mut stage, c)? != (size, digest.clone()) {
            return Err("Staged output differs from preview".into());
        }
        check(c)?;
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        dest_own = Some(
            opts.open(dest)
                .map_err(|_| "Cannot exclusively create output")?,
        );
        let out = dest_own.as_mut().unwrap();
        stage
            .seek(SeekFrom::Start(0))
            .map_err(|_| "Cannot seek stage")?;
        let mut buf = vec![0; 1024 * 1024];
        let mut bytes = 0;
        loop {
            check(c)?;
            let n = stage.read(&mut buf).map_err(|_| "Cannot read stage")?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > size {
                return Err("Staged output changed".into());
            }
            out.write_all(&buf[..n]).map_err(|_| "Cannot copy output")?;
        }
        out.sync_all().map_err(|_| "Cannot flush output")?;
        if hash_file(out, c)? != (size, digest)
            || identity(&open_handle(dest, false)?)? != identity(out)?
        {
            return Err("Output verification failed".into());
        }
        Ok(value)
    })();
    let stage_ok = remove_owned(&stage_path, &stage);
    let dest_ok = if result.is_err() {
        dest_own.as_ref().is_none_or(|f| remove_owned(dest, f))
    } else {
        true
    };
    match result {
        Ok(v) if stage_ok => Ok(v),
        Ok(_) => Err("Output completed; uncertain staging file retained. Inspect manually.".into()),
        Err(e) if stage_ok && dest_ok => Err(e),
        Err(e) => Err(format!("{e}; uncertain staging/partial output retained")),
    }
}

#[cfg(test)]
mod common_tests {
    use super::*;
    #[test]
    fn foreign_destination_retained() {
        let d = tempfile::tempdir().unwrap();
        let target = d.path().join("new.csv");
        let result = publish_verified(&target, None, |stage| {
            stage.write_all(b"masked").unwrap();
            fs::write(&target, b"FOREIGN").unwrap();
            Ok(((), 6, format!("{:x}", Sha256::digest(b"masked"))))
        });
        assert!(result.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"FOREIGN");
    }
    #[cfg(unix)]
    #[test]
    fn replaced_stage_not_removed() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("stage");
        let own = File::create(&path).unwrap();
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"FOREIGN").unwrap();
        assert!(!remove_owned(&path, &own));
        assert_eq!(fs::read(path).unwrap(), b"FOREIGN");
    }
}
