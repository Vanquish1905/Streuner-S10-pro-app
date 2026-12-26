# Installs the freshly built app like a user would, starts it, updates it and removes it again.
$ErrorActionPreference = 'Stop'
$setup = (Get-ChildItem src-tauri/target/release/bundle/nsis/*-setup.exe)[0].FullName
$dir = "$env:LOCALAPPDATA\S10 Studio"
$env:S10_SIMULATE = '1'
function Running { @(Get-Process s10-studio -ErrorAction SilentlyContinue).Count }
# Start-Process -Wait would also wait for the app that the installer starts.
function Run($file, $flags) {
    $p = Start-Process $file $flags -PassThru
    if (-not $p.WaitForExit(120000)) { throw "$file $flags did not finish" }
}

Run $setup '/S'
$before = (Get-ChildItem $dir -Recurse -File).FullName
Write-Host "Installed:`n$($before -join "`n")"

Start-Process "$dir\s10-studio.exe"
Start-Sleep 20
if ((Running) -ne 1) { throw 'The app did not stay open' }
Get-Process s10-studio | ForEach-Object { Write-Host "Memory with window: $([int]($_.PrivateMemorySize64 / 1MB)) MB private" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$b = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
$bmp = New-Object System.Drawing.Bitmap $b.Width, $b.Height
[System.Drawing.Graphics]::FromImage($bmp).CopyFromScreen(0, 0, 0, 0, $bmp.Size)
$bmp.Save("$PWD\screenshot.png")

# The same way the app's own updater runs the installer while the app is open.
Run $setup @('/P', '/R', '/UPDATE')
Start-Sleep 10
if ((Running) -ne 1) { throw 'The app did not restart after the update' }
$after = (Get-ChildItem $dir -Recurse -File).FullName
if (Compare-Object $before $after) { throw "Files changed after the update: $after" }

Get-Process s10-studio | Stop-Process -Force
Start-Process "$dir\s10-studio.exe" '--background'
Start-Sleep 15
if ((Running) -ne 1) { throw 'The app did not start in the background' }
Get-Process s10-studio | ForEach-Object { Write-Host "Memory in background: $([int]($_.PrivateMemorySize64 / 1MB)) MB private" }
if (Get-Process msedgewebview2 -ErrorAction SilentlyContinue) { Write-Host 'note: a WebView2 process is still around' }

Get-Process s10-studio | Stop-Process -Force
Run "$dir\uninstall.exe" '/S'
Start-Sleep 5
if (Test-Path "$dir\s10-studio.exe") { throw 'The app was not removed' }
