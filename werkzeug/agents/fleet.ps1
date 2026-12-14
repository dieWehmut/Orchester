# Run from the WSL checkout or copy to a Windows tools directory.
$ErrorActionPreference = 'Stop'
$OutputEncoding = [Text.UTF8Encoding]::new($false)
[Console]::OutputEncoding = $OutputEncoding
$distro = 'Ubuntu-22.04'
$scriptPath = (Resolve-Path -LiteralPath $PSScriptRoot).ProviderPath
$prefix = '^\\\\(?:wsl\.localhost|wsl\$)\\Ubuntu-22\.04\\'
if ($scriptPath -match $prefix) {
    $launcher = ($scriptPath -replace $prefix, '/').Replace('\', '/') + '/fleet'
} else {
    $launcher = '/home/han/project/Orchester/werkzeug/agents/fleet'
}
$directory = (Resolve-Path -LiteralPath '.').ProviderPath
if ($directory -match $prefix) {
    $directory = ($directory -replace $prefix, '/').Replace('\', '/')
}
if ($MyInvocation.ExpectingInput) {
    $input | wsl.exe -d $distro --cd $directory --exec bash $launcher @args
} else {
    wsl.exe -d $distro --cd $directory --exec bash $launcher @args
}
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
