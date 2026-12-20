$ErrorActionPreference = 'Stop'
$dir = Join-Path $env:LOCALAPPDATA 'Orchester'
$dest = Join-Path $dir 'NativeProvider'
if (!(Test-Path -LiteralPath "$dir\orchester-desktop.exe")) {throw 'Install Orchester desktop first.'}
$running = Get-Process -Name Orchester.ModelDock -ErrorAction SilentlyContinue |
    Where-Object { $_.Path -eq "$dir\Orchester.ModelDock.exe" -and $_.MainWindowHandle -ne 0 }
if ($running) {throw 'Close the old ModelDock chat after saving its draft.'}
$app = Join-Path (Get-AppxPackage -Name OpenAI.Codex | Select-Object -First 1).InstallLocation 'app\ChatGPT.exe'
if (!(Test-Path -LiteralPath $app)) {throw 'ChatGPT desktop not found.'}
& "$PSScriptRoot\build.ps1" -OutDir $dest
$entry = Join-Path $dest 'ChatGPT.Orchester.exe'
$test = Start-Process -FilePath $entry -ArgumentList '--check' -PassThru -Wait -WindowStyle Hidden
if ($test.ExitCode -ne 0) {throw 'Application path check failed.'}
$shell = New-Object -ComObject WScript.Shell
foreach ($folder in 'Programs','DesktopDirectory') {
    $path = Join-Path ([Environment]::GetFolderPath($folder)) 'ChatGPT (Orchester).lnk'
    $shortcut = $shell.CreateShortcut($path)
    $shortcut.TargetPath = $entry
    $shortcut.Arguments = ''
    $shortcut.WorkingDirectory = $dest
    $shortcut.IconLocation = "$app,0"
    $shortcut.Description = 'ChatGPT with Orchester models in local Codex conversations'
    $shortcut.Save()
    Write-Output $path
}
# The old picker is a separate process. Keep one entry in the native menu.
& "$PSScriptRoot\..\model-dock\build.ps1"
