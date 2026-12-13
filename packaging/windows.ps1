param([string]$Executable="target/release/quarkrec.exe",[string]$Nsis="")
$ErrorActionPreference="Stop"
$dist=Join-Path $PSScriptRoot "out"
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item -LiteralPath $Executable -Destination "$dist/QuarkRec.exe" -Force
if (!$Nsis) { $Nsis=Join-Path ($env:ProgramFiles + " (x86)") "NSIS/makensis.exe" }
if (!(Test-Path -LiteralPath $Nsis)) { $Nsis=(Get-Command makensis.exe).Source }
& $Nsis /V2 (Join-Path $PSScriptRoot "quarkrec.nsi")
if ($LASTEXITCODE -ne 0) { throw "Installer build failed" }
Get-ChildItem -LiteralPath $dist -Filter '*.exe' | ForEach-Object {
   $hash=(Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLower()
   "$hash  $($_.Name)"
} | Set-Content -Encoding ascii -LiteralPath "$dist/SHA256SUMS.txt"
