# Run after cargo test --lib content_crypto:: on the same source snapshot.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
Set-Location (Split-Path $PSScriptRoot -Parent)
$exe = (Get-ChildItem 'target\debug\deps\folderspan_headless_rust-*.exe' |
    Sort-Object LastWriteTime -Descending | Select-Object -First 1).FullName
if (-not $exe) { throw 'Build the content crypto tests first' }
$root = Join-Path $env:TEMP ('folderspan-crypto-acl-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $root | Out-Null
$oldBridge = $env:FOLDERSPAN_CONTENT_CRYPTO_BRIDGE
try {
    $plain = Join-Path $root 'plain'
    $cipher = Join-Path $root 'cipher'
    $target = Join-Path $root 'target'
    [IO.File]::WriteAllText($plain, 'synthetic plaintext')
    [IO.File]::WriteAllText($target, 'previous')
    $key = [Convert]::ToBase64String([byte[]](0..31))
    $requests = @(
        (@{op='encrypt'; source=$plain; destination=$cipher; key=$key; scope='fixture'} | ConvertTo-Json -Compress)
        (@{op='decrypt'; source=$cipher; destination=$target; key=$key; scope='fixture'} | ConvertTo-Json -Compress)
        '{"op":"quit"}'
    )
    $requestFile = Join-Path $root 'requests.jsonl'
    $log = Join-Path $root 'bridge.log'
    [IO.File]::WriteAllText($requestFile, ($requests -join "`n") + "`n", (New-Object Text.UTF8Encoding($false)))
    $env:FOLDERSPAN_CONTENT_CRYPTO_BRIDGE = '1'
    & cmd.exe /c ('""' + $exe + '" --exact content_crypto::tests::contract_bridge --ignored --nocapture < "' +
        $requestFile + '" > "' + $log + '" 2>&1"')
    if ($LASTEXITCODE -ne 0) {
        Get-Content $log
        throw 'Content format bridge failed'
    }
    $results = @(Get-Content $log | Where-Object { $_ -like '@CLOUD@*' } |
        ForEach-Object { $_.Substring(7) | ConvertFrom-Json })
    if ($results.Count -ne 2 -or ($results | Where-Object { $_.status -ne 200 })) {
        Get-Content $log
        throw 'Content encryption or publication failed'
    }
    if ([IO.File]::ReadAllText($target) -ne 'synthetic plaintext') { throw 'Wrong published bytes' }
    $acl = Get-Acl $target
    $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
    if (-not $acl.AreAccessRulesProtected -or $acl.Access.Count -ne 1) { throw 'Output ACL is not private' }
    foreach ($rule in $acl.Access) {
        if ($rule.IdentityReference.Translate([Security.Principal.SecurityIdentifier]).Value -ne $sid.Value -or
            $rule.IsInherited -or $rule.AccessControlType -ne 'Allow' -or
            ($rule.FileSystemRights -band [Security.AccessControl.FileSystemRights]::FullControl) -ne
            [Security.AccessControl.FileSystemRights]::FullControl) { throw 'Unexpected output ACL rule' }
    }
    Write-Output 'Atomic replacement and protected owner-only output ACL passed'
} finally {
    $env:FOLDERSPAN_CONTENT_CRYPTO_BRIDGE = $oldBridge
    Remove-Item $root -Recurse -Force
}
