# Prepare the signed stable device release for a portable Windows companion.
# The reader is not changed until the owner confirms setup in the browser.
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$KoboExe,
    [switch]$PrepareOnly
)
$ErrorActionPreference = 'Stop'
$KoboExe = (Resolve-Path -LiteralPath $KoboExe).Path
$versionLine = (& $KoboExe --version | Out-String).Trim()
if ($LASTEXITCODE -ne 0 -or $versionLine -notmatch '^kobo (\d+\.\d+\.\d+)$') {
    throw 'Expected a stable kobo.exe version. Use the verified stable Windows release.'
}
$version = $Matches[1]
$base = "https://github.com/BandarLabs/Cobalt/releases/download/v$version"
$release = Join-Path (Split-Path -Parent $KoboExe) "setup-$version"
New-Item -ItemType Directory -Force -Path $release | Out-Null

function Download-Asset([string]$Name) {
    $target = Join-Path $release $Name
    # Use a temporary download so a failed transfer never looks complete.
    $part = "$target.part"
    & curl.exe -fLsS "$base/$Name" -o $part
    if ($LASTEXITCODE -ne 0) { throw "Could not download $Name" }
    Move-Item -LiteralPath $part -Destination $target -Force
}

Download-Asset 'cobalt-host-manifest.txt'
Download-Asset 'cobalt-host-manifest.txt.sig'
$manifest = Join-Path $release 'cobalt-host-manifest.txt'
$signature = Join-Path $release 'cobalt-host-manifest.txt.sig'
& $KoboExe host-release-verify --manifest $manifest --signature $signature
if ($LASTEXITCODE -ne 0) { throw 'Could not verify the device release manifest.' }

$deviceName = "cobalt-$version-KoboRoot.tgz"
$deviceLine = @(Get-Content -LiteralPath $manifest | Where-Object { $_ -like 'device *' })
if ($deviceLine.Count -ne 1 -or $deviceLine[0] -notmatch ('^device ' + [regex]::Escape($deviceName) + ' (\d+) ([0-9a-f]{64})$')) {
    throw 'Signed manifest does not describe the expected stable device archive.'
}
$expectedBytes = [long]$Matches[1]
$expectedHash = $Matches[2]
$archive = Join-Path $release $deviceName
if (-not (Test-Path -LiteralPath $archive) -or
    (Get-Item -LiteralPath $archive).Length -ne $expectedBytes -or
    (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expectedHash) {
    Download-Asset $deviceName
}
if ((Get-Item -LiteralPath $archive).Length -ne $expectedBytes -or
    (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash -ne $expectedHash) {
    throw 'The downloaded device archive does not match the signed manifest.'
}
Set-Content -LiteralPath (Join-Path $release 'channel') -Value 'stable' -Encoding ascii
Write-Host "Verified Cobalt device release: $release"
if (-not $PrepareOnly) {
    Write-Host 'Connect your Kobo by USB and choose Link this computer in the browser.'
    & $KoboExe ui --release-dir $release
    if ($LASTEXITCODE -ne 0) { throw 'Could not start the companion.' }
}
