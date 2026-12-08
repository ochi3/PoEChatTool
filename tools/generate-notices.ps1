param([Parameter(Mandatory)][string]$Cargo, [Parameter(Mandatory)][string]$OutputPath)
$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path $PSScriptRoot -Parent
$raw = & $Cargo metadata --format-version 1 --locked --offline --filter-platform x86_64-pc-windows-msvc --manifest-path (Join-Path $projectRoot 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw '依存関係を取得できません' }
$metadata = ($raw -join "`n") | ConvertFrom-Json -Depth 100
$packages = @{}
$nodes = @{}
foreach ($record in $metadata.packages) { $packages[$record.id] = $record }
foreach ($record in $metadata.resolve.nodes) { $nodes[$record.id] = $record }
$seen = [Collections.Generic.HashSet[string]]::new()
$pending = [Collections.Generic.Stack[string]]::new()
$pending.Push($metadata.resolve.root)
while ($pending.Count -gt 0) {
    $packageId = $pending.Pop()
    if (-not $seen.Add($packageId)) { continue }
    foreach ($dependency in $nodes[$packageId].deps) {
        if (@($dependency.dep_kinds | Where-Object kind -ne 'dev').Count -gt 0) { $pending.Push($dependency.pkg) }
    }
}
$records = @($seen | Where-Object { $_ -ne $metadata.resolve.root } | ForEach-Object { $packages[$_] } | Sort-Object name,version)
$text = [Text.StringBuilder]::new()
[void]$text.AppendLine('ぽえちゃっと — 依存ライブラリの著作権・ライセンス表記')
[void]$text.AppendLine('Cargo.lockのWindows向け通常依存・ビルド依存から収集。テスト専用依存は含みません。')
[void]$text.AppendLine('本体のライセンスは同梱のLICENSEを参照してください。')
$missing = [Collections.Generic.List[string]]::new()
$supplements = Get-Content -LiteralPath (Join-Path $projectRoot 'third_party_licenses\sources.json') -Raw | ConvertFrom-Json
foreach ($record in $records) {
    $crateRoot = Split-Path $record.manifest_path -Parent
    $licenseFiles = @(Get-ChildItem -LiteralPath $crateRoot -Recurse -File | Where-Object {
        ($_.Name -match '(?i)licen[cs]e|^(copying|notice|copyright)([-._].*)?$' -and $_.Extension -notin @('.rs','.toml','.json')) -or
        ($record.name -eq 'epaint_default_fonts' -and $_.Extension -eq '.txt')
    })
    $supplement = @($supplements | Where-Object { "$($record.name)@$($record.version)" -in $_.packages })
    foreach ($entry in $supplement) {
        foreach ($name in $entry.files) { $licenseFiles += Get-Item -LiteralPath (Join-Path $projectRoot "third_party_licenses\$($entry.directory)\$name") }
    }
    if ($record.license_file -and (Test-Path -LiteralPath $record.license_file)) { $licenseFiles += Get-Item -LiteralPath $record.license_file }
    $licenseFiles = @($licenseFiles | Sort-Object FullName -Unique)
    [void]$text.AppendLine("`n============================================================")
    [void]$text.AppendLine("$($record.name) $($record.version)")
    [void]$text.AppendLine("SPDX: $($record.license)")
    [void]$text.AppendLine("Source: https://crates.io/crates/$($record.name)/$($record.version)")
    $included = 0
    foreach ($file in $licenseFiles) {
        if ($file.Length -gt 2MB) { continue }
        try { $content = [IO.File]::ReadAllText($file.FullName, [Text.UTF8Encoding]::new($false,$true)) } catch { continue }
        if ($content.Contains([char]0)) { continue }
        $relative = if ($file.FullName.StartsWith($crateRoot+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) {
            [IO.Path]::GetRelativePath($crateRoot,$file.FullName).Replace('\','/')
        } else { 'upstream/'+$file.Name }
        [void]$text.AppendLine("`n--- $relative ---")
        [void]$text.AppendLine($content.TrimEnd())
        $included++
    }
    if ($included -eq 0) { $missing.Add("$($record.name) $($record.version)") }
}
if ($missing.Count -gt 0) { throw "ライセンス本文が見つかりません: $($missing -join ', ')" }
[IO.File]::WriteAllText($OutputPath,$text.ToString(),[Text.UTF8Encoding]::new($false))
Write-Output "ライセンス表記: $($records.Count) パッケージ"
