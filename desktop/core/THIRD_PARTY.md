# RustyFiles attribution

The directory search pattern, Win32 enumeration and plain retry in src/listing.rs adapt [listing.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/listing.rs) and [wide.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/wide.rs) from rf-win at 76e90a074bd2736c75bd75fd30eada474cd88429. The port uses windows-sys, previously canonicalised verbatim paths and a drop guard. It omits network probing, link traversal, shell operations and volume-wide USN reads. The directory regression exercises empty, nested, excluded, linked and Unicode entries. The upstream application and its UI dependencies are not linked.

The read-only quick inventory adapts the size extraction from [listing.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/listing.rs) and the bounded parallel directory traversal pattern from [foldersize.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/foldersize.rs). Witchup keeps parent directory pins, batches results through a bounded channel, and only parallelizes separate roots.

The separate refresh implementation uses [FSCTL_READ_FILE_USN_DATA](https://learn.microsoft.com/en-us/windows/win32/api/winioctl/ni-winioctl-fsctl_read_file_usn_data) on eligible file handles and nonrecursive notification signals on selected directories. It does not import the upstream volume reader. Every review repeats enumeration. Missing or unsupported records, missing watches, dirty directories, expired continuity and incomplete baselines fall back to hashing. No journal cursor survives the one-shot grant.

The separately confirmed quick inventory in src/scan/journal.rs adapts the unprivileged journal query, cursor checks and parent reference matching in [usn.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/usn.rs) and restart strategy in [indexer.rs](https://github.com/gelenmedya/rustyfiles/blob/76e90a074bd2736c75bd75fd30eada474cd88429/crates/rf-win/src/indexer.rs) under the same license. Witchup uses the pinned root handle, accepts only nameless V2 records, matches hard links, validates the stored manifest and never starts a watcher or privileged helper. See validation/vault-scan-speed.md for tests. The one-shot hash review above remains separate.

MIT License

Copyright (c) 2026 Özer Güzel (gelenmedya)

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.

## Distribution review inputs

The offline build check in `validation/notices.py` combines crate and npm license texts with the following supplemental sources. It records compiler artifacts and features for both the worker and the host, including build tools. It also checks the actual rendered JS modules and direct UI dependencies. The inventory includes more than the linked runtime packages.

- alloc-stdlib 0.3.0 uses the [Dropbox BSD-3-Clause notice](https://github.com/dropbox/rust-alloc-no-stdlib/blob/0a81fd6928ea3b33c8cd484aa4575d50ffb98012/LICENSE) preserved in `notices/alloc-stdlib.BSD-3-Clause.txt`.
- webview2-com and webview2-com-sys 0.39.1 use the [MIT notice](https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/LICENSE) preserved in `notices/webview2-rs.MIT.txt`. The [callback macros 0.8.1 license](https://github.com/wravery/webview2-rs/blob/dffa41a8a46d3f5565eefbff2de57d38d399f158/LICENSE) has the same upstream blob ID.
- selectors 0.41.0 carries the [MPL 2.0 header](https://github.com/servo/stylo/blob/34d25f741765a0bdb894f8271852e633299352d8/selectors/lib.rs). The check includes that header and the full MPL 2.0 text from the locked cssparser 0.38.0 archive.

`validation/source-references.json` records separately inspected upstream files. For two older Rust archives the check compares the actual library file with its upstream Git blob. For npm packages the recorded tag, commit and version are reference points. They do not prove source-to-tarball correspondence. The Lucide Vue package in its tag has a placeholder version that differs from the published version. Check generated sources, native libraries including the WebView2 loader, copyright coverage, source availability and the final installer inventory before distribution.
