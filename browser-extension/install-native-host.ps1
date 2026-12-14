$ErrorActionPreference="Stop"
$id=Read-Host "Enter the 32-character Chrome extension ID shown on chrome://extensions"
if($id -notmatch "^[a-p]{32}$"){throw "Invalid Chrome extension ID. It must contain 32 characters from a through p."}
$source=Join-Path $PSScriptRoot "clipnest_native_host.exe"
if(-not(Test-Path $source -PathType Leaf)){throw "Place clipnest_native_host.exe beside this script. Download the Native Host artifact from GitHub Actions."}
$dir=Join-Path $env:LOCALAPPDATA "ClipNestBrowser";New-Item -ItemType Directory -Path $dir -Force|Out-Null
$exe=Join-Path $dir "clipnest_native_host.exe";Copy-Item $source $exe -Force
$manifestPath=Join-Path $dir "com.ragheb.clipnest.browser.json"
$json=@{name="com.ragheb.clipnest.browser";description="ClipNest local YouTube downloader";path=$exe;type="stdio";allowed_origins=@("chrome-extension://$id/")}|ConvertTo-Json -Depth 4
[System.IO.File]::WriteAllText($manifestPath,$json,(New-Object System.Text.UTF8Encoding($false)))
$key="HKCU:\Software\Google\Chrome\NativeMessagingHosts\com.ragheb.clipnest.browser";New-Item -Path $key -Force|Out-Null;Set-Item -Path $key -Value $manifestPath
Write-Host "Native Host registered for this Windows user. Restart Chrome."
