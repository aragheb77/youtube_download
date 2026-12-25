$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
$root = Join-Path $PSScriptRoot "..\src-tauri\resources\tools"
New-Item -ItemType Directory -Force -Path $root | Out-Null
$temp = Join-Path $env:RUNNER_TEMP "clipnest-tools"
New-Item -ItemType Directory -Force -Path $temp | Out-Null
$headers = @{ "User-Agent" = "ClipNest-Build/2.0"; "Accept" = "application/vnd.github+json" }
function Get-Text([string]$Url) { return (Invoke-WebRequest -Uri $Url -Headers $headers -UseBasicParsing).Content.Trim() }
function Download-Verified([string]$Url, [string]$Destination, [string]$ExpectedHash) {
  Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing
  $actual = (Get-FileHash -Path $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $ExpectedHash.ToLowerInvariant()) { Remove-Item $Destination -Force -ErrorAction SilentlyContinue; throw "SHA-256 verification failed: $([IO.Path]::GetFileName($Destination))" }
}
$ytRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest" -Headers $headers
$ytBase = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/$($ytRelease.tag_name)"
$ytSums = Get-Text "$ytBase/SHA2-256SUMS"
$ytLine = $ytSums -split "\`n" | Where-Object { $_ -match '\syt-dlp\.exe$' } | Select-Object -First 1
if (-not $ytLine) { throw "yt-dlp checksum entry is missing." }
$ytHash = ($ytLine -split '\s+')[0]
Download-Verified "$ytBase/yt-dlp.exe" (Join-Path $root "yt-dlp.exe") $ytHash
$denoRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/denoland/deno/releases/latest" -Headers $headers
$denoAssetName = "deno-x86_64-pc-windows-msvc.zip"
$denoAsset = $denoRelease.assets | Where-Object { $_.name -eq $denoAssetName } | Select-Object -First 1
if (-not $denoAsset) { throw "Deno Windows x64 asset is missing." }
$denoChecksumUrl = "https://github.com/denoland/deno/releases/download/$($denoRelease.tag_name)/$denoAssetName.sha256sum"
$denoChecksum = Get-Text $denoChecksumUrl
$denoMatch = [regex]::Match($denoChecksum, '(?i)\b([0-9a-f]{64})\b')
if (-not $denoMatch.Success) { throw "Deno SHA-256 checksum is missing or invalid." }
$denoHash = $denoMatch.Groups[1].Value.ToLowerInvariant()
$denoZip = Join-Path $temp $denoAssetName
Download-Verified $denoAsset.browser_download_url $denoZip $denoHash
Expand-Archive -Path $denoZip -DestinationPath $temp -Force
Copy-Item (Join-Path $temp "deno.exe") (Join-Path $root "deno.exe") -Force
$ffVersion = Get-Text "https://www.gyan.dev/ffmpeg/builds/release-version"
if ($ffVersion -notmatch '^[0-9.]+$') { throw "FFmpeg release version metadata is invalid." }
$ffName = "ffmpeg-$ffVersion-essentials_build.7z"
$ffUrl = "https://www.gyan.dev/ffmpeg/builds/packages/$ffName"
$ffHash = (Get-Text "$ffUrl.sha256" -split '\s+')[0]
$ffArchive = Join-Path $temp $ffName
Download-Verified $ffUrl $ffArchive $ffHash
$sevenZip = Join-Path $env:ProgramFiles "7-Zip\7z.exe"
if (-not (Test-Path $sevenZip)) { throw "7-Zip is required to unpack the verified FFmpeg build." }
$ffExtract = Join-Path $temp "ffmpeg"
& $sevenZip x $ffArchive "-o$ffExtract" -y | Out-Null
if ($LASTEXITCODE -ne 0) { throw "FFmpeg archive extraction failed." }
$ffmpegExe = Get-ChildItem -Path $ffExtract -Filter "ffmpeg.exe" -Recurse | Select-Object -First 1
if (-not $ffmpegExe) { throw "FFmpeg archive did not contain ffmpeg.exe." }
$ffBin = $ffmpegExe.Directory.FullName
foreach ($name in @("ffmpeg.exe","ffprobe.exe")) {
  $source = Join-Path $ffBin $name
  if (-not (Test-Path $source)) { throw "FFmpeg bin folder did not contain $name." }
  Copy-Item $source (Join-Path $root $name) -Force
}
Get-ChildItem -Path $ffBin -Filter "*.dll" | ForEach-Object { Copy-Item $_.FullName $root -Force }
foreach ($entry in @(@("yt-dlp.exe","--version"),@("deno.exe","--version"),@("ffmpeg.exe","-version"),@("ffprobe.exe","-version"))) {
  $exe = Join-Path $root $entry[0]
  $output = & $exe $entry[1] 2>&1
  if ($LASTEXITCODE -ne 0 -or -not $output) { throw "Packaged tool failed its smoke test: $($entry[0])" }
}
Write-Host "Verified bundled tools:"
Get-ChildItem $root | ForEach-Object { Write-Host (" - {0}: {1:N1} MB" -f $_.Name, ($_.Length / 1MB)) }
