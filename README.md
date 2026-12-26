# TableDoctor 0.2.0 — Rust native port
[Русский](README.ru.md)
Local CSV/TSV quality audit: format evidence, uneven record lengths, duplicates, empty/absent columns, type-like evidence, formula and NUL warnings. Native egui desktop + CLI; no Python runtime, network, uploads, input modification or formula execution. Rust stable/Cargo; dependencies at build time, offline runtime.
```sh
cargo run
cargo run --no-default-features -- audit --file input.csv --json
cargo run --no-default-features -- audit --file input.tsv --delimiter tab --encoding utf-8 --no-header
cargo run --no-default-features -- export --file input.csv --output normalized.csv --delimiter comma
cargo test --no-default-features --locked
```
GUI: choose file/format/header and audit in background, overview/columns/row-length issues. Explicit private sample up to 8 rows / 20 cols / 200 chars per value; not included in aggregate report (no paths, headers, values, row hashes). --preview-values opt-in CLI. Cancellation GUI / Ctrl-C. Type evidence: integer-like, decimal-like, boolean-like, ISO-date-like, text-like; no coercion. Duplicate hashes internal length-prefixed UTF-8 values, no values/hashes in report. Mixed type families combine integers/decimals as number-like. Empty vs absent distinguished. Quoted multiline strict parser, malformed/ragged/limits noted; explicit known encoding recommended, bad decode fails closed before audit. UTF BOM/UTF-8 auto, explicit UTF16 LE/BE, UTF32, CP1251, CP1252, Latin1. Delimiter candidates from first logical records; multiple plausible or low confidence creates note, export requires explicit selection.

Export options --out-delimiter comma|tab|semicolon|pipe, --out-encoding utf-8-sig|utf-8, --formula escape|preserve, --ragged reject|preserve|pad-short. Default UTF-8 BOM quote-all CRLF apostrophe escaping, ragged rejected. Pad-short only appends empties, long row refuses, preserve retains shape. NUL, incomplete audit, ambiguous auto format block export. Re-audit and compare metadata and internal decoded source digest, stage, write new destination exclusively, verify output bytes/hash. Formula mitigation not universal sanitizer. Non-atomic copy; retained open handles check identity before best-effort cleanup, uncertain/foreign paths never intentionally removed. Failed/cancelled operations may leave partial/staging files; stable trusted destinations required.

Native limits: --max-mib 1–128 (harder bound than old Python 1–1024 because decoded text lives in memory), --max-rows default 200k max 1M, 1024 columns, 1 MiB parsed field, 16 MiB encoded record, 512 MiB output. CLI 0 complete nonragged audit or export, 1 incomplete/ragged audit, 2 error, 130 cancellation. MIT. Synthetic Linux core and CLI tests; real desktop/Windows/macOS unverified.

Verified Linux: 33/33 synthetic core and CLI checks passed (including foreign-file preservation). Representative original Python CLI JSON parity verified except version.

In this native reader, format scoring uses the first 40 logical records from the bounded decoded text; sample_bytes reports the bytes decoded, not a 64 KiB prefix.

Default egui GUI feature passed Linux cargo check; live desktop interaction remains unverified.

**Native 0.2.0 migration**: the prior Python 0.1.0 implementation remains available for rollback. The new build does not use Python at runtime. Windows runtime and visual GUI testing remain unverified.

[Native 0.2.0 source archive](TableDoctor-0.2.0-native-source.zip)
