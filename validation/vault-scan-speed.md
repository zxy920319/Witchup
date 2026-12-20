# Vault scan comparison

The ignored Windows benchmark uses a sibling Witchup-Vault checkout (tested at 48eb3d5), Python and a locally built release Worker. Run against a trusted checkout. It runs the legacy report including its standard installed application, process and GPU inventory. The report, timeline and generated files stay in temporary directories under target. The test only prints timings and checks counts. No session import, content hashing, model scan or online lookup is enabled.

```powershell
cargo build --locked --release -p witchup-file-worker
cargo test --locked --release -p witchup-core --lib vault_speed -- --ignored --nocapture
```

Six rounds alternate order on 50,000 generated 128-byte files in 500 subdirectories under one root. The same files are used for every round. The filesystem cache is not flushed. Each inventory starts with a fresh database. Time excludes process startup for Python and excludes UI rendering and test data generation. Report independent medians in milliseconds.

| Label | Work included |
|---|---|
| old | Python CDrive.collect directory totals |
| list | Quick directory walk including exclusions, directory pins, per-file classification, path construction and batching, without SQLite |
| old_report_ms | Legacy core.scan including its normal host inventory and saving a report |
| full | Existing detailed path with isolated Worker, allocation, identity stamps and SQLite |
| quick | Read-only logical sizes and searchable file rows committed to SQLite |

The legacy report stores directory summaries and selected files. Quick mode stores every included path. Both include work beyond directory traversal, and the extra work differs. Times for these three complete operations include traversal. Do not add columns. No result here measures the time to read a complete system drive or to verify duplicate content.

Quick mode borrows size extraction and bounded parallel enumeration from RustyFiles. Up to four roots feed one database writer. The benchmark uses a single root, so it does not measure parallel speedup. A quick record has no content digest, file identity stamp or allocated size. Detailed mode remains necessary for those. Direct MFT access and volume-wide USN journal replay are outside this implementation.
