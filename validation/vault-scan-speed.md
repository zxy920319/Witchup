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

## WI-022 scoped fallback

Run the following after building the release Worker as above.

```powershell
cargo test --locked --release -p witchup-core --lib restart_speed -- --ignored --nocapture
```

Three rounds use a fresh database each and reopen the same state with a new grant for each phase. This simulates reopening the index in one process. It excludes process startup and UI time. Each phase checks the sorted paths and logical sizes against another fresh inventory outside the timer. The changed phase resizes one file, deletes one, adds one, moves one and renames a directory containing 100 files. Expected changes are 102 added paths, 102 removed paths and one resize.

Windows release medians in ms on one machine, 50,000 generated files, warm filesystem caches allowed. The baseline uses 4e6279f with the same test harness. Separate runs recreate the same fixture. These small samples are indicative.

| Phase | Baseline | Directory prefix reuse and fewer SQLite lookups | Directories listed in both |
|---|---:|---:|---:|
| First | 118.17 | 110.73 | 501 |
| Unchanged | 183.95 | 153.78 | 501 |
| Changed | 189.00 | 155.29 | 501 |

The directory count follows from the full walk of one root and 500 children. No directories are skipped. The previous complete index still supplies comparison data only.

Reviewed RustyFiles [mft.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/mft.rs), [usn.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/usn.rs) and [indexer.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/indexer.rs). Raw MFT needs privileged volume access. Unprivileged journal reads still return records outside the selected roots before parent IDs can be filtered. Neither is used under directory-only grants. A directory timestamp alone cannot establish that child file sizes stayed unchanged.
