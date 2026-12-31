# Atlas

Atlas is an offline filename finder for Windows 11 x64, built in Rust. Type part of a filename, compare matching paths and reveal the file you want in Explorer. Atlas searches names and metadata only.

[![Download for Windows](./docs/download-windows.svg)](https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/Atlas-0.1.0-rc.7-win-x64-portable.zip)

**Windows 11 x64** · [RC7 portable ZIP](https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/Atlas-0.1.0-rc.7-win-x64-portable.zip) · 7.9 MiB · [Release notes and SHA-256](https://github.com/Thanapat-Tae/atlas/releases/tag/v0.1.0-rc.7)

Use **Extract All** to unpack all six files into a new folder, then open **Atlas.exe**. No installer or Rust toolchain is needed.

> **Unsigned pre-release.** Keep Windows protections enabled. Stop if you see a security warning or a request for administrator access. Testing on a clean Windows installation is still pending.

## Screenshots

Search for `budget` and compare the highlighted folders to tell the 2025 and 2026 copies of `Budget.xlsx` apart. Select either screenshot to see it at full size.

| Light mode | Dark mode |
| :---: | :---: |
| [![Atlas in light mode showing seven matches for budget with the 2026 spreadsheet selected](./docs/images/atlas-light.png)](./docs/images/atlas-light.png?raw=true) | [![Atlas in dark mode showing the same search with the selected spreadsheet’s full path in File details](./docs/images/atlas-dark.png)](./docs/images/atlas-dark.png?raw=true) |

## License

The original Atlas code and documentation are licensed under the [MIT License](LICENSE). Third-party components retain their respective terms. See [third-party notices](THIRD-PARTY.txt).

## Build offline

To build Atlas from source, follow the steps below with the Rust toolchain and dependencies already cached.

Use a clean directory on a local NTFS drive outside a checkout, with no inherited Cargo overrides. Keep the extracted files together. Use PowerShell 7.2 or newer with the cached Rust 1.95.0 x86_64-pc-windows-gnu toolchain, rustup proxies, rustfmt, Clippy, the bundled LLVM linker and all locked crates already available. Set CARGO_HOME and RUSTUP_HOME to the corresponding local cache roots. A missing cache is a prerequisite failure. These commands do not fetch dependencies.

From the source root in a fresh PowerShell process, choose a fresh output location separate from the source tree. Run each command only after the preceding one succeeds.

```powershell
$out = Join-Path $env:TEMP ("atlas-build-" + [guid]::NewGuid().ToString("N"))
. ./scripts/offline.ps1 -Output $out
cargo metadata --offline --locked --format-version 1 --filter-platform x86_64-pc-windows-gnu | Out-Null
cargo fmt --all -- --check
cargo clippy --locked --offline --workspace --all-targets -- -D warnings
cargo test --locked --offline --workspace
cargo test --locked --offline --release --workspace
cargo build --locked --offline --release --bin atlas --bin atlas-desktop
```

The output files are `release/atlas.exe` (console) and `release/atlas-desktop.exe` (window) under the output directory. The helper builds a local adapter for Rust's LLVM librarian. It remaps compiler paths. Inspect any new build for residual paths before sharing. No installer is produced. Maintenance source is kept for the package safety tests. The offline dependency policy is in [deny.toml](deny.toml). The application uses [VERSION](VERSION) for its display label.

The synthetic filename and desktop tests exercise query handling, saved state, selection and input. They do not establish screen-reader support, real Explorer behavior, security under other Windows accounts or performance. Keep security protections enabled. The desktop needs a working OpenGL driver.

## Find the right copy

On a fresh profile, typing `budget` searches eligible local Desktop, Documents, Downloads, Pictures, Music and Videos folders for this session. Existing settings take precedence. Compare the full paths in **Details** to distinguish two copies of Budget.xlsx. Use **Ctrl+Shift+C** to copy the selected path or **Enter** to show it in Explorer. Try `"quarterly report" -draft ext:pdf`. More rows load as you scroll. Fast scrolling can pause, especially when moving up. A refresh can shift the list. Recheck the selection before acting.

Use **Ctrl+K** for Locations. Save common folders explicitly to keep the permitted set. **Everywhere** combines enabled common and custom locations. **Custom locations** searches enabled additions. **Ctrl+L** enters a specific folder. **This PC** requires opting into fixed drives. Even Ready drive scans can skip ordinary folders named Boot, Cache, Caches, Recovery, Windows, AppData, ProgramData or PerfLogs. Choose an eligible parent as a specific folder. Restrictions still apply.

Exclusions persist by path. Review them after moves or renames. Other temporary folders remain available after excluding one, but Stop excluding can clear temporary scope. Choose locations again if necessary. Counts can be partial. Use **F5** to rescan.

## Private state

Use only one copy at a time. Builds share private state under `%LOCALAPPDATA%\AtlasAlpha-v1`. That state can contain filenames, paths and folder identities. An index lock during use can delay saving. A lock at startup or a settings lock may require restarting after the lock clears. An interrupted location change can lead to **Damaged saved data**. Close other copies. Use **Settings → Recover saved locations → Reset locations** only if you intend to reset your choices. Restart and choose folders again. If blocked, stop and preserve the records privately.

**Forget** removes active locations, exclusions and the index after confirmation. Original files remain. Manually choose folders afterward. Recovery can leave private `retained-` files that survive Forget and program removal. Changing versions does not restore old settings. Never send private paths, logs or indexes with a report.
