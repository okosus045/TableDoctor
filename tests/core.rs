use std::{fs, path::PathBuf, sync::atomic::AtomicBool};
use tabledoctor::*;
struct Fixture {
    _d: tempfile::TempDir,
    p: PathBuf,
    out: PathBuf,
}
impl Fixture {
    fn new(text: &str) -> Self {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("table.csv");
        let out = d.path().join("normal.csv");
        fs::write(&p, text).unwrap();
        Self { _d: d, p, out }
    }
    fn audit(&self) -> Audit {
        audit(&self.p, &opts(), None).unwrap()
    }
    fn export(&self, p: &ExportOptions) -> serde_json::Value {
        safe_export(&self.p, &self.out, &opts(), p, None, None).unwrap()
    }
}
fn opts() -> Options {
    Options {
        delimiter: "comma".into(),
        ..Options::default()
    }
}
#[test]
fn quality() {
    let f = Fixture::new("PRIVATE_HEADER,b,c\nPRIVATE,1,\nPRIVATE,1,\nX,true,\n");
    let r = f.audit().report;
    assert_eq!(r["duplicate_occurrences"], 1);
    assert_eq!(r["duplicate_groups"], 1);
    assert_eq!(r["empty_columns"], serde_json::json!([3]));
    assert_eq!(r["mixed_type_columns"], serde_json::json!([2]));
    assert!(!r.to_string().contains("PRIVATE"));
}
#[test]
fn tsv() {
    let f = Fixture::new("a\tb\nx\ty\n");
    assert_eq!(
        audit(&f.p, &Options::default(), None).unwrap().report["format"]["delimiter"],
        "tab"
    );
}
#[test]
fn decimal_comma() {
    let f = Fixture::new("a;b\nx;1,2\ny;3,4\n");
    assert_eq!(
        audit(&f.p, &Options::default(), None).unwrap().report["format"]["delimiter"],
        "semicolon"
    );
}
#[test]
fn utf8_bom() {
    let f = Fixture::new("");
    fs::write(&f.p, b"\xef\xbb\xbfa,b\nx,y\n").unwrap();
    assert_eq!(f.audit().report["format"]["encoding"], "utf-8-sig");
}
#[test]
fn utf16() {
    let f = Fixture::new("");
    let mut raw = vec![0xff, 0xfe];
    for x in "a,b\nx,y\n".encode_utf16() {
        raw.extend(x.to_le_bytes());
    }
    fs::write(&f.p, raw).unwrap();
    assert_eq!(f.audit().report["format"]["encoding"], "utf-16");
}
#[test]
fn legacy() {
    let f = Fixture::new("");
    fs::write(&f.p, b"a,b\n\xff,1\n").unwrap();
    assert!(audit(&f.p, &opts(), None).is_err());
    assert!(audit(
        &f.p,
        &Options {
            encoding: "cp1251".into(),
            ..opts()
        },
        None
    )
    .is_ok());
}
#[test]
fn bomless() {
    let f = Fixture::new("");
    let mut raw = vec![];
    for x in "a,b\nx,y\n".encode_utf16() {
        raw.extend(x.to_le_bytes());
    }
    fs::write(&f.p, raw).unwrap();
    assert!(audit(&f.p, &opts(), None).is_err());
    assert!(audit(
        &f.p,
        &Options {
            encoding: "utf-16-le".into(),
            ..opts()
        },
        None
    )
    .is_ok());
}
#[test]
fn invalid_decode() {
    let f = Fixture::new("");
    let mut raw = b"a,b\n".to_vec();
    for _ in 0..20000 {
        raw.extend(b"x,y\n");
    }
    raw.push(255);
    fs::write(&f.p, raw).unwrap();
    assert!(audit(&f.p, &opts(), None).is_err());
}
#[test]
fn ragged() {
    let f = Fixture::new("a,b\n\"x\ny\"\nz,w,q\n");
    let r = f.audit().report;
    assert_eq!(r["ragged_records"], 2);
    assert_eq!(r["row_length_issues"][0]["physical_line_end"], 3);
}
#[test]
fn absent() {
    let f = Fixture::new("a,b\nx\ny\n");
    assert_eq!(f.audit().report["absent_columns"], serde_json::json!([2]));
}
#[test]
fn malformed() {
    let f = Fixture::new("a,b\n1,\"bad\n");
    assert_eq!(f.audit().report["complete"], false);
}
#[test]
fn types() {
    for (v, k) in [
        ("true", "boolean-like"),
        ("001", "integer-like"),
        ("-1.2e3", "decimal-like"),
        ("2024-02-29", "ISO-date-like"),
        ("2023-02-29", "text-like"),
        (" ", "empty"),
    ] {
        assert_eq!(cell_type(v), k);
    }
}
#[test]
fn digest_boundary() {
    assert_ne!(
        row_digest(&["ab".into(), "c".into()]),
        row_digest(&["a".into(), "bc".into()])
    );
    assert_ne!(row_digest(&[]), row_digest(&["".into()]));
}
#[test]
fn formula() {
    for v in ["=x", "+x", "-2", "@x", "\u{200b}＝x", "\tfoo"] {
        assert!(formula_risky(v));
    }
    assert!(!formula_risky("ordinary"));
}
#[test]
fn escape() {
    let f = Fixture::new("=a,b\n@x,1\n");
    let r = f.export(&ExportOptions::default());
    assert_eq!(r["formula_cells_escaped"], 2);
    let out = fs::read_to_string(f.out).unwrap();
    assert!(out.contains("'=a"));
    assert!(out.contains("'@x"));
}
#[test]
fn preserve() {
    let f = Fixture::new("a,b\n=x,1\n");
    let r = f.export(&ExportOptions {
        formula: "preserve".into(),
        ..ExportOptions::default()
    });
    assert_eq!(r["formula_cells_escaped"], 0);
    assert!(!fs::read_to_string(f.out).unwrap().contains("'=x"));
}
#[test]
fn reject_ragged() {
    let f = Fixture::new("a,b\nx\n");
    assert!(safe_export(&f.p, &f.out, &opts(), &ExportOptions::default(), None, None).is_err());
    assert!(!f.out.exists());
}
#[test]
fn pad_short() {
    let f = Fixture::new("a,b\nx\n");
    let r = f.export(&ExportOptions {
        ragged: "pad-short".into(),
        ..ExportOptions::default()
    });
    assert_eq!(r["rows_padded"], 1);
    assert!(fs::read_to_string(f.out).unwrap().contains("\"x\",\"\""));
}
#[test]
fn long_refuses() {
    let f = Fixture::new("a,b\nx,y,z\n");
    assert!(safe_export(
        &f.p,
        &f.out,
        &opts(),
        &ExportOptions {
            ragged: "pad-short".into(),
            ..ExportOptions::default()
        },
        None,
        None
    )
    .is_err());
}
#[test]
fn preserve_shape() {
    let f = Fixture::new("a,b\nx\ny,z,q\n");
    f.export(&ExportOptions {
        ragged: "preserve".into(),
        ..ExportOptions::default()
    });
    assert!(fs::read_to_string(f.out)
        .unwrap()
        .contains("\"y\",\"z\",\"q\""));
}
#[test]
fn existing() {
    let f = Fixture::new("a,b\nx,y\n");
    fs::write(&f.out, b"keep").unwrap();
    assert!(safe_export(&f.p, &f.out, &opts(), &ExportOptions::default(), None, None).is_err());
    assert_eq!(fs::read(&f.out).unwrap(), b"keep");
    assert!(safe_export(&f.p, &f.p, &opts(), &ExportOptions::default(), None, None).is_err());
}
#[test]
fn auto_uncertainty() {
    let f = Fixture::new("a\nx\n");
    assert!(safe_export(
        &f.p,
        &f.out,
        &Options::default(),
        &ExportOptions::default(),
        None,
        None
    )
    .is_err());
}
#[test]
fn ambiguous() {
    let f=Fixture::new("name;label,secret\nalice,\"PRIVATE_ONE;part1\nPRIVATE_TWO;part2\"\nbob,\"PRIVATE_THREE;part3\nPRIVATE_FOUR;part4\"\n");
    let r = audit(&f.p, &Options::default(), None).unwrap().report;
    assert!(r["format"]["notes"]
        .to_string()
        .contains("Multiple plausible"));
    assert!(safe_export(
        &f.p,
        &f.out,
        &Options::default(),
        &ExportOptions::default(),
        None,
        None
    )
    .is_err());
}
#[test]
fn nul() {
    let f = Fixture::new("a,b\nx,\0\n");
    let o = Options {
        encoding: "utf-8".into(),
        ..opts()
    };
    assert_eq!(audit(&f.p, &o, None).unwrap().report["nul_cells"], 1);
    assert!(safe_export(&f.p, &f.out, &o, &ExportOptions::default(), None, None).is_err());
}
#[test]
fn limit() {
    let f = Fixture::new("a,b\nx,y\n");
    let o = Options {
        max_rows: 1,
        ..opts()
    };
    assert_eq!(audit(&f.p, &o, None).unwrap().report["complete"], false);
    assert!(safe_export(&f.p, &f.out, &o, &ExportOptions::default(), None, None).is_err());
}
#[test]
fn no_header() {
    let f = Fixture::new("a,b\nx,y\n");
    assert_eq!(
        audit(
            &f.p,
            &Options {
                header: false,
                ..opts()
            },
            None
        )
        .unwrap()
        .report["data_rows"],
        2
    );
}
#[test]
fn cancel() {
    let f = Fixture::new("a,b\nx,y\n");
    let c = AtomicBool::new(true);
    assert!(audit(&f.p, &opts(), Some(&c)).is_err());
}
#[test]
fn stale() {
    let f = Fixture::new("a,b\nx,y\n");
    let a = f.audit();
    fs::write(&f.p, b"a,b\nx,changed\n").unwrap();
    assert!(safe_export(
        &f.p,
        &f.out,
        &opts(),
        &ExportOptions::default(),
        Some(&a),
        None
    )
    .is_err());
}
#[test]
fn private_sample() {
    let f = Fixture::new("PRIVATE_HEADER,b\nPRIVATE_VALUE,y\n");
    let a = f.audit();
    assert!(!a.report.to_string().contains("PRIVATE"));
    assert_eq!(
        preview_values(&f.p, &a, None).unwrap()[1][0],
        "PRIVATE_VALUE"
    );
}
#[test]
fn cli() {
    let f = Fixture::new("a,b\nPRIVATE,y\n");
    let bin = env!("CARGO_BIN_EXE_tabledoctor");
    let out = std::process::Command::new(bin)
        .args(["audit", "--file", f.p.to_str().unwrap(), "--json"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!String::from_utf8_lossy(&out.stdout).contains("PRIVATE"));
    let out = std::process::Command::new(bin)
        .args([
            "export",
            "--file",
            f.p.to_str().unwrap(),
            "--output",
            f.out.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn empty() {
    let f = Fixture::new("");
    assert_eq!(f.audit().report["complete"], false);
}
