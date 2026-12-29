$ErrorActionPreference = "Stop"
$ProgressPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms
$toolsDir = if ($env:CLIPNEST_TOOLS_DIR) { $env:CLIPNEST_TOOLS_DIR } else { Join-Path $env:LOCALAPPDATA "com.ragheb.clipnest\tools" }
$nonInteractive = $env:CLIPNEST_NONINTERACTIVE -eq "1"
$tempRoot = Join-Path $env:TEMP ("ClipNest-Tools-" + [guid]::NewGuid().ToString("N"))
$stage = Join-Path $tempRoot "stage"
$backup = Join-Path $tempRoot "backup"
New-Item -ItemType Directory -Force -Path $stage,$backup,$toolsDir | Out-Null
$headers = @{ "User-Agent" = "ClipNest-Installer/2.1"; "Accept" = "application/vnd.github+json" }
$nl = [Environment]::NewLine

function Get-Text([string]$Url) {
  $response = Invoke-WebRequest -Uri $Url -Headers $headers -UseBasicParsing -TimeoutSec 180
  $content = $response.Content
  if ($content -is [byte[]]) { $content = [System.Text.Encoding]::UTF8.GetString($content) }
  return ([string]$content).Trim()
}
function Get-Sha256([string]$Manifest) {
  $match = [regex]::Match($Manifest, '(?i)\b([0-9a-f]{64})\b')
  if (-not $match.Success) { throw "A valid SHA-256 checksum was not found." }
  return $match.Groups[1].Value.ToLowerInvariant()
}
function Format-MB([double]$Bytes) { return ("{0:N2} MB" -f ($Bytes / 1MB)) }
function Get-RemoteSizeMB([string]$Url) {
  try {
    $response = Invoke-WebRequest -Uri $Url -Method Head -Headers $headers -UseBasicParsing -TimeoutSec 30
    if ($response.Headers["Content-Length"]) { return (Format-MB ([double]$response.Headers["Content-Length"])) }
  } catch { }
  return "size unavailable"
}
function Write-VersionStatus([string]$Tool, [string]$Installed, [string]$Latest, [bool]$Current) {
  $installedLabel = if ($Installed) { $Installed } else { "Not installed / unusable" }
  $latestLabel = if ($Latest) { $Latest } else { "Could not check" }
  $status = if ($Current) { "Up to date - no download" } elseif ($Latest) { "Update required" } else { "Preserving installed version" }
  $color = if ($Current) { "Green" } elseif ($Latest) { "Yellow" } else { "DarkYellow" }
  Write-Host ("{0}: Installed [{1}] | Latest [{2}] | {3}" -f $Tool,$installedLabel,$latestLabel,$status) -ForegroundColor $color
}
function Download-Verified([string]$Url, [string]$Destination, [string]$ExpectedHash) {
  $sizeLabel = Get-RemoteSizeMB $Url
  Write-Host ("Downloading {0} ({1})" -f [IO.Path]::GetFileName($Destination),$sizeLabel) -ForegroundColor Cyan
  Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing -TimeoutSec 900
  $actual = (Get-FileHash -Path $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $ExpectedHash.ToLowerInvariant()) {
    Remove-Item $Destination -Force -ErrorAction SilentlyContinue
    throw "SHA-256 verification failed for $([IO.Path]::GetFileName($Destination))."
  }
}
function Get-ToolVersion([string]$Name, [string]$Argument) {
  $path = Join-Path $toolsDir $Name
  if (-not (Test-Path $path -PathType Leaf)) { return $null }
  try {
    $output = & $path $Argument 2>&1
    if ($LASTEXITCODE -ne 0) { return $null }
    $line = ($output | Select-Object -First 1).ToString().Trim()
    if (-not $line) { return $null }
    return $line
  } catch { return $null }
}
function Test-Version([string]$InstalledLine, [string]$Expected, [string]$Tool) {
  if (-not $InstalledLine) { return $false }
  switch ($Tool) {
    "yt-dlp" { return ($InstalledLine -eq $Expected) }
    "Deno" { return ($InstalledLine -match ('^deno\s+v?' + [regex]::Escape($Expected) + '(\s|$)')) }
    default { return ($InstalledLine -match [regex]::Escape($Expected)) }
  }
}
function Test-Tool([string]$Name, [string]$Argument) {
  $path = Join-Path $toolsDir $Name
  if (-not (Test-Path $path -PathType Leaf)) { return $false }
  try {
    $output = & $path $Argument 2>&1
    if ($LASTEXITCODE -ne 0) { return $false }
    $line = ($output | Select-Object -First 1).ToString().Trim()
    return [bool]$line
  } catch {
    return $false
  }
}
function Install-StagedFiles([string[]]$Names) {
  $moved = @()
  try {
    foreach ($name in $Names) {
      $old = Join-Path $toolsDir $name
      $saved = Join-Path $backup $name
      if (Test-Path $old) { Move-Item $old $saved -Force }
      Move-Item (Join-Path $stage $name) $old -Force
      $moved += $name
    }
  } catch {
    foreach ($name in $Names) {
      $old = Join-Path $toolsDir $name
      $saved = Join-Path $backup $name
      if ($moved -contains $name) { Remove-Item $old -Force -ErrorAction SilentlyContinue }
      if (Test-Path $saved) { Move-Item $saved $old -Force }
    }
    throw
  }
}
function Install-YtDlp([string]$Tag) {
  $base = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/$Tag"
  $sums = Get-Text "$base/SHA2-256SUMS"
  $line = ($sums -split '\r?\n' | Where-Object { $_ -match '\syt-dlp\.exe$' } | Select-Object -First 1)
  if (-not $line) { throw "yt-dlp checksum entry is missing." }
  Download-Verified "$base/yt-dlp.exe" (Join-Path $stage "yt-dlp.exe") (Get-Sha256 $line)
  $output = & (Join-Path $stage "yt-dlp.exe") "--version" 2>&1
  if ($LASTEXITCODE -ne 0 -or (($output | Select-Object -First 1).ToString().Trim() -ne $Tag)) { throw "Downloaded yt-dlp did not report expected version $Tag." }
  Install-StagedFiles @("yt-dlp.exe")
  Write-Host "[yt-dlp] Updated to $Tag." -ForegroundColor Green
}
function Install-Deno($Release) {
  $tag = [string]$Release.tag_name
  $assetName = "deno-x86_64-pc-windows-msvc.zip"
  $asset = $Release.assets | Where-Object { $_.name -eq $assetName } | Select-Object -First 1
  if (-not $asset) { throw "Deno Windows x64 release asset is missing." }
  $checksumUrl = "https://github.com/denoland/deno/releases/download/$tag/$assetName.sha256sum"
  $hash = Get-Sha256 (Get-Text $checksumUrl)
  $zip = Join-Path $tempRoot $assetName
  Download-Verified $asset.browser_download_url $zip $hash
  Expand-Archive -Path $zip -DestinationPath (Join-Path $tempRoot "deno") -Force
  Copy-Item (Join-Path $tempRoot "deno\deno.exe") (Join-Path $stage "deno.exe") -Force
  $output = & (Join-Path $stage "deno.exe") "--version" 2>&1
  $line = ($output | Select-Object -First 1).ToString().Trim()
  if ($LASTEXITCODE -ne 0 -or -not (Test-Version $line $tag.TrimStart('v') "Deno")) { throw "Downloaded Deno did not report expected version $tag." }
  Install-StagedFiles @("deno.exe")
  Write-Host "[Deno] Updated to $tag." -ForegroundColor Green
}
function Install-FfmpegBundle([string]$Version) {
  $url = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip"
  $hash = Get-Sha256 (Get-Text "$url.sha256")
  $zip = Join-Path $tempRoot "ffmpeg-release-essentials.zip"
  Download-Verified $url $zip $hash
  $extract = Join-Path $tempRoot "ffmpeg"
  Expand-Archive -Path $zip -DestinationPath $extract -Force
  $source = Get-ChildItem -Path $extract -Filter "ffmpeg.exe" -Recurse | Select-Object -First 1
  if (-not $source) { throw "FFmpeg archive did not contain ffmpeg.exe." }
  foreach ($name in @("ffmpeg.exe","ffprobe.exe")) {
    $file = Join-Path $source.Directory.FullName $name
    if (-not (Test-Path $file)) { throw "FFmpeg archive did not contain $name." }
    Copy-Item $file (Join-Path $stage $name) -Force
    $flag = if ($name -eq "ffmpeg.exe") { "-version" } else { "-version" }
    $output = & (Join-Path $stage $name) $flag 2>&1
    $line = ($output | Select-Object -First 1).ToString().Trim()
    if ($LASTEXITCODE -ne 0 -or -not (Test-Version $line $Version "FFmpeg")) { throw "Downloaded $name did not report expected FFmpeg build $Version." }
  }
  $dllNames = @()
  Get-ChildItem -Path $source.Directory.FullName -Filter "*.dll" -File | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $stage $_.Name) -Force
    $dllNames += $_.Name
  }
  Install-StagedFiles (@("ffmpeg.exe","ffprobe.exe") + $dllNames)
  Write-Host "[FFmpeg/FFprobe] Updated together to build $Version." -ForegroundColor Green
}

