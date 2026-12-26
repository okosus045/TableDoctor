mod common;
mod decode;
use common::*;
pub use common::{formula_risky, DELIMITERS, ENCODINGS};
use regex::Regex;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Write,
    path::Path,
    sync::{atomic::AtomicBool, OnceLock},
};
pub type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Options {
    pub encoding: String,
    pub delimiter: String,
    pub header: bool,
    pub max_rows: usize,
    pub max_mib: u64,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            encoding: "auto".into(),
            delimiter: "auto".into(),
            header: true,
            max_rows: 200_000,
            max_mib: 128,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOptions {
    pub delimiter: String,
    pub encoding: String,
    pub formula: String,
    pub ragged: String,
}
impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            delimiter: "comma".into(),
            encoding: "utf-8-sig".into(),
            formula: "escape".into(),
            ragged: "reject".into(),
        }
    }
}
#[derive(Clone, Debug)]
pub struct Audit {
    pub report: Value,
    signature: Signature,
    source_digest: String,
    pub options: Options,
}
fn valid_date(s: &str) -> bool {
    if s.len() != 10
        || s.as_bytes()[4] != b'-'
        || s.as_bytes()[7] != b'-'
        || !s
            .bytes()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return false;
    }
    let y = s[..4].parse::<u32>().unwrap_or(0);
    let m = s[5..7].parse::<u32>().unwrap_or(0);
    let d = s[8..].parse::<u32>().unwrap_or(0);
    if y == 0 || m == 0 || m > 12 || d == 0 {
        return false;
    }
    let days = match m {
        2 => {
            if y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) {
                29
            } else {
                28
            }
        }
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    d <= days
}
pub fn cell_type(v: &str) -> &'static str {
    let s = v.trim();
    if s.is_empty() {
        return "empty";
    }
    if s.eq_ignore_ascii_case("true") || s.eq_ignore_ascii_case("false") {
        return "boolean-like";
    }
    static INT: OnceLock<Regex> = OnceLock::new();
    static DEC: OnceLock<Regex> = OnceLock::new();
    if INT
        .get_or_init(|| Regex::new(r"^[+-]?[0-9]+$").unwrap())
        .is_match(s)
    {
        return "integer-like";
    }
    if DEC
        .get_or_init(|| {
            Regex::new(r"^[+-]?(?:[0-9]+(?:\.[0-9]*)?|\.[0-9]+)(?:[eE][+-]?[0-9]+)?$").unwrap()
        })
        .is_match(s)
    {
        return "decimal-like";
    }
    if valid_date(s) {
        return "ISO-date-like";
    }
    "text-like"
}
pub fn row_digest(row: &[String]) -> [u8; 32] {
    let mut h = Sha256::new();
    for v in row {
        h.update((v.len() as u64).to_be_bytes());
        h.update(v.as_bytes());
    }
    h.finalize().into()
}
fn validate(o: &Options) -> Result<()> {
    if !ENCODINGS.contains(&o.encoding.as_str())
        || !(1..=1_000_000).contains(&o.max_rows)
        || !(1..=128).contains(&o.max_mib)
    {
        return Err("Invalid options; byte limit must be 1–128 MiB".into());
    }
    if o.delimiter != "auto" {
        delim(&o.delimiter)?;
    }
    Ok(())
}
fn format(
    text: &str,
    encoding: &str,
    source_bytes: u64,
    o: &Options,
    c: Option<&AtomicBool>,
) -> Result<Value> {
    let cs = candidates(text, c)?;
    let mut notes = vec![];
    let mut chosen = o.delimiter.clone();
    if chosen == "auto" {
        let mut eligible = DELIMITERS
            .iter()
            .filter_map(|(name, _)| {
                cs.get(*name)
                    .filter(|v| v.modal_columns > 1)
                    .map(|v| (*name, v))
            })
            .collect::<Vec<_>>();
        eligible.sort_by(|a, b| {
            b.1.matching_rows
                .cmp(&a.1.matching_rows)
                .then_with(|| b.1.consistency.total_cmp(&a.1.consistency))
                .then_with(|| b.1.modal_columns.cmp(&a.1.modal_columns))
        });
        if eligible.is_empty() {
            chosen = "comma".into();
            notes.push("No multi-column delimiter found in sample; defaulting to comma. Select delimiter if needed.".to_string());
        } else {
            chosen = eligible[0].0.into();
            if eligible.iter().filter(|x| x.1.consistency >= 0.9).count() > 1 {
                notes.push("Multiple plausible delimiters in sample; choose the source delimiter explicitly before export.".into());
            }
            if eligible.len() > 1
                && eligible[0].1.matching_rows == eligible[1].1.matching_rows
                && eligible[0].1.consistency == eligible[1].1.consistency
            {
                notes.push("Multiple plausible delimiters in sample; manually confirm the chosen format before export.".into());
            }
            if eligible[0].1.matching_rows < 2 {
                notes.push(
                    "Only one multi-column sample record; delimiter confidence is limited.".into(),
                );
            }
        }
    }
    let evidence = if o.encoding != "auto" {
        "User-selected encoding."
    } else if encoding == "utf-8" {
        "Sample decodes as UTF-8 (not proof of intended encoding)."
    } else {
        "Byte-order mark"
    };
    Ok(
        json!({"encoding":encoding,"encoding_evidence":evidence,"delimiter":chosen,"delimiter_requested":o.delimiter,"delimiter_candidates":cs,"notes":notes,"sample_bytes":source_bytes,"source_bytes":source_bytes}),
    )
}
#[derive(Default)]
struct Column {
    empty: usize,
    absent: usize,
    nonempty: usize,
    types: BTreeMap<String, usize>,
    formula: usize,
}
pub fn audit(path: &Path, o: &Options, c: Option<&AtomicBool>) -> Result<Audit> {
    validate(o)?;
    let (text, encoding, signature, source_bytes) =
        read_source(path, &o.encoding, o.max_mib * 1024 * 1024, c)?;
    let fmt = format(&text, &encoding, source_bytes, o, c)?;
    let delimiter = fmt["delimiter"].as_str().ok_or("Missing format")?;
    let mut n = 0usize;
    let mut data = 0;
    let mut width = 0;
    let mut ragged = 0;
    let mut short = 0;
    let mut long = 0;
    let mut length_errors = vec![];
    let mut duplicates = 0;
    let mut groups = 0;
    let mut seen = HashMap::<[u8; 32], usize>::new();
    let mut formula = 0;
    let mut header_formula = 0;
    let mut nul = 0;
    let mut columns = vec![];
    let mut errors = vec![];
    let mut last_line = 0;
    let parsed = records(&text, delim(delimiter)?, None, c, |row, line| {
        check(c)?;
        last_line = line;
        if n >= o.max_rows {
            errors.push(json!({"code":"row-limit","record":n+1,"message":"Row limit reached; audit is incomplete."}));
            return Err("stop audit".into());
        }
        n += 1;
        if n == 1 {
            width = row.len();
            if width == 0 {
                errors.push(json!({"code":"empty-first-record","record":n,"message":"First record is blank. Expected column width cannot be established."}));
                return Err("stop audit".into());
            }
            columns = (0..width).map(|_| Column::default()).collect();
        }
        let f = row.iter().filter(|v| formula_risky(v)).count();
        formula += f;
        nul += row.iter().filter(|v| v.contains('\0')).count();
        if o.header && n == 1 {
            header_formula = f;
            return Ok(());
        }
        data += 1;
        if row.len() != width {
            ragged += 1;
            if row.len() < width {
                short += 1;
            } else {
                long += 1;
            }
            if length_errors.len() < 500 {
                length_errors.push(json!({"record":n,"physical_line_end":line,"expected":width,"actual":row.len()}));
            }
        }
        let prior = seen.entry(row_digest(&row)).or_default();
        if *prior > 0 {
            duplicates += 1;
        }
        if *prior == 1 {
            groups += 1;
        }
        *prior += 1;
        for (i, col) in columns.iter_mut().enumerate() {
            if let Some(v) = row.get(i) {
                let kind = cell_type(v);
                if kind == "empty" {
                    col.empty += 1;
                } else {
                    col.nonempty += 1;
                    *col.types.entry(kind.into()).or_insert(0) += 1;
                }
                if formula_risky(v) {
                    col.formula += 1;
                }
            } else {
                col.absent += 1;
            }
        }
        Ok(())
    });
    if let Err(e) = parsed {
        check(c)?;
        if e != "stop audit" {
            errors.push(json!({"code":if e.contains("1,024"){"column-limit"}else{"csv-syntax"},"physical_line_end":last_line+1,"message":"CSV parser rejected quoting/field length; audit is incomplete."}));
        }
    }
    if metadata(path).is_err() || metadata(path).is_ok_and(|m| sig(&m) != signature) {
        errors.push(
            json!({"code":"source-changed","message":"Source file changed during audit; retry."}),
        );
    }
    if n == 0 {
        errors.push(json!({"code":"empty-file","message":"No records to audit."}));
    }
    let mut empty_cols = vec![];
    let mut absent_cols = vec![];
    let mut mixed_cols = vec![];
    let columns=columns.into_iter().enumerate().map(|(i,col)|{let i=i+1;let families=col.types.keys().map(|k|if matches!(k.as_str(),"integer-like"|"decimal-like"){"number-like"}else{k.as_str()}).collect::<HashSet<_>>();let mixed=families.len()>1;let empty=data>0&&col.nonempty==0&&col.empty>0;let absent=data>0&&col.absent==data;if mixed{mixed_cols.push(i);}if empty{empty_cols.push(i);}if absent{absent_cols.push(i);}json!({"column":i,"empty":col.empty,"absent":col.absent,"nonempty":col.nonempty,"types":col.types,"formula_risk":col.formula,"mixed_type_families":mixed,"all_observed_empty":empty,"all_data_absent":absent})}).collect::<Vec<_>>();
    let report = json!({"version":"0.2.0","format":fmt,"header":o.header,"complete":errors.is_empty(),"records":n,"data_rows":data,"expected_columns":width,"ragged_records":ragged,"short_records":short,"long_records":long,"row_length_issues":length_errors,"row_length_issues_truncated":ragged>length_errors.len(),"duplicate_occurrences":duplicates,"duplicate_groups":groups,"columns":columns,"empty_columns":empty_cols,"absent_columns":absent_cols,"mixed_type_columns":mixed_cols,"formula_risk_cells":formula,"formula_risk_header_cells":header_formula,"nul_cells":nul,"errors":errors});
    Ok(Audit {
        report,
        signature,
        source_digest: format!("{:x}", Sha256::digest(text.as_bytes())),
        options: o.clone(),
    })
}
pub fn preview_values(path: &Path, a: &Audit, c: Option<&AtomicBool>) -> Result<Vec<Vec<String>>> {
    let encoding = a.report["format"]["encoding"]
        .as_str()
        .ok_or("Missing encoding")?;
    let delimiter = a.report["format"]["delimiter"]
        .as_str()
        .ok_or("Missing delimiter")?;
    let (text, _, signature, _) = read_source(path, encoding, a.options.max_mib * 1024 * 1024, c)?;
    if signature != a.signature
        || format!("{:x}", Sha256::digest(text.as_bytes())) != a.source_digest
    {
        return Err("Source changed; audit again".into());
    }
    let mut rows = vec![];
    records(&text, delim(delimiter)?, Some(8), c, |row, _| {
        rows.push(
            row.into_iter()
                .take(20)
                .map(|v| {
                    let s = v.chars().take(200).collect::<String>();
                    if v.chars().count() > 200 {
                        s + "…"
                    } else {
                        s
                    }
                })
                .collect(),
        );
        Ok(())
    })?;
    Ok(rows)
}
pub fn safe_export(
    source: &Path,
    dest: &Path,
    o: &Options,
    p: &ExportOptions,
    expected: Option<&Audit>,
    c: Option<&AtomicBool>,
) -> Result<Value> {
    delim(&p.delimiter)?;
    if !matches!(p.encoding.as_str(), "utf-8" | "utf-8-sig")
        || !matches!(p.formula.as_str(), "escape" | "preserve")
        || !matches!(p.ragged.as_str(), "reject" | "preserve" | "pad-short")
    {
        return Err("Unsupported export policy".into());
    }
    let a = audit(source, o, c)?;
    if let Some(e) = expected {
        if e.signature != a.signature || e.source_digest != a.source_digest || e.options != *o {
            return Err("Source changed; audit again".into());
        }
    }
    let r = &a.report;
    if r["complete"] != true {
        return Err(
            "Audit incomplete; export refused. Fix encoding/CSV syntax/limits first.".into(),
        );
    }
    let num = |key: &str| r[key].as_u64().unwrap_or(0) as usize;
    if num("nul_cells") > 0 {
        return Err("NUL bytes detected in cells; normalized export refused".into());
    }
    if o.delimiter == "auto"
        && r["format"]["notes"]
            .as_array()
            .is_some_and(|x| !x.is_empty())
    {
        return Err("Delimiter detection had limited confidence; choose source delimiter explicitly before export.".into());
    }
    if num("ragged_records") > 0 && p.ragged == "reject" {
        return Err("Ragged rows detected. Choose explicit preserve or pad-short policy.".into());
    }
    if p.ragged == "pad-short" && num("long_records") > 0 {
        return Err("Long rows cannot be padded safely. No values are ever truncated.".into());
    }
    publish_verified(dest, c, |file| {
        let encoding = r["format"]["encoding"].as_str().ok_or("Missing encoding")?;
        let input_delim = r["format"]["delimiter"]
            .as_str()
            .ok_or("Missing delimiter")?;
        let (text, _, signature, _) = read_source(source, encoding, o.max_mib * 1024 * 1024, c)?;
        if signature != a.signature
            || format!("{:x}", Sha256::digest(text.as_bytes())) != a.source_digest
        {
            return Err("Source changed during export preflight".into());
        }
        let mut written = 0usize;
        let mut escaped = 0;
        let mut padded = 0;
        let mut size = 0u64;
        let mut hash = Sha256::new();
        let mut add = |bytes: &[u8]| -> Result<()> {
            size += bytes.len() as u64;
            if size > MAX_TOTAL {
                return Err("Output exceeds 512 MiB".into());
            }
            hash.update(bytes);
            file.write_all(bytes)
                .map_err(|_| "Cannot write output".into())
        };
        if p.encoding == "utf-8-sig" {
            add(&[0xef, 0xbb, 0xbf])?;
        }
        records(&text, delim(input_delim)?, None, c, |mut row, _| {
            check(c)?;
            written += 1;
            if written > num("records") {
                return Err("Source shape changed".into());
            }
            if p.ragged == "pad-short" {
                if row.len() > num("expected_columns") {
                    return Err("Long row cannot be padded".into());
                }
                if row.len() < num("expected_columns") {
                    padded += 1;
                    row.resize(num("expected_columns"), String::new());
                }
            }
            if p.ragged == "reject" && row.len() != num("expected_columns") {
                return Err("Ragged row detected".into());
            }
            let (bytes, flags) = serialize(&row, delim(&p.delimiter)?, p.formula == "escape")?;
            if p.formula == "escape" {
                escaped += flags;
            }
            add(&bytes)
        })?;
        if written != num("records") || sig(&metadata(source)?) != signature {
            return Err("Source changed while exporting; no output published".into());
        }
        let result = json!({"records_written":written,"formula_policy":p.formula,"formula_cells_escaped":escaped,"formula_risk_cells_detected":num("formula_risk_cells"),"ragged_policy":p.ragged,"rows_padded":padded,"output_encoding":p.encoding,"output_delimiter":p.delimiter,"note":if p.formula=="escape"{"Apostrophe escaping is a mitigation, not a guarantee of spreadsheet behavior."}else{"Formula-like cells were preserved, not made safe for spreadsheets."}});
        Ok((result, size, format!("{:x}", hash.finalize())))
    })
}
pub fn save_report(dest: &Path, r: &Value) -> Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(dest)
        .map_err(|_| "Cannot create new report")?;
    serde_json::to_writer_pretty(&mut f, r).map_err(|_| "Cannot write report")?;
    f.write_all(b"\n").map_err(|_| "Cannot write report".into())
}
