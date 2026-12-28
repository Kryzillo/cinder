# Fetches the three PawnIO modules the Windows hardware service uses (IntelMSR, AMDFamily17, LpcIO) into
# assets\pawnio, where build.rs finds them and builds them into cinder.exe. They are PawnIO's own signed files
# (the driver runs no others) from PawnIO.Modules' release 0.2.12, unchanged, and aren't kept in the repository.
# The archive must have the size and SHA-256 noted here before anything is unpacked, and only those three files
# are taken out of it. Run it before cargo build; CI does. A build without them works, with a hardware service
# that says "This build of Cinder has no PawnIO modules."
$ErrorActionPreference = 'Stop'
Set-Location (Join-Path $PSScriptRoot '..\..')
$url = 'https://github.com/namazso/PawnIO.Modules/releases/download/0.2.12/release_0_2_12.zip'
$size = 83556
$sha256 = '09698897ce19b92f1043a2e322cfcf0b1fe823e0b576971b178a65244fb0af9d'
$names = 'IntelMSR.bin', 'AMDFamily17.bin', 'LpcIO.bin'

$tmp = Join-Path ([IO.Path]::GetTempPath()) "cinder-pawnio-$PID"
New-Item -ItemType Directory -Force $tmp | Out-Null
try {
  $zip = Join-Path $tmp 'release_0_2_12.zip'
  Invoke-WebRequest -Uri $url -OutFile $zip -UseBasicParsing
  $got = (Get-Item $zip).Length
  if ($got -ne $size) { throw "PawnIO modules: the download is $got bytes, not $size" }
  $got = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLower()
  if ($got -ne $sha256) { throw "PawnIO modules: the download's SHA-256 is $got, not $sha256" }

  # each file by its exact name, wherever in the archive it is, and nothing else
  Add-Type -AssemblyName System.IO.Compression.FileSystem
  $out = (New-Item -ItemType Directory -Force assets\pawnio).FullName
  $archive = [IO.Compression.ZipFile]::OpenRead($zip)
  try {
    foreach ($name in $names) {
      $found = @($archive.Entries | Where-Object { $_.Name -ceq $name })
      if ($found.Count -ne 1) { throw "PawnIO modules: $name is in the archive $($found.Count) times, not once" }
      $file = Join-Path $out $name
      [IO.Compression.ZipFileExtensions]::ExtractToFile($found[0], $file, $true)
      if ((Get-Item $file).Length -eq 0) { throw "PawnIO modules: $name is empty" }
      # the archive's date would look older than the last build, and cargo wouldn't build the file in
      (Get-Item $file).LastWriteTime = Get-Date
    }
  } finally {
    $archive.Dispose()
  }
} finally {
  Remove-Item -Recurse -Force $tmp
}
foreach ($name in $names) {
  if (-not (Test-Path (Join-Path 'assets\pawnio' $name) -PathType Leaf)) { throw "PawnIO modules: $name is missing" }
}
Get-ChildItem assets\pawnio\*.bin | ForEach-Object { "$($_.Name): $($_.Length) bytes" }
