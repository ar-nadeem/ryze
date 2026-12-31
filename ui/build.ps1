<#
Builds the interface into a folder of static files. Needs no Node.

  .\build.ps1                      small release build into ..\dist
  .\build.ps1 -Dev                 faster build, with readable panics
  .\build.ps1 -Out D:\x -Target D:\y   own folders, for building side by side
  .\build.ps1 -Only library        leaves out all screens and panels but these (a,b,c)

Needs the wasm32-unknown-unknown target, and wasm-bindgen (the version in
Cargo.toml) and wasm-opt, on the path or in -Tools. See GUIDE.md for how to install them.
#>
param(
    [switch]$Dev,
    [string]$Only = '',
    [string]$Out = "$PSScriptRoot/../dist",
    [string]$Target = "$PSScriptRoot/../target",
    [string]$Tools = ''
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$env:WYZE_UI_ONLY = $Only
function Tool($Name) { $Tools ? (Join-Path $Tools $Name) : $Name }

$Target = (New-Item -ItemType Directory -Force $Target).FullName
$profileName = $Dev ? 'dev' : 'release'
$features = $Dev ? @('--features', 'debug') : @()
cargo build --manifest-path "$PSScriptRoot/Cargo.toml" --target wasm32-unknown-unknown --target-dir $Target --profile $profileName @features

$built = Join-Path $Target "wasm32-unknown-unknown/$($Dev ? 'debug' : 'release')/wyze-ui.wasm"
$work = Join-Path $Target 'bindgen'
& (Tool wasm-bindgen) $built --out-dir $work --target web --no-typescript --omit-default-module-path
$wasm = "$work/wyze-ui_bg.wasm"
if (-not $Dev) {
    # Exactly what rustc uses. More would let wasm-opt emit what browsers can't read yet.
    $allowed = 'bulk-memory', 'bulk-memory-opt', 'mutable-globals', 'sign-ext', 'nontrapping-float-to-int', 'reference-types', 'multivalue'
    & (Tool wasm-opt) $wasm -o $wasm -Oz @($allowed | ForEach-Object { "--enable-$_" })
}

$Out = (New-Item -ItemType Directory -Force $Out).FullName # .NET has its own idea of the current folder.
Copy-Item "$PSScriptRoot/static/*" $Out -Recurse -Force

# The content security policy has no connect-src for our own files, so the page
# may not fetch the .wasm. It travels inside the script instead, which the
# policy does allow, and which also saves a round trip.
$glue = [IO.File]::ReadAllText("$work/wyze-ui.js")
$data = [Convert]::ToBase64String([IO.File]::ReadAllBytes($wasm))
# In a block, so the text can be freed again.
$start = "{`nconst packed = '$data';`nconst bytes = Uint8Array.fromBase64?.(packed) ?? Uint8Array.from(atob(packed), (c) => c.charCodeAt(0));`n__wbg_init({ module_or_path: bytes });`n}`n"
[IO.File]::WriteAllText("$Out/wyze-ui.js", "$glue`n$start")

# Styles and icons of the shared parts and of every screen.
$css = Get-ChildItem "$PSScriptRoot/src" -Recurse -Filter *.css | Sort-Object FullName
$css = @($css | Where-Object Name -eq 'ui.css') + @($css | Where-Object Name -ne 'ui.css')
[IO.File]::WriteAllText("$Out/screens.css", (($css | ForEach-Object { [IO.File]::ReadAllText($_.FullName) }) -join "`n"))
$icons = @("$PSScriptRoot/assets/icons.svg") + @(Get-ChildItem "$PSScriptRoot/src" -Recurse -Filter icons.svg | ForEach-Object FullName)
$sprite = ($icons | ForEach-Object { [IO.File]::ReadAllText($_).Trim() }) -join "`n"
$page = [IO.File]::ReadAllText("$PSScriptRoot/static/index.html").Replace('<!-- icons -->', $sprite)
[IO.File]::WriteAllText("$Out/index.html", $page)

$size = { param($path) '{0:N0} KB' -f ((Get-Item $path).Length / 1KB) }
Write-Host "Built ${Out}: wasm $(& $size $wasm), script $(& $size "$Out/wyze-ui.js"), styles $(& $size "$Out/screens.css")"
