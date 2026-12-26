# TableDoctor

**Preview 0.1.0** — [Download the complete source tree (ZIP)](TableDoctor-0.1.0-source.zip). Extract the archive before running the instructions below. The package includes tests and all nested files.


[Русский](README.ru.md)

**Find problems in a CSV or TSV before using it.** TableDoctor performs a local, streaming quality audit of a user-selected table, estimates its encoding and delimiter, shows uneven rows, empty columns, duplicates and type consistency, and can explicitly export a normalized new file. No network service, upload, or modification of the original.

## Native app

Python 3.10+ and Tk are needed for the GUI (included by typical Windows Python installations; Linux may require its distribution's Tk package).

```sh
python gui.py
```

Choose a CSV/TSV file, confirm or auto-detect encoding/delimiter, and whether the first record is a header. Run the audit, browse the overview, column evidence and row-length issues. Reports are aggregate by default: no file path, header text, row values or row hashes. A separate **Private sample** tab requires explicit confirmation to reveal up to 8 rows / 20 columns, with each value shortened to 200 characters. Revealed data remains local and is not included in the exported report. Cancel long operations.

To export a normalized copy, choose an output delimiter, UTF-8 encoding, formula policy and ragged-row policy. TableDoctor re-audits the source and writes a *new* destination only; existing files are never overwritten. No HTML or browser UI.

## CLI (standard library only)

```sh
python tabledoctor.py audit --file input.csv --json
python tabledoctor.py audit --file input.tsv --delimiter tab --encoding utf-8 --no-header
python tabledoctor.py export --file input.csv --output normalized.csv --delimiter comma
```

- Source options: `--encoding auto|utf-8|utf-8-sig|utf-16|utf-16-le|utf-16-be|utf-32|cp1251|cp1252|latin-1`; `--delimiter auto|comma|tab|semicolon|pipe`; `--no-header`; `--max-rows` (default 200,000) and `--max-mib` (default 128).
- `audit --json` emits aggregate JSON to stdout. Only `--preview-values` explicitly adds private sampled data; review before sharing.
- Export options: `--out-delimiter comma|tab|semicolon|pipe`, `--out-encoding utf-8-sig|utf-8`, `--formula escape|preserve`, `--ragged reject|preserve|pad-short`.
- Defaults: quote every output field, CRLF line endings, UTF-8 BOM, prefix apostrophes to possible spreadsheet formulas, reject uneven rows. `pad-short` appends empty cells only; if any row is longer than expected, export is refused. No data is truncated. `preserve` retains existing uneven lengths. Formula `preserve` explicitly retains risky values.

Exit codes: audit `0` complete and no ragged records, `1` incomplete or ragged; export `0` successful copy; `2` argument/input/export errors; `130` keyboard cancellation. Other observations (duplicates, formulas, empty columns, mixed types) do not by themselves change the audit exit code.

## What the evidence means

- Encoding auto-detection recognizes BOMs and checks a bounded UTF-8 sample. Legacy encodings are **not silently guessed**; choose the known encoding manually. The whole scan decodes strictly. Delimiter detection compares candidate row widths in a bounded sample (64 KiB, up to 40 records per candidate); manually confirm when ambiguous. Auto-detected ambiguous/single-column formats require an explicit delimiter before export.
- The first logical record defines the expected width; header is excluded from data statistics unless `--no-header`. Malformed quoting/decoding, a blank first record, limits, and detected source changes mark the audit incomplete. Empty means whitespace-only or empty value; entirely absent columns are listed separately. Duplicate groups count identical data-row SHA-256 digests (field order and raw values), not semantic duplicates; hashes themselves are not reported. Ragged issues include logical record and physical end line, up to 500 entries.
- Type labels (`integer-like`, `decimal-like`, `boolean-like`, `ISO-date-like`, `text-like`) are lexical evidence, not inferred schema. Number-like types share a family; mixed families are flagged. Values are never converted or deduplicated. A spreadsheet might later coerce strings, dates or leading zeros independently.
- Formula-like cells are identified conservatively from leading `=`, `+`, `-`, `@`, full-width counterparts, whitespace/control prefixes and leading tabs/newlines. Negative numbers can be flagged intentionally. Escape mode prefixes an apostrophe and quotes all output fields, but **no CSV export can guarantee how every spreadsheet or importer will interpret data**. Treat untrusted spreadsheet data cautiously and review before opening. This utility never executes formulas. NUL-containing cells are counted; normalized export refuses them rather than silently modifying contents.
- File size, record count, field size (1 MiB) and column count (1,024) limits bound the audit. It processes logical CSV records with standard double-quote rules, not arbitrary spreadsheet formats or every CSV dialect. The export stages a complete new copy, rechecks source metadata, and publishes without overwriting existing files (hard-link publication when available, exclusive-copy fallback on filesystems without links). The latter is not atomic; it attempts to remove its own partial file on failure and reports cleanup problems. Power loss may leave a staging file. No guarantee against concurrent edits or all filesystem changes; close source writers first.

## Ambiguous delimiter safety

If more than one candidate delimiter gives a consistently multi-column sample, the tool requires an explicit source delimiter before masking/splitting/export as appropriate. A wrong delimiter can turn quoted multiline cells into additional records; a larger sample-record count is not proof of the correct dialect. Choose the actual source delimiter and repeat inspection/preview.

## Tests

```sh
python -m unittest discover -s tests -v
```

33 tests: Linux/Python 3.12 **32 passed**, one real native-window smoke test skipped (cloud has no display). Real CLI and synthetic table fixtures verify encodings/delimiters, CSV quoting and multiline fields, row lengths, duplicates, privacy, formula escaping, ragged policies, new-file-only export, cancellation and source-change handling. Windows/macOS and GUI rendering have not been verified here; CI matrix included.

MIT license.

**Windows UI QA:** hidden Tk 9.0 window creation and natural size check passed after layout adjustment (1015×842 → 945×710). The window has not been visually inspected on screen.
