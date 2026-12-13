# Windows PowerShell. Installs only the two narrowly scoped Android rules.
[CmdletBinding()]
param(
    [Parameter(Mandatory=$true)][string]$NodePath,
    [switch]$Remove
)
$ErrorActionPreference="Stop"
$identity=[Security.Principal.WindowsIdentity]::GetCurrent()
if(!([Security.Principal.WindowsPrincipal]::new($identity)).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)){
    throw 'Windows administrator confirmation is required for the two inbound rules.'
}
$names=@('Orchester.Companion.TCP.v1','Orchester.Companion.UDP.v1')
if($Remove) {
    foreach($name in $names){
        $rule=Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
        if($rule -and $rule.Group -eq 'Orchester Companion'){ Remove-NetFirewallRule -Name $name }
    }
    return
}
$node=Get-Item -LiteralPath $NodePath
if ($node.Name -ne 'node.exe' -or $node.FullName -notmatch '^[A-Za-z]:\\' -or $node.PSIsContainer){throw "Expected installed node.exe"}
$ips=@(Get-NetIPConfiguration | Where-Object {$_.NetAdapter.Status -eq 'Up' -and $_.IPv4DefaultGateway} | ForEach-Object {$_.IPv4Address} | Where-Object {$_.IPAddress -match '^(10\.|192\.168\.|172\.(1[6-9]|2\d|3[01])\.)'})
if(!$ips.Count){throw "No active IPv4 LAN"}
$src=@($ips | ForEach-Object { "$($_.IPAddress)/$($_.PrefixLength)" })+@('100.64.0.0/10')
# Convert the host/prefix combination to a network literal.
$src=@($src | ForEach-Object {
    $split=$_.Split('/')
    $a=[Net.IPAddress]::Parse($split[0]).GetAddressBytes()
    for($i=0; $i -lt 4; $i++){
        $bits=[Math]::Max(0,[Math]::Min(8,[int]$split[1] - (8*$i)))
        $a[$i]=$a[$i] -band ((255 -shl (8-$bits)) -band 255)
    }
    ($a -join '.')+'/'+$split[1]
})
$common=@{Group='Orchester Companion';Direction='Inbound';Profile='Any';Action='Allow';RemoteAddress=$src;Program=$node.FullName;EdgeTraversalPolicy='Block';Enabled='True'}
foreach($name in $names) {
    $rule=Get-NetFirewallRule -Name $name -ErrorAction SilentlyContinue
    $tcp=$name -match '\.TCP\.'
    $proto=if($tcp){'TCP'}else{'UDP'}
    $ports=if($tcp){@('7337','48124','18082','48921')}else{@('48777')}
    if ($rule) {
        if($rule.Group -ne $common.Group){ throw "Existing rule name belongs to another application" }
        Set-NetFirewallRule -Name $name -Program $node.FullName -Direction Inbound -Profile Any -Action Allow -RemoteAddress $src -Enabled True -Protocol $proto -LocalPort $ports | Out-Null
    } else {
        New-NetFirewallRule @common -Name $name -DisplayName ("Orchester mobile "+$proto) -Protocol $proto -LocalPort $ports | Out-Null
    }
}
