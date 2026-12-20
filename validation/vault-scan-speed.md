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

At 3eabe66, run the following after building the release Worker as above. The current version of this test also reads the volume journal as described below.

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

## WI-022 optional NTFS journal

Only run these ignored tests with permission to process volume-wide **nameless** USN metadata on the volumes hosting target and the Windows temporary directory. They do not create or reset a journal. Use Windows NTFS with an existing readable journal, and build the release Worker as above.

```powershell
cargo test --locked --release -p witchup-core --lib reopen_process -- --ignored --nocapture
cargo test --locked --release -p witchup-core --lib restart_speed -- --ignored --nocapture
```

The first test launches separate processes with fresh grants and database recovery. It checks Unicode, hard links, private exclusions, directory changes, cancellation, a simulated journal replacement, damaged manifest and a changed exclusion. The second runs six rounds with two independent databases on the same fixture as above. It alternates which mode runs first. It times grant creation through scan completion, excluding generation, application startup and verification. Every phase compares the changes against ordinary quick mode and the complete path and size list against a third fresh inventory. Medians in milliseconds on the same Windows machine follow.

| Phase | Ordinary quick | Journal enabled | Directories listed with journal |
|---|---:|---:|---:|
| First | 111.81 | 158.39 | 501 |
| Unchanged | 156.72 | 129.66 | 0 |
| Changed | 158.37 | 121.39 | 7 |

The first run also builds a file reference map. On subsequent scans, directory handles are still opened to verify identity and access, and SQLite still writes a separate inventory. Zero listings does not imply zero I/O. Large or busy volumes, antivirus and cache state may change the result. No raw MFT access was tested.

The native confirmation applies to one quick scan of one root. Declining it keeps the ordinary quick walk. A journal gap or replaced journal discards the reuse candidate. An unsupported volume, reparse point, offline entry, invalid record, excessive replay or concurrent change can cause a rollback to the scoped walker. There is no background reader. The private-name and classification rules form part of the checkpoint format. Bump the journal seal version when those rules change.
