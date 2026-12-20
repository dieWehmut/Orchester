param([switch]$BuildOnly)
$ErrorActionPreference='Stop'
$fx=Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
$dir=Join-Path $env:LOCALAPPDATA 'Orchester'
$exe=Join-Path $dir 'Orchester.ModelDock.exe'
$source=Join-Path $PSScriptRoot 'ModelDock.cs'
$stage=Join-Path $dir 'Orchester.ModelDock.build.exe'
if($BuildOnly){$stage=Join-Path (Get-Location).Path 'Orchester.ModelDock.test.exe'}
$view=Join-Path $PSScriptRoot 'SelectionView.cs'
$preview=Join-Path $PSScriptRoot 'Preview.cs'
$collaborators=Join-Path $PSScriptRoot 'Collaborators.cs'
$defines=@()
if($BuildOnly){
    $fixture=Join-Path (Get-Location).Path 'Orchester.ModelDock.MockWorker.exe'
    $fixtureSource=Join-Path $PSScriptRoot 'tests\MockWorker.cs'
    & "$fx\csc.exe" /nologo /codepage:65001 /target:exe /platform:x64 /optimize+ "/out:$fixture" /r:System.Web.Extensions.dll $fixtureSource
    if($LASTEXITCODE){throw 'Fixture build failed'}
    $defines=@('/define:DOCK_TESTS')
} elseif(!(Test-Path -LiteralPath "$dir\orchester-desktop.exe")){throw "Install Orchester first"}
& "$fx\csc.exe" /nologo /codepage:65001 /target:winexe /platform:x64 /optimize+ "/out:$stage" /r:System.Xaml.dll "/r:$fx\WPF\PresentationFramework.dll" "/r:$fx\WPF\PresentationCore.dll" /r:System.Drawing.dll /r:System.Windows.Forms.dll /r:System.Web.Extensions.dll "/r:$fx\WPF\WindowsBase.dll" "/r:$fx\WPF\UIAutomationTypes.dll" "/r:$fx\WPF\UIAutomationClient.dll" @defines $source $view $preview $collaborators "$PSScriptRoot\Direct.cs" "$PSScriptRoot\ThreadChat.cs"
if($LASTEXITCODE){throw 'Build failed'}
if($BuildOnly){Write-Output $stage;return}
Get-Process -Name Orchester.ModelDock -ErrorAction SilentlyContinue | Where-Object {$_.Path -eq $exe} | ForEach-Object { Stop-Process -Id $_.Id; [void]$_.WaitForExit(4000) }
Copy-Item -LiteralPath $stage -Destination $exe -Force
Remove-Item -LiteralPath $stage -Force
Write-Output $exe
