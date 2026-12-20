param([Parameter(Mandatory)][string]$OutDir)
$ErrorActionPreference = 'Stop'
$node = (Get-Command node.exe -ErrorAction Stop).Source
if ([int](& $node -p 'process.versions.node.split(".")[0]') -lt 22) {throw 'Node.js 22+ required'}
$null = New-Item -ItemType Directory -Path $OutDir -Force
$OutDir = (Resolve-Path -LiteralPath $OutDir).ProviderPath
$fx = Join-Path $env:WINDIR 'Microsoft.NET\Framework64\v4.0.30319'
& "$fx\csc.exe" /nologo /codepage:65001 /target:exe /platform:x64 /optimize+ "/out:$OutDir\Orchester.Cli.exe" "$PSScriptRoot\Cli.cs"
if ($LASTEXITCODE) {throw 'CLI bridge build failed'}
& "$fx\csc.exe" /nologo /codepage:65001 /target:winexe /platform:x64 /optimize+ /r:System.Windows.Forms.dll "/out:$OutDir\ChatGPT.Orchester.exe" "$PSScriptRoot\StartChatGPT.cs"
if ($LASTEXITCODE) {throw 'Launcher build failed'}
[IO.File]::WriteAllText("$OutDir\node.path",$node,[Text.UTF8Encoding]::new($false))
foreach ($name in 'bridge.mjs','router.mjs','gateway.mjs','history.mjs') {
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot $name) -Destination $OutDir -Force
}
