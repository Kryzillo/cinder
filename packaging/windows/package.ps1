# Makes dist\Cinder-<version>-Setup-x64.exe, dist\Cinder-<version>-windows-x64-portable.zip and
# dist\Cinder-<version>-windows-x64.pdb (function names for crash reports) from a release build
# (cargo build --release). Needs Inno Setup 6; installs it with Chocolatey if it's missing.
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
& $iscc /Q packaging\windows\cinder.iss
if ($LASTEXITCODE -ne 0) { throw "Inno Setup failed" }
Copy-Item packaging\windows\README.txt dist\windows\ -Force
Copy-Item LICENSE dist\windows\LICENSE.txt -Force
Copy-Item assets\fonts\Geist-LICENSE.txt, THIRD-PARTY-LICENSES.txt dist\windows\ -Force
Compress-Archive -Force -Path dist\windows\cinder.exe, dist\windows\README.txt, dist\windows\LICENSE.txt, dist\windows\Geist-LICENSE.txt, dist\windows\THIRD-PARTY-LICENSES.txt -DestinationPath "dist\Cinder-$ver-windows-x64-portable.zip"
Get-ChildItem dist -File | ForEach-Object { $_.FullName }
