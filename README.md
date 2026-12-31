<p align="center">
  <img src="./docs/atlas.svg" alt="Atlas" width="100%">
</p>

<p align="center">
  <strong>Find the right file, even if you remember only part of its name.</strong><br>
  Atlas searches filenames and metadata offline on Windows 11. Your files stay on your PC.
</p>

<p align="center">
  <a href="https://github.com/Thanapat-Tae/atlas/releases/tag/v0.1.0-rc.7"><img src="./docs/badges/preview.svg" alt="Preview v0.1.0-rc.7"></a>
  <a href="#get-started"><img src="./docs/badges/platform.svg" alt="Windows 11 x64"></a>
  <a href="./rust-toolchain.toml"><img src="./docs/badges/rust.svg" alt="Rust 1.95"></a>
  <a href="./LICENSE"><img src="./docs/badges/license.svg" alt="MIT License"></a>
</p>

<p align="center">
  <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/Atlas-0.1.0-rc.7-win-x64-portable.zip"><img src="./docs/download-windows.svg" alt="Download for Windows"></a><br>
  <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/Atlas-0.1.0-rc.7-win-x64-portable.zip">Portable ZIP · 7.9 MiB</a> · <a href="https://github.com/Thanapat-Tae/atlas/releases/tag/v0.1.0-rc.7">Release notes</a> · <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/SHA256SUMS.txt">SHA-256</a>
</p>

## Screenshots

Both folders contain a file named `Budget.xlsx`. Atlas highlights the year in each path so you can tell the two copies apart. Select a screenshot to see it at full size.

| Light mode | Dark mode |
| :---: | :---: |
| [![Atlas in light mode showing seven matches for budget with the 2026 spreadsheet selected](./docs/images/atlas-light.png)](./docs/images/atlas-light.png?raw=true) | [![Atlas in dark mode showing the same search with the selected spreadsheet’s full path in File details](./docs/images/atlas-dark.png)](./docs/images/atlas-dark.png?raw=true) |

## Get started

1. Download the [Windows 11 x64 portable ZIP](https://github.com/Thanapat-Tae/atlas/releases/download/v0.1.0-rc.7/Atlas-0.1.0-rc.7-win-x64-portable.zip). A working OpenGL driver is required. You don't need an installer or Rust.
2. Choose **Extract All** to unpack all six files into a new folder. Close any other copies of Atlas and open **Atlas.exe**.
3. Type part of a filename. On first use, Atlas searches eligible local Desktop, Documents, Downloads, Pictures, Music and Videos folders for this session. To search just one folder, press <kbd>Ctrl</kbd> + <kbd>L</kbd> before typing.

> [!IMPORTANT]
> This pre-release is unsigned. Keep Windows protections enabled. Stop if you see a security warning or a request for administrator access. Testing on a clean Windows installation is still pending.

## Find the right copy

Search for `budget` to find names like `Budget.xlsx` and `Renovation budget.xlsx`. Try `"quarterly report" -draft ext:pdf` to find PDFs with that phrase in the filename and exclude drafts. Atlas does not search inside documents.

| Action | Shortcut |
| --- | --- |
| Reveal the selected file in Explorer | <kbd>Enter</kbd> |
| Copy its full path | <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>C</kbd> |
| Choose a specific folder | <kbd>Ctrl</kbd> + <kbd>L</kbd> |
| Manage search locations | <kbd>Ctrl</kbd> + <kbd>K</kbd> |
| Rescan | <kbd>F5</kbd> |

### Choose where to search

Open **Locations** to save common folders across restarts. Existing settings take precedence.

| Mode | Where Atlas searches |
| --- | --- |
| Everywhere | All enabled common and custom folders |
| Specific folder | One folder you choose |
| Custom locations | Only the locations you add and enable |
| This PC | Local fixed drives you explicitly enable |

### Known limitations

- **Results** load as you scroll. Fast scrolling can pause, especially when moving up. A refresh can move the list. Check the selected path in **File details** before acting.
- **Coverage** can be partial. Even when **This PC** says Ready, it can skip folders named Boot, Cache, Caches, Recovery, Windows, AppData, ProgramData or PerfLogs. Choose an eligible parent as a specific folder to include them. Access restrictions still apply.
- **Exclusions** follow paths. Review them after moving or renaming folders. Excluding a location keeps the other temporary folders available, but **Stop excluding** can clear them. Choose locations again if needed.

## Local data and recovery

Use one copy of Atlas at a time. All builds share settings and index data under `%LOCALAPPDATA%\AtlasAlpha-v1`. These records can contain filenames, paths and folder identities.

- **Locked data.** An index lock can delay saving. For a lock at startup or a settings lock, close other copies and restart after the lock clears.
- **Damaged saved data.** An interrupted folder change can trigger this message. Close other copies. Use **Settings → Recover saved locations → Reset locations** only if you intend to reset your choices. Restart and select folders again. If recovery is blocked, stop and preserve the records privately.
- **Forget** removes active locations, exclusions and the index after confirmation. Original files remain. Choose folders manually afterward. Preferences and `retained-` recovery files can survive Forget and program removal.

[Report a problem](https://github.com/Thanapat-Tae/atlas/issues) with the Atlas version, Windows version and steps using sample filenames. Keep private paths, clipboard contents, screenshots with personal details, logs and indexes out of public reports.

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

## License

The original Atlas code and documentation are licensed under the [MIT License](./LICENSE). Third-party components retain their respective terms. See [third-party notices](./THIRD-PARTY.txt).
