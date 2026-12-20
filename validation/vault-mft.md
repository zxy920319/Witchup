# WI-024 · Optional NTFS file layout experiment

Use ordinary quick inventory by default. On the tested drive the separate metadata pass took longer overall. Signed WuMode Preview 0.1.10 packages include the optional helper. Rehearsal packages omit it.

## Desktop cache update (unverified)

A confirmed MFT request first tries the latest published quick inventory for the same scope. The local manifest contains directory names, directory and file references, counts, sizes and a USN cursor. Large manifests use zlib with a 64 MiB storage limit and a 192 MiB decoded limit. A new seal version invalidates older manifests. No raw MFT records or whole-volume layout pages are stored.

A valid cache avoids launching the elevated helper. Every directory is still opened with the current user token. Unchanged directories contribute their in-memory totals and copy their inventory rows in SQLite. Changed file references invalidate all cached parents, including hard links. Directories with skipped links, offline entries or failed child opens must be listed again. Partial scans can seed reuse but cannot supply a historical comparison baseline.

A cold scan can seed the same cache from the Windows layout projection. The helper is bounded to 1536 one-MiB pages and four million names. Ambiguous attributes require ordinary enumeration. The raw reader from the separate D drive experiment remains excluded because its offline counts differed. Journal gaps, concurrent changes and oversized snapshots can still force full scans. The comparison command below does not exercise desktop cache reuse.

## Reproduce

On Windows x64, build the local comparison tool and explicitly select a fixed NTFS drive. Substitute a drive letter only after obtaining consent for **all metadata on that volume**, including names under private and inaccessible directories. The command below uses E as an example.

```powershell
cargo build --locked --release -p witchup-core --bin WuMode-MFT
.\target\release\WuMode-MFT.exe --compare E
```

Run from a normal terminal. Check the path and publisher in UAC and the drive in the second dialog. Decline either prompt to stop the comparison. The helper uses [FSCTL_QUERY_FILE_LAYOUT](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/ntifs/ns-ntifs-_query_file_layout_input) with names, stream sizes and basic information. This is a Windows projection of NTFS metadata. No raw sector or resident file content parser is used. RustyFiles [mft.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/mft.rs) informed the parent-reference grouping and separate process design. No upstream source was copied.

The elevated process opens the selected volume for reading only. A single local pipe transfers bounded pages to its verified peer. The receiving process temporarily sees whole-volume metadata. A directory grant alone must never start this path. Parent directory pins, access checks, exclusion rules and ordinary fallback stay in the normal process. Root entries, hard links, recent writes, special attributes and unsupported sizes may require directory enumeration. No persistent service or journal configuration changes are involved.

The comparison hashes each included relative path in memory and compares sorted path hashes and logical sizes, access error counts, links and offline entries. Only aggregate counts and timings are printed. It does not open a database. Any mismatch or change signal makes the comparison fail. The desktop rolls back a failed candidate before starting its ordinary walk. With a journal, it can first discard changed directories. Without one it uses a temporary subtree change signal without names. An unavailable signal prevents reuse.

## E drive observations

Local fixed NTFS volume, inactive journal (Windows 1179). The first complete comparison found one differing size. A separate ordinary, metadata-only check found a zero-length directory entry with a nonzero file attribute size and different timestamp. Quick mode now rechecks zero sizes under a pinned parent with attribute access only. Prior quick journal manifests are invalidated once.

The last run compared 28,025 files, including 1,511 directories served from the table. Both sides reported one access error, no links and no offline entries. All compared paths and sizes matched. A change notification was pending at the final test check, so the benchmark exited unsuccessfully. This is a timing observation, not a validated stable snapshot.

| Timed work | ms |
| --- | ---: |
| Volume metadata read, transfer, decode and reconciliation | 108 |
| Ordinary-user walk with table | 61 |
| Combined | 169 |
| Ordinary quick walk without table | 104 |

These times exclude application and helper startup, manual approval, rendering and SQLite. The table walk ran first. Cache state was uncontrolled. The results are specific to this drive. The tool does not report volume-wide completeness when folders are inaccessible. The subsequent pre-read volume serial check and signed desktop peer verification were compile-checked, not exercised with another elevation prompt.

## Desktop integration

For an opt-in diagnostic build, build the helper with the same WITCHUP_WORKER_CERT_SHA256 publisher pin used by the desktop. Sign it first, set WITCHUP_MFT_IMAGE_SHA256 to the signed binary's SHA-256 at desktop build time and place WuMode-MFT.exe next to the signed WuMode.exe. The desktop verifies the exact image and signer before requesting elevation. The helper checks the server PID and sibling publisher. The comparison tool only pairs with its own image. There is no unsigned desktop bypass. The native confirmation and Windows UAC are distinct. The Preview packaging script signs the helper and sets the optional pin before building the host. No installer, signing credentials or machine policy changes are part of this test.

To disable, omit the optional pin from the build. Existing inventories remain usable. A normal grant uses the existing USN or quick path. A signed desktop pair and installer were not exercised in this comparison.
