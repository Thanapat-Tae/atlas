<p align="center">
  <img src="./docs/atlas.svg" alt="Atlas" width="100%">
</p>

<p align="center">
  <strong>Find the right file, even if you only remember part of its name or folder.</strong><br>
  Atlas searches filenames, folder names and metadata offline on Windows 11. Your files stay on your PC.
</p>

<p align="center">
  <a href="https://github.com/Thanapat-Tae/atlas/releases/tag/v0.2.0"><img src="./docs/badges/stable.svg" alt="Stable v0.2.0"></a>
  <a href="#get-started"><img src="./docs/badges/platform.svg" alt="Windows 11 x64"></a>
  <a href="./rust-toolchain.toml"><img src="./docs/badges/rust.svg" alt="Rust 1.95"></a>
  <a href="./LICENSE"><img src="./docs/badges/license.svg" alt="MIT License"></a>
</p>

<p align="center">
  <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.2.0/Atlas-0.2.0-win-x64-portable.zip"><img src="./docs/download-windows.svg" alt="Download for Windows"></a><br>
  <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.2.0/Atlas-0.2.0-win-x64-portable.zip">Portable ZIP · 8.1 MiB</a> · <a href="https://github.com/Thanapat-Tae/atlas/releases/tag/v0.2.0">Release notes</a> · <a href="https://github.com/Thanapat-Tae/atlas/releases/download/v0.2.0/SHA256SUMS.txt">SHA-256</a>
</p>

## Screenshots

Studio and Finance each contain a file named `Budget.xlsx`. Check **File details** for the full path before choosing a copy. Select either screenshot from v0.1.0 to see the search at full size.

| Light mode | Dark mode |
| :---: | :---: |
| [![Atlas in light mode showing eight matches for budget, with Budget.xlsx in Studio selected and a second copy in Finance](./docs/images/atlas-light.png)](./docs/images/atlas-light.png?raw=true) | [![Atlas in dark mode showing the same search with the selected spreadsheet’s full path in File details](./docs/images/atlas-dark.png)](./docs/images/atlas-dark.png?raw=true) |

## Get started

