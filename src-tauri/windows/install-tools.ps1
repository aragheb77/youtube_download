$ErrorActionPreference = "Stop"
$ProgressPreference = "Continue"
Add-Type -AssemblyName System.Windows.Forms
$toolsDir = if ($env:CLIPNEST_TOOLS_DIR) { $env:CLIPNEST_TOOLS_DIR } else { Join-Path $env:LOCALAPPDATA "com.ragheb.clipnest\tools" }
$nonInteractive = $env:CLIPNEST_NONINTERACTIVE -eq "1"
$tempRoot = Join-Path $env:TEMP ("ClipNest-Tools-" + [guid]::NewGuid().ToString("N"))
$stage = Join-Path $tempRoot "stage"
$backup = Join-Path $tempRoot "backup"
New-Item -ItemType Directory -Force -Path $stage,$backup,$toolsDir | Out-Null
$headers = @{ "User-Agent" = "ClipNest-Installer/2.0"; "Accept" = "application/vnd.github+json" }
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
function Download-Verified([string]$Url, [string]$Destination, [string]$ExpectedHash) {
  Invoke-WebRequest -Uri $Url -OutFile $Destination -UseBasicParsing -TimeoutSec 900
  $actual = (Get-FileHash -Path $Destination -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($actual -ne $ExpectedHash.ToLowerInvariant()) { Remove-Item $Destination -Force -ErrorAction SilentlyContinue; throw "SHA-256 verification failed for $([IO.Path]::GetFileName($Destination))." }
}
function Test-Tool([string]$Name, [string]$Argument) {
  $path = Join-Path $toolsDir $Name
  if (-not (Test-Path $path -PathType Leaf)) { return $false }
  try { $output = & $path $Argument 2>&1; return ($LASTEXITCODE -eq 0 -and [bool]($output -join "")) } catch { return $false }
}
function Install-ToolSet {
  Write-Host ""
  Write-Host "ClipNest download engine setup" -ForegroundColor Cyan
  Write-Host "The required tools are downloaded and verified before installation."
  Write-Progress -Activity "ClipNest setup" -Status "Checking yt-dlp release..." -PercentComplete 5
  $ytRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest" -Headers $headers
  $ytTag = $ytRelease.tag_name
  if (-not $ytTag) { throw "Could not determine the latest yt-dlp version." }
  $ytBase = "https://github.com/yt-dlp/yt-dlp-nightly-builds/releases/download/$ytTag"
  $ytSums = Get-Text "$ytBase/SHA2-256SUMS"
  $ytLine = ($ytSums -split '\r?\n' | Where-Object { $_ -match '\syt-dlp\.exe$' } | Select-Object -First 1)
  if (-not $ytLine) { throw "yt-dlp checksum entry is missing." }
  Download-Verified "$ytBase/yt-dlp.exe" (Join-Path $stage "yt-dlp.exe") (Get-Sha256 $ytLine)
  Write-Progress -Activity "ClipNest setup" -Status "Downloading and verifying yt-dlp..." -PercentComplete 20
  Write-Host "[1/4] yt-dlp: downloaded and SHA-256 verified." -ForegroundColor Green
  $denoRelease = Invoke-RestMethod -Uri "https://api.github.com/repos/denoland/deno/releases/latest" -Headers $headers
  $denoAssetName = "deno-x86_64-pc-windows-msvc.zip"
  $denoAsset = $denoRelease.assets | Where-Object { $_.name -eq $denoAssetName } | Select-Object -First 1
  if (-not $denoAsset) { throw "Deno Windows x64 release asset is missing." }
  Write-Progress -Activity "ClipNest setup" -Status "Downloading Deno JavaScript runtime..." -PercentComplete 30
  $denoChecksumUrl = "https://github.com/denoland/deno/releases/download/$($denoRelease.tag_name)/$denoAssetName.sha256sum"
  $denoHash = Get-Sha256 (Get-Text $denoChecksumUrl)
  $denoZip = Join-Path $tempRoot $denoAssetName
  Download-Verified $denoAsset.browser_download_url $denoZip $denoHash
  Expand-Archive -Path $denoZip -DestinationPath (Join-Path $tempRoot "deno") -Force
  Copy-Item (Join-Path $tempRoot "deno\deno.exe") (Join-Path $stage "deno.exe") -Force
  $ffUrl = "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip"
  $ffHash = Get-Sha256 (Get-Text "$ffUrl.sha256")
  $ffZip = Join-Path $tempRoot "ffmpeg-release-essentials.zip"
  Download-Verified $ffUrl $ffZip $ffHash
  Write-Progress -Activity "ClipNest setup" -Status "Extracting FFmpeg and its runtime libraries..." -PercentComplete 65
  $ffExtract = Join-Path $tempRoot "ffmpeg"
  Expand-Archive -Path $ffZip -DestinationPath $ffExtract -Force
  $ffmpegSource = Get-ChildItem -Path $ffExtract -Filter "ffmpeg.exe" -Recurse | Select-Object -First 1
  if (-not $ffmpegSource) { throw "FFmpeg archive did not contain ffmpeg.exe." }
  foreach ($name in @("ffmpeg.exe","ffprobe.exe")) {
    $source = Join-Path $ffmpegSource.Directory.FullName $name
    if (-not (Test-Path $source)) { throw "FFmpeg archive did not contain $name." }
    Copy-Item $source (Join-Path $stage $name) -Force
  }
  # Gyan's essentials build ships runtime DLLs beside the executables.
  # Copy them too so FFmpeg runs after installation without a global PATH.
  Get-ChildItem -Path $ffmpegSource.Directory.FullName -Filter "*.dll" -File | ForEach-Object {
    Copy-Item $_.FullName (Join-Path $stage $_.Name) -Force
  }
  Write-Host "[3/4] FFmpeg: archive verified and extracted." -ForegroundColor Green
  Write-Progress -Activity "ClipNest setup" -Status "Validating all executables..." -PercentComplete 82
  foreach ($entry in @(@("yt-dlp.exe","--version"),@("deno.exe","--version"),@("ffmpeg.exe","-version"),@("ffprobe.exe","-version"))) {
    $exe = Join-Path $stage $entry[0]
    $output = & $exe $entry[1] 2>&1
    if ($LASTEXITCODE -ne 0 -or -not ($output -join "")) { throw "The downloaded $($entry[0]) failed its executable check." }
  }
  Write-Progress -Activity "ClipNest setup" -Status "Installing verified tools..." -PercentComplete 92
  $names = @(Get-ChildItem -Path $stage -File | ForEach-Object { $_.Name })
  try {
    foreach ($name in $names) {
      $old = Join-Path $toolsDir $name
      if (Test-Path $old) { Move-Item $old (Join-Path $backup $name) -Force }
      Move-Item (Join-Path $stage $name) (Join-Path $toolsDir $name) -Force
    }
  } catch {
    foreach ($name in $names) {
      $old = Join-Path $toolsDir $name
      $saved = Join-Path $backup $name
      # Remove newly installed files even when no previous version existed.
      Remove-Item $old -Force -ErrorAction SilentlyContinue
      if (Test-Path $saved) { Move-Item $saved $old -Force }
    }
    throw
  }
}
try {
  $allToolsReady = (Test-Tool "yt-dlp.exe" "--version") -and (Test-Tool "deno.exe" "--version") -and (Test-Tool "ffmpeg.exe" "-version") -and (Test-Tool "ffprobe.exe" "--version")
  $installedYtVersion = if ($allToolsReady) { (& (Join-Path $toolsDir "yt-dlp.exe") "--version" 2>&1 | Select-Object -First 1).ToString().Trim() } else { "" }
  try {
    $ytReleaseForCheck = Invoke-RestMethod -Uri "https://api.github.com/repos/yt-dlp/yt-dlp-nightly-builds/releases/latest" -Headers $headers
    $latestYtTag = [string]$ytReleaseForCheck.tag_name
    if (-not $latestYtTag) { throw "Latest yt-dlp nightly tag is missing." }
  } catch {
    if ($allToolsReady) {
      Write-Warning "Could not check the latest yt-dlp nightly version. Keeping the existing verified tools for this app upgrade."
      exit 0
    }
    throw
  }
  $allReady = $allToolsReady -and ($installedYtVersion -eq $latestYtTag)
  if ($allReady) {
    Write-Host "All required tools are already installed and working. Skipping tool reinstall during app setup/upgrade." -ForegroundColor Green
    Write-Host "Use ClipNest Settings > Reinstall Download Tools to intentionally repair or update them."
    exit 0
  }
  while ($true) {
    try {
      Install-ToolSet
      Write-Progress -Activity "ClipNest setup" -Completed
      Write-Host "[4/4] Installation complete. All tools passed executable checks." -ForegroundColor Green
      if (-not $nonInteractive) {
        [System.Windows.Forms.MessageBox]::Show("ClipNest download engine was installed and verified successfully.","ClipNest",[System.Windows.Forms.MessageBoxButtons]::OK,[System.Windows.Forms.MessageBoxIcon]::Information) | Out-Null
      }
      exit 0
    } catch {
      if ($nonInteractive) { throw }
      $message = "Could not install ClipNest download tools." + $nl + $nl + $_.Exception.Message + $nl + $nl + "Check your internet connection and choose Retry, or Cancel to stop installation."
      $choice = [System.Windows.Forms.MessageBox]::Show($message,"ClipNest - Download engine",[System.Windows.Forms.MessageBoxButtons]::RetryCancel,[System.Windows.Forms.MessageBoxIcon]::Error)
      if ($choice -ne [System.Windows.Forms.DialogResult]::Retry) { exit 1 }
    }
  }
} finally { Remove-Item $tempRoot -Recurse -Force -ErrorAction SilentlyContinue }