try {
  Write-Host "Checking installed tool versions independently..." -ForegroundColor Cyan

  $ytLine = Get-ToolVersion "yt-dlp.exe" "--version"
  $denoLine = Get-ToolVersion "deno.exe" "--version"
  $ffmpegLine = Get-ToolVersion "ffmpeg.exe" "-version"
  $ffprobeLine = Get-ToolVersion "ffprobe.exe" "-version"

  $ytTag = $null
  try {
    $ytRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest" -Headers $headers
    $ytTag = [string]$ytRelease.tag_name
    if (-not $ytTag) { throw "Latest yt-dlp version is unavailable." }
  } catch {
    if (-not $ytLine) { throw "yt-dlp is missing/unusable and its latest version cannot be checked: $($_.Exception.Message)" }
    Write-Warning "Could not check yt-dlp latest version; preserving its existing executable."
  }

  $denoRelease = $null
  $denoTag = $null
  try {
    $denoRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/denoland/deno/releases/latest" -Headers $headers
    $denoTag = [string]$denoRelease.tag_name
    if (-not $denoTag) { throw "Latest Deno version is unavailable." }
  } catch {
    if (-not $denoLine) { throw "Deno is missing/unusable and its latest version cannot be checked: $($_.Exception.Message)" }
    Write-Warning "Could not check Deno latest version; preserving its existing executable."
  }

  $ffVersion = $null
  try {
    $ffVersion = Get-Text "https://www.gyan.dev/ffmpeg/builds/release-version"
    if (-not $ffVersion -or $ffVersion -notmatch '^\d+(\.\d+)+$') { throw "FFmpeg release version metadata was invalid." }
  } catch {
    if (-not $ffmpegLine -or -not $ffprobeLine) { throw "FFmpeg/FFprobe are missing or unusable and the latest build cannot be checked: $($_.Exception.Message)" }
    Write-Warning "Could not check FFmpeg latest build; preserving existing FFmpeg and FFprobe executables."
  }

  Write-Host ""
  Write-Host "Tool version comparison" -ForegroundColor Cyan
  if ($ytTag) { Write-VersionStatus "yt-dlp" $ytLine $ytTag (Test-Version $ytLine $ytTag "yt-dlp") } else { Write-VersionStatus "yt-dlp" $ytLine $null $false }
  if ($denoTag) { Write-VersionStatus "Deno" $denoLine $denoTag (Test-Version $denoLine $denoTag.TrimStart('v') "Deno") } else { Write-VersionStatus "Deno" $denoLine $null $false }
  if ($ffVersion) {
    Write-VersionStatus "FFmpeg" $ffmpegLine $ffVersion (Test-Version $ffmpegLine $ffVersion "FFmpeg")
    Write-VersionStatus "FFprobe" $ffprobeLine $ffVersion (Test-Version $ffprobeLine $ffVersion "FFmpeg")
  } else {
    Write-VersionStatus "FFmpeg" $ffmpegLine $null $false
    Write-VersionStatus "FFprobe" $ffprobeLine $null $false
  }
  Write-Host ""
  if ($ytTag) {
    if (Test-Version $ytLine $ytTag "yt-dlp") { Write-Host "[yt-dlp] Current: $ytTag (no download)." -ForegroundColor Green }
    else { Install-YtDlp $ytTag }
  } elseif (-not $ytLine) { throw "yt-dlp is not installed." }

  if ($denoTag) {
    if (Test-Version $denoLine $denoTag.TrimStart('v') "Deno") { Write-Host "[Deno] Current: $denoTag (no download)." -ForegroundColor Green }
    else { Install-Deno $denoRelease }
  } elseif (-not $denoLine) { throw "Deno is not installed." }

  if ($ffVersion) {
    $ffmpegCurrent = Test-Version $ffmpegLine $ffVersion "FFmpeg"
    $ffprobeCurrent = Test-Version $ffprobeLine $ffVersion "FFmpeg"
    if ($ffmpegCurrent -and $ffprobeCurrent) { Write-Host "[FFmpeg] Current: $ffVersion (no download)." -ForegroundColor Green }
    else {
      if (-not $ffmpegCurrent) { Write-Host "[FFmpeg] Missing, unusable, or outdated; updating FFmpeg bundle." -ForegroundColor Yellow }
      if (-not $ffprobeCurrent) { Write-Host "[FFprobe] Missing, unusable, or outdated; updating shared FFmpeg bundle." -ForegroundColor Yellow }
      Install-FfmpegBundle $ffVersion
    }
  } elseif (-not $ffmpegLine -or -not $ffprobeLine) { throw "FFmpeg or FFprobe is not installed." }

  foreach ($entry in @(@("yt-dlp.exe","--version"),@("deno.exe","--version"),@("ffmpeg.exe","-version"),@("ffprobe.exe","-version"))) {
    if (-not (Test-Tool $entry[0] $entry[1])) { throw "Final verification failed for $($entry[0])." }
  }
  Write-Host "All four tools passed final executable verification." -ForegroundColor Green
  if (-not $nonInteractive) {
    [System.Windows.Forms.MessageBox]::Show("ClipNest download tools were checked individually. Only outdated or missing tools were downloaded.","ClipNest",[System.Windows.Forms.MessageBoxButtons]::OK,[System.Windows.Forms.MessageBoxIcon]::Information) | Out-Null
  }
  exit 0
} catch {
  if ($nonInteractive) { throw }
  $message = "Could not verify or update ClipNest download tools." + $nl + $nl + $_.Exception.Message + $nl + $nl + "Check your internet connection and run the installer again."
  [System.Windows.Forms.MessageBox]::Show($message,"ClipNest - Download engine",[System.Windows.Forms.MessageBoxButtons]::OK,[System.Windows.Forms.MessageBoxIcon]::Error) | Out-Null
  exit 1
} finally { Remove-Item $tempRoot -Recurse -Force -ErrorAction SilentlyContinue }