**Upgrading?** Quit Atlas first, including any copy in the tray. Keep a private backup of the entire `%LOCALAPPDATA%\AtlasAlpha-v1` folder and extract the new version into a separate folder. See [upgrade and rollback](#upgrade-and-rollback).

> [!IMPORTANT]
> **Atlas v0.2.0 is unsigned.** Windows may show “Unknown publisher” or [SmartScreen may say it doesn't recognize the app](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation). A matching checksum confirms the ZIP matches the published file. It cannot verify the publisher or guarantee the app is safe.
>
> Keep Windows protections enabled. **Do not run Atlas** if the checksum differs, your security software reports a threat, or the app requests administrator access. If you're unsure about a warning or the download source, cancel and [ask for help](https://github.com/Thanapat-Tae/atlas/issues).

1. Download the [Windows 11 x64 portable ZIP](https://github.com/Thanapat-Tae/atlas/releases/download/v0.2.0/Atlas-0.2.0-win-x64-portable.zip). In PowerShell, run `Get-FileHash .\Atlas-0.2.0-win-x64-portable.zip` from the download folder and compare the result with the [SHA-256 checksum](https://github.com/Thanapat-Tae/atlas/releases/download/v0.2.0/SHA256SUMS.txt). A working OpenGL driver is required. You don't need an installer or Rust.
2. Choose **Extract All** to unpack all six files into a new folder. Close any other copies of Atlas and open **Atlas.exe**.
3. Type part of a filename. On first use, Atlas searches eligible local Desktop, Documents, Downloads, Pictures, Music and Videos folders for this session. To search just one folder, press <kbd>Ctrl</kbd> + <kbd>L</kbd> before typing.

See the [release notes](https://github.com/Thanapat-Tae/atlas/releases/tag/v0.2.0) for testing limits.

## Find the right copy

Type `contract acme` or `acme contract` to find `Acme\contract.docx`. Atlas checks the filename and folders within the selected location. Files matching every word in the filename come first, followed by mixed matches and then folder-only matches. Each result is a file. Quoted phrases, negative terms and `name:` apply to filenames. Atlas does not read document text.

| Search | Finds |
| --- | --- |
| `name:budget` | Filenames containing “budget”, such as `Renovation budget.xlsx` |
| `contract folder:Acme` | Names containing “contract” where the folder path contains “Acme” |
| `"quarterly report" -draft ext:pdf` | PDFs with the phrase “quarterly report” in the name, excluding names containing “draft” |
| `ext:pdf,docx` | Files ending in either extension. `type:pdf` means exactly the same as `ext:pdf` |
| `size:>=2mb` | Files of at least 2,000,000 bytes |
| `modified:2026-01-01` | Files changed on January 1, 2026, from midnight up to the next midnight UTC |

Combine filters with spaces. For sizes and dates, use `<`, `<=`, `=`, `>=` or `>` without spaces. Leaving out the comparison means equality. **File details** shows local time when available and also gives UTC. Near midnight, the two dates can differ.

### Bring Atlas forward from another app

The global shortcut is off by default. Open **Settings → Global shortcut → Record shortcut** and press **Ctrl+Shift** with a letter A–Z except **C**, which is reserved for Copy path. For example, try **Ctrl+Shift+J**. Check that Atlas shows **Active**.

While Atlas is running, the shortcut brings its window forward and focuses search. If Windows keeps another window in front, switch to Atlas manually. Quitting Atlas releases the shortcut. Atlas tries to register the saved choice again the next time you start it.

If the shortcut is unavailable, record another combination or use **Retry** when offered. To turn it off, choose **Disable shortcut** in the same panel.

### Tray and sign-in

Closing the window exits Atlas by default. Minimize keeps it on the taskbar. In **Settings → Tray and sign-in**, you can choose to leave Atlas running when you close the window. Use the tray menu to show Atlas, open Settings or choose **Quit Atlas**. Reopening the desktop application asks the current instance to show its window. If Windows keeps another app in front, switch to Atlas manually. The command-line tool works separately.

**Start Atlas when I sign in** opens the window for your account. The tray, sign-in and shortcut are separate choices, all off on first use. Disable sign-in before moving or removing your portable folder. If you have already moved Atlas, check the saved path and choose **Use this copy** only if it identifies the copy you intend to use. Leave any conflicting login entry alone. Quit Atlas before removing the folder.

### Keyboard shortcuts in Atlas

| Action | Shortcut |
| --- | --- |
| Focus the search box | <kbd>Ctrl</kbd> + <kbd>F</kbd> |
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

### Coverage and exclusions

**This PC** can include folders such as `Projects\Windows` and `Projects\Cache`. Atlas skips protected paths, reserved system locations, other profiles, links and offline files. **Locations** shows why coverage is partial. A skipped folder counts once, regardless of how many files it contains. The index has size and depth limits.

In 0.2.0, explicitly saved locations can show checked results while a fresh scan catches up with changes made while Atlas was closed. Results are partial until this finishes. Atlas watches for edits and can check a location again if notifications are lost. Press **F5** to rescan manually. Keep an eye on **Locations** if a drive is disconnected or live updates are unavailable.

Results load in batches. Scrolling can pause while Atlas verifies paths. A rescan tries to keep a visible selection in place. If the target changes, check **File details** and select it again before acting.

Exclusions protect the original path and the identified folder if it moves within covered local locations. An older path-only exclusion or a missing identity can pause searches. In **Locations**, use **Confirm this folder** for a path-only record after checking the folder. If it moved, exclude its new location first. Restore a missing folder and rescan. Remove an exclusion only when you intend to allow access.

## Command line

From the extracted folder, run `.\atlas-cli.exe search "C:\Example" "budget ext:xlsx" --json` with a folder you intend to search. The CLI scans that folder on each call. **Desktop exclusions do not apply to the CLI.** JSON includes paths and filename match positions. Check the coverage fields before assuming a file is missing. Exit code 4 can mean partial coverage.

`serve` reuses its initial scan. Restart it to discover new or moved files. The `--live` option cancels older queries without refreshing the index. Review paths before sharing CLI output with an online service.

## Upgrade and rollback

Close Atlas before switching versions. Keep each version in a separate folder. Before downgrading, turn off sign-in and tray operation in v0.2.0 and quit Atlas. v0.1.0 ignores the new index snapshots. RC7 cannot read the current exclusion records. Restore a complete backup only after checking that every saved location and exclusion is still appropriate. Old settings can restore access you revoked. Never reset locations to bypass a format check.

## Local data and recovery

Use one copy of Atlas at a time. Copies share settings and index data under `%LOCALAPPDATA%\AtlasAlpha-v1`. These records can contain filenames, paths and folder identities.

Atlas v0.2.0 keeps the v0.1.0 location format. A private `previous-settings.v1` copy of the first saved configuration can remain alongside the current preferences. Atlas never restores that copy automatically. The `index-*.v2` files hold disposable names and metadata for saved locations. A damaged snapshot can be rebuilt independently. Search text and temporary locations are never saved in it.

- **Locked data.** An index lock can delay saving. For a lock at startup or a settings lock, close other copies and restart after the lock clears.
- **Damaged saved data.** Close other copies and restart first. Use **Settings → Recover saved locations → Reset locations** only if you intend to reset your choices. Restart and select folders again. If recovery is blocked, stop and preserve the records privately.
- **Forget** removes active locations, exclusions, the index and the previous settings copy after confirmation. Original files remain. Choose folders manually afterward. Preferences and `retained-` recovery files can survive Forget and program removal.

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

### Windows artwork and versions

Both applications build their Windows icon and version resources from [the icon](docs/atlas.ico) and [VERSION](VERSION). The desktop window uses the same artwork. To regenerate the seven sizes after editing the [vector](docs/atlas-icon.svg), run `node scripts/atlas-icon.mjs` with Node 24. Keep its supported SVG shapes and gradients in sync with the vector. The checked-in icon is sufficient for a normal Rust build. For a portable folder, use the names `Atlas.exe` for the desktop and `atlas-cli.exe` for the console.

## License

The original Atlas code and documentation are licensed under the [MIT License](./LICENSE). Third-party components retain their respective terms. See [third-party notices](./THIRD-PARTY.txt).
