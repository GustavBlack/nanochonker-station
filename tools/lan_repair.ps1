param(
    [int]$Port = 8080,
    [ValidateSet('Add','Remove')]
    [string]$Action = 'Add'
)

# NanoChonker Station — one-time elevated LAN firewall setup.
# Ensures (or removes) the Windows Firewall Inbound Allow rule for TCP 8080.

$ErrorActionPreference = 'Stop'
$result = Join-Path $PSScriptRoot 'lan_repair.result'
$ruleName = "NanoChonker Station $Port"

try {
    if ($Action -eq 'Add') {
        Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
        New-NetFirewallRule -DisplayName $ruleName `
            -Direction Inbound `
            -Protocol TCP `
            -LocalPort $Port `
            -Action Allow `
            -Profile Any `
            -Enabled True | Out-Null
    } else {
        Get-NetFirewallRule -DisplayName $ruleName -ErrorAction SilentlyContinue | Remove-NetFirewallRule -ErrorAction SilentlyContinue
    }
    'ok' | Set-Content -Path $result -Encoding ascii
} catch {
    $_.Exception.Message | Set-Content -Path $result -Encoding ascii
}
