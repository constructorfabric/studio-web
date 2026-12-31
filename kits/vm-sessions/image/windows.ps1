#ps1_sysnative
# Cloudbase-Init executes this on a licensed, operator-prepared Windows image.
$ErrorActionPreference = 'Stop'
$config = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String('__CONFIG__')) | ConvertFrom-Json
$port = [uint16]$config.port
$source = [string][ipaddress]$config.backend
if ($config.backend_source) {
    # backend_cidr where the backend's address moves: a private IPv4 network.
    if ($config.backend_source -notmatch '^\d{1,3}(\.\d{1,3}){3}/(1[6-9]|2\d|3[0-2])$') { throw 'Invalid backend network' }
    $source = [string]$config.backend_source
}
Set-NetFirewallProfile -Profile Domain,Private,Public -Enabled True -DefaultInboundAction Block
New-NetFirewallRule -DisplayName 'Studio metadata isolation' -Direction Outbound -Action Block -RemoteAddress 169.254.169.254 | Out-Null
New-NetFirewallRule -DisplayName 'Studio session gate' -Direction Inbound -Protocol TCP -LocalPort $port -RemoteAddress $source -Action Allow | Out-Null
Set-ItemProperty -LiteralPath 'HKLM:\System\CurrentControlSet\Control\Terminal Server' -Name fDenyTSConnections -Value 1
$disk = @(Get-Disk | Where-Object { !$_.IsBoot -and !$_.IsSystem -and $_.SerialNumber.Trim() -eq $config.serial })
if ($disk.Count -ne 1) { throw 'Expected exactly one workspace disk' }
$number = $disk[0].Number
Set-Disk -Number $number -IsOffline $false
Set-Disk -Number $number -IsReadOnly $false
if ($disk[0].PartitionStyle -eq 'RAW') {
    if (!$config.new) { throw 'Refusing to initialize an existing workspace' }
    Initialize-Disk -Number $number -PartitionStyle GPT
    New-Partition -DiskNumber $number -UseMaximumSize -DriveLetter W |
        Format-Volume -FileSystem NTFS -NewFileSystemLabel Studio -Confirm:$false | Out-Null
} else {
    $data = @(Get-Partition -DiskNumber $number | Where-Object { $_.Type -eq 'Basic' })
    if ($data.Count -ne 1 -or ($data[0] | Get-Volume).FileSystem -ne 'NTFS') { throw 'Unexpected workspace filesystem' }
    if ($data[0].DriveLetter -ne 'W') { $data[0] | Set-Partition -NewDriveLetter W }
}
# Only the image's fixed launcher may consume the environment. No command-line secrets.
$launcher = 'C:\Program Files\Studio\session-gate.exe'
if (!(Test-Path -LiteralPath $launcher -PathType Leaf)) { throw 'Session gate missing from Windows image' }
foreach ($line in $config.env) {
    $pair = $line -split '=', 2
    if ($pair[0] -cmatch '^STUDIO_[A-Z0-9_]+$') {
        [Environment]::SetEnvironmentVariable($pair[0], $pair[1], 'Process')
    }
}
Start-Process -FilePath $launcher -ArgumentList @('--workspace', 'W:\', '--port', $port) -WindowStyle Hidden
