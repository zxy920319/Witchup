# WI-122 Windows startup timing

This test measures when a user can interact with the file inventory while expired
index rows are being reclaimed. It uses optimized Tauri smoke builds and synthetic
SQLite databases. It never needs a copy of the user's database.

## Reproduction

Use two separate checkouts and separate Cargo target directories. The reference
build is `c5e7a03` with only the smoke instrumentation from this change applied
to `desktop/shell/src/smoke.rs`. The updated build is `f4cabda`. In each checkout,
build the UI and both executables.

```powershell
npm ci --prefix desktop/ui
npm run build --prefix desktop/ui
cargo build --locked --release -p wumode-file-worker
cargo build --locked --release -p wumode-desktop --features smoke
```

From the updated checkout, point the script at the two smoke executables. Keep
each worker beside its matching executable. Use a visible Windows session with
WebView2, Python 3 and an unobstructed desktop.

```powershell
python validation/startup-timing.py --rows 250000 --repeat 3 ../reference/target/release/WuMode.exe target/release/WuMode.exe
python validation/startup-timing.py --rows 0 --repeat 3 ../reference/target/release/WuMode.exe target/release/WuMode.exe
```

## Measurement

Each trial copies the same generated database to a new disposable profile.
It contains one interrupted scan, one retained file and either 250,000 or zero
obsolete file rows with locations and size and digest indexes. Trials alternate
the binary order. The OS file cache stays warm. Timing starts immediately before
process launch and excludes fixture generation and copying.

- **Responsive** requires an app snapshot, a visible navigation button that
  receives keyboard focus in an animation frame and a renderer round trip.
  The smoke client checks every 50 ms. Small differences near one poll are noisy.
- **Clean** records the first check after readiness that finds no obsolete
  entries. This is an upper bound on the time since launch when reclamation
  finished. It includes the startup wait.
- Each trial verifies the retained file, location, checkpoint and interrupted
  scan status. `stale_at_ready` records whether cleanup was still pending when
  the UI first responded.

## Local results on Windows x64

Times in seconds, three runs per binary per workload. These are local observations
on generated data. They cannot be applied as a multiplier to the historical
installation delay because its original pending rows had already been reclaimed.

| Expired rows | Build | Responsive trials | Median | Clean trials | Median |
| ---: | --- | --- | ---: | --- | ---: |
| 250000 | Reference | 6.638, 6.257, 6.674 | 6.638 | 6.639, 6.257, 6.676 | 6.639 |
| 250000 | Updated | 0.885, 0.719, 0.601 | 0.719 | 4.160, 4.098, 4.836 | 4.160 |
| 0 | Reference | 0.781, 0.816, 0.824 | 0.816 | 0.782, 0.817, 0.826 | 0.817 |
| 0 | Updated | 0.636, 0.702, 0.615 | 0.636 | 0.636, 0.703, 0.616 | 0.636 |

With 250,000 expired rows, the median wait fell by 89.2%. The updated window
became interactive while reclamation was pending in all three trials. The
reference window always became interactive after reclamation. All twelve
trials passed the data checks. The no-backlog trials exercise the same minimal
fixture with no obsolete rows. They do not predict cold-boot latency.

## Larger backlog

A single additional pair with `--rows 1000000 --repeat 1` measured 27.158 s
to interaction on the reference and 0.743 s on the updated build. The first
clean checks were at 27.159 s and 48.575 s respectively. Both passed retention
checks. Reclaiming a very large backlog in short transactions can take longer
overall. The new build prioritizes letting users interact and giving scans the
writer slot between batches. This single pair is a stress check, not a median.
