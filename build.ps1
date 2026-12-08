param([switch]$Test)
$ErrorActionPreference = 'Stop'
$projectRoot = $PSScriptRoot
$toolchainRoot = Join-Path (Split-Path $projectRoot -Parent) '.toolchain'
if (Test-Path -LiteralPath (Join-Path $toolchainRoot 'cargo\bin\cargo.exe')) {
    $env:CARGO_HOME = Join-Path $toolchainRoot 'cargo'
    $env:RUSTUP_HOME = Join-Path $toolchainRoot 'rustup'
    $cargoCommand = Join-Path $env:CARGO_HOME 'bin\cargo.exe'
} else { $cargoCommand = 'cargo' }
Push-Location $projectRoot
try {
    if ($Test) {
        & $cargoCommand test --locked
        if ($LASTEXITCODE -ne 0) { throw 'テストに失敗しました' }
    }
    & $cargoCommand build --release --locked
    if ($LASTEXITCODE -ne 0) { throw 'ビルドに失敗しました' }
    $outputDirectory = Join-Path $projectRoot 'dist'
    New-Item -ItemType Directory -Path $outputDirectory -Force | Out-Null
    $executable = Join-Path $projectRoot 'target\release\poe-chat-rust.exe'
    $destination = Join-Path $outputDirectory 'ぽえちゃっと.exe'
    try { Copy-Item -LiteralPath $executable -Destination $destination -Force -ErrorAction Stop } catch {
        $previous = Join-Path $outputDirectory ('ぽえちゃっと.previous-'+[guid]::NewGuid().ToString('N')+'.exe')
        try {
            Move-Item -LiteralPath $destination -Destination $previous -ErrorAction Stop
            try { Copy-Item -LiteralPath $executable -Destination $destination -Force -ErrorAction Stop } catch {
                Move-Item -LiteralPath $previous -Destination $destination -ErrorAction Stop
                throw
            }
        } catch {
            $destination = Join-Path $outputDirectory 'ぽえちゃっと-更新版.exe'
            Copy-Item -LiteralPath $executable -Destination $destination -Force
        }
    }
    try {
        Copy-Item -LiteralPath $executable -Destination (Join-Path $outputDirectory 'poe-chat-rust.exe') -ErrorAction Stop
    } catch {
        Write-Warning '旧ファイル名のexeが使用中です。新しい「ぽえちゃっと.exe」を起動してください。'
    }
    foreach ($name in @('README.md','LICENSE','CHANGELOG.md','KNOWN_ISSUES.md')) {
        Copy-Item -LiteralPath (Join-Path $projectRoot $name) -Destination $outputDirectory -Force
    }
    $version = [regex]::Match((Get-Content -LiteralPath (Join-Path $projectRoot 'Cargo.toml') -Raw),'(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
    $info = @{version=$version;platform='windows-x64';sha256=(Get-FileHash -LiteralPath $executable).Hash.ToLowerInvariant();builtAtUtc=(Get-Date).ToUniversalTime().ToString('o')}
    [IO.File]::WriteAllText((Join-Path $projectRoot 'target\release\build-info.json'),($info | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
    Write-Output "ビルド完了: $destination"
} finally { Pop-Location }
