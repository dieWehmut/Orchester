[CmdletBinding()]
param(
 [ValidateSet('start','status','codes','refresh','stop','firewall','remove-firewall')][string]$Action='start',
 [ValidateSet('Orchester','Entwurf','Sandkasten','Selbstlauf')][string]$App,
 [string]$Distribution='Ubuntu-22.04'
)
$ErrorActionPreference='Stop'
$node=(Get-Command node.exe -CommandType Application | Select-Object -First 1).Source
$module=Join-Path $PSScriptRoot 'gateway.mjs'
$stateDir=Join-Path $env:LOCALAPPDATA 'Orchester-LAN'
$stateFile=Join-Path $stateDir 'gateway.pid'
# CLI and the controller operate on the same four WSL workspaces.
function Invoke-Hosts([string]$operation) {
    $target=@()
    if ($App) { $target+=@($App) }
    & wsl.exe -d $Distribution --exec bash -lc 'exec bash "$HOME/project/Orchester/werkzeug/mobile/lan/hosts.sh" "$@"' lan $operation @target
    if ($LASTEXITCODE) { throw "$operation on $Distribution failed." }
}
function Get-LanProcess {
    if (!(Test-Path -LiteralPath $stateFile)) { return }
    $n=[int](Get-Content -LiteralPath $stateFile -Raw)
    if($n -le 0){return}
    $item=Get-CimInstance -ClassName Win32_Process -Filter "ProcessId=$n" -ErrorAction SilentlyContinue
    if ($item -and $item.ExecutablePath -eq $node -and $item.CommandLine.Contains('"'+$module+'"')) {return $item}
}
if($Action -in @('firewall','remove-firewall')){
    $tool=Join-Path $PSScriptRoot 'firewall.ps1'
    $options=@('-NoProfile','-NonInteractive','-ExecutionPolicy','RemoteSigned','-File',('"'+$tool+'"'),'-NodePath',('"'+$node+'"'))
    if ($Action -eq 'remove-firewall'){ $options+='-Remove' }
    $run=Start-Process -FilePath "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -WindowStyle Hidden -Verb RunAs -ArgumentList $options -Wait -PassThru
    if ($run.ExitCode -ne 0){throw "Could not change the two Android firewall rules."}
    return
}
if($Action -in @('refresh','codes')){
    if($Action -eq 'refresh'){
        if(!$App){throw 'Specify one -App for refresh.'}
        Invoke-Hosts 'refresh'
    }
    Invoke-Hosts 'codes'
    return
}
$gateway=Get-LanProcess
if($Action -eq 'stop'){
    if(!$App -and $gateway){ Stop-Process -Id $gateway.ProcessId -ErrorAction Stop }
    Invoke-Hosts 'stop'
    return
}
if($Action -eq 'start'){
    Invoke-Hosts 'start'
    if(!$gateway){
        New-Item -ItemType Directory -Force -Path $stateDir | Out-Null
        $outFile=Join-Path $stateDir 'ports.log'
        $errFile=Join-Path $stateDir 'startup.log'
        $job=Start-Process -FilePath $node -WorkingDirectory $PSScriptRoot -ArgumentList ('"'+$module+'"') -WindowStyle Hidden -PassThru -RedirectStandardOutput $outFile -RedirectStandardError $errFile
        Start-Sleep -Milliseconds 900
        if($job.HasExited){ Get-Content -LiteralPath $errFile -Tail 15;throw "LAN gateway did not start" }
        Set-Content -LiteralPath $stateFile -Value $job.Id -Encoding ASCII
        $gateway=Get-LanProcess
    }
}
if ($gateway) { Get-Content -LiteralPath (Join-Path $stateDir 'ports.log') -Tail 4 }
else {Write-Host 'Windows LAN entry is offline'}
Invoke-Hosts 'status'
