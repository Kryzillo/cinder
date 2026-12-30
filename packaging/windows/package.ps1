# Makes dist\Cinder-<version>-Setup-x64.exe, dist\Cinder-<version>-windows-x64-portable.zip and
# dist\Cinder-<version>-windows-x64.pdb (function names for crash reports) from a release build
# (cargo build --release). Needs Inno Setup 6; installs it with Chocolatey if it's missing.
# For signed files (docs/release-signing.md): -ToSign only puts what has to be signed first, cinder.exe and the uninstaller,
# into dist\sign. Then run this again with the signed cinder.exe in the build folder and CINDER_UNINSTALLER set to the
# folder with the signed uninstaller.
param([switch]$ToSign)
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')
$ver = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches.Groups[1].Value
$bin = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR 'release' } else { 'target\release' }
New-Item -ItemType Directory -Force dist\windows | Out-Null
Copy-Item (Join-Path $bin 'cinder.exe') dist\windows\ -Force
Copy-Item (Join-Path $bin 'cinder.pdb') "dist\Cinder-$ver-windows-x64.pdb" -Force
function Find-Iscc {
  $c = @((Get-Command iscc -ErrorAction SilentlyContinue).Source) + (Get-ChildItem "$env:ProgramFiles\Inno Setup *\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup *\ISCC.exe" -ErrorAction SilentlyContinue).FullName
  $c | Where-Object { $_ } | Select-Object -First 1
}
$iscc = Find-Iscc
if (-not $iscc) { choco install innosetup -y --no-progress; $iscc = Find-Iscc }
if (-not $iscc) { throw "Inno Setup not found" }
$env:CINDER_VERSION = $ver
if ($ToSign) {
  Remove-Item dist\sign -Recurse -Force -ErrorAction SilentlyContinue
  $sign = (New-Item -ItemType Directory dist\sign).FullName
  $env:CINDER_UNINSTALLER = $sign
  # Inno Setup leaves the uninstaller there and stops, because it isn't signed yet
  & $iscc /Q packaging\windows\cinder.iss
  Remove-Item Env:CINDER_UNINSTALLER
  if (@(Get-ChildItem $sign -Filter *.e32).Count -ne 1) { throw "Inno Setup gave no uninstaller to sign" }
  Copy-Item dist\windows\cinder.exe $sign
  Get-ChildItem $sign | ForEach-Object { $_.FullName }
  exit 0
}
& $iscc /Q packaging\windows\cinder.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
Copy-Item packaging\windows\README.txt dist\windows\ -Force
Copy-Item LICENSE dist\windows\LICENSE.txt -Force
Copy-Item assets\fonts\Geist-LICENSE.txt, THIRD-PARTY-LICENSES.txt dist\windows\ -Force
Compress-Archive -Force -Path dist\windows\cinder.exe, dist\windows\README.txt, dist\windows\LICENSE.txt, dist\windows\Geist-LICENSE.txt, dist\windows\THIRD-PARTY-LICENSES.txt -DestinationPath "dist\Cinder-$ver-windows-x64-portable.zip"
Get-ChildItem dist -File | ForEach-Object { $_.FullName }
