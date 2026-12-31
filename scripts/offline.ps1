#requires -Version 7.2
# Dot-source from the extracted source root with a separate build directory.
param([Parameter(Mandatory)][string]$Output)
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or !$env:CARGO_HOME -or !$env:RUSTUP_HOME) { throw 'Set Cargo and rustup cache locations first' }
$env:RUSTUP_TOOLCHAIN = '1.95.0-x86_64-pc-windows-gnu'
$env:CARGO_NET_OFFLINE = 'true'
$env:CARGO_INCREMENTAL = '0'
$env:PATH = "$env:CARGO_HOME\bin;$env:PATH"
$env:CARGO_TARGET_DIR = [IO.Path]::GetFullPath($Output)
$src = (Resolve-Path "$PSScriptRoot/..").Path
if ($env:CARGO_TARGET_DIR -eq $src -or $env:CARGO_TARGET_DIR.StartsWith("$src\", [StringComparison]::OrdinalIgnoreCase)) { throw 'Use a separate output directory' }
$env:ATLAS_RUST_LLD = Join-Path $env:RUSTUP_HOME "toolchains/$env:RUSTUP_TOOLCHAIN/lib/rustlib/x86_64-pc-windows-gnu/bin/rust-lld.exe"
if (!(Test-Path -LiteralPath $env:ATLAS_RUST_LLD -PathType Leaf)) { throw 'Pinned Windows GNU toolchain missing' }
[void][IO.Directory]::CreateDirectory($env:CARGO_TARGET_DIR)
$adapter = Join-Path $env:CARGO_TARGET_DIR 'atlas-import.exe'
rustc --edition=2024 "$PSScriptRoot/import-lib.rs" -o $adapter
if ($LASTEXITCODE) { throw 'Import helper build failed' }
$flags = @("-Cdlltool=$adapter", "-Clinker=$env:ATLAS_RUST_LLD", '-Clinker-flavor=ld.lld')
# Apply the longest prefix last. Use virtual paths for diagnostics and source locations.
$roots = @(
    @($env:USERPROFILE, 'atlas-host'),
    @($env:CARGO_HOME, 'atlas-deps'),
    @($env:RUSTUP_HOME, 'atlas-compiler'),
    @($env:TEMP, 'atlas-temp'),
    @($env:TMP, 'atlas-temp'),
    @($src, 'atlas-source'),
    @($env:CARGO_TARGET_DIR, 'atlas-output')
)
# Hide the registry layout as well as the host prefix.
$registry = Join-Path $env:CARGO_HOME 'registry/src'
foreach ($cache in (Get-ChildItem -LiteralPath $registry -Directory -Filter 'index.crates.io-*')) {
    $roots += ,@($cache.FullName, 'atlas-crates')
}
foreach ($pair in ($roots | Sort-Object { $_[0].Length })) {
    if (!$pair[0]) { continue }
    $prefix = [IO.Path]::GetFullPath($pair[0]).TrimEnd('\')
    foreach ($variant in @($prefix, $prefix.Replace('\','/'), "\\?\$prefix")) {
        $flags += "--remap-path-prefix=$variant=$($pair[1])"
    }
}
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]31
