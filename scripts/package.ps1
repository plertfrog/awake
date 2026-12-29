# Builds the release files: portable zip, setup program and SHA-256 list.
# Works in Windows PowerShell 5.1 and PowerShell 7.
param(
    [ValidateSet('x64', 'arm64')][string]$Arch = 'x64',
    # Example: 'signtool sign /fd sha256 /tr http://timestamp.acs.microsoft.com /td sha256 ... $f'
    [string]$SignCommand = ''
)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

$target = @{ x64 = 'x86_64-pc-windows-msvc'; arm64 = 'aarch64-pc-windows-msvc' }[$Arch]
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$iscc = @(
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 was not found. Get it from https://jrsoftware.org/isdl.php' }

cargo build --release --locked --target $target
if ($LASTEXITCODE) { throw 'The build failed.' }
$source = "target\$target\release"

New-Item -ItemType Directory -Force dist | Out-Null
# The build script draws the icon. Cargo does not promise where it lands.
$icon = Get-ChildItem "$source\build" -Recurse -Filter awake.ico | Sort-Object LastWriteTime |
    Select-Object -Last 1 -ExpandProperty FullName
if (-not $icon) { throw 'The build produced no icon.' }
Copy-Item $icon dist\awake.ico

if ($SignCommand) {
    cmd /c $SignCommand.Replace('$f', "`"$source\awake.exe`"")
    if ($LASTEXITCODE) { throw 'Signing failed.' }
}

$stage = "dist\portable-$Arch"
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item "$source\awake.exe" $stage
Copy-Item LICENSE "$stage\LICENSE.txt"
Copy-Item README.md, THIRD-PARTY.txt $stage
Compress-Archive "$stage\*" "dist\Awake-$version-$Arch-portable.zip" -Force

$options = @("/DVersion=$version", "/DArch=$Arch", "/DSource=..\$source", '/Qp')
if ($SignCommand) { $options += '/DSign', "/Ssign=$SignCommand" }
& $iscc @options installer\awake.iss
if ($LASTEXITCODE) { throw 'Building the setup program failed.' }

$files = Get-ChildItem "dist\Awake-$version-*" -Include *.zip, *.exe
$lines = $files | ForEach-Object { (Get-FileHash $_ -Algorithm SHA256).Hash.ToLower() + '  ' + $_.Name }
[IO.File]::WriteAllText("$PWD\dist\SHA256SUMS.txt", ($lines -join "`n") + "`n")
$lines
