param([switch]$SkipBuild)
$ErrorActionPreference = 'Stop'
$projectRoot = [IO.Path]::GetFullPath($PSScriptRoot)
if (-not $SkipBuild) { & (Join-Path $projectRoot 'build.ps1') -Test }
$toolchainRoot = Join-Path (Split-Path $projectRoot -Parent) '.toolchain'
if (Test-Path -LiteralPath (Join-Path $toolchainRoot 'cargo\bin\cargo.exe')) {
    $env:CARGO_HOME = Join-Path $toolchainRoot 'cargo'
    $env:RUSTUP_HOME = Join-Path $toolchainRoot 'rustup'
    $cargoCommand = Join-Path $env:CARGO_HOME 'bin\cargo.exe'
} else { $cargoCommand = 'cargo' }
$manifest = Get-Content -LiteralPath (Join-Path $projectRoot 'Cargo.toml') -Raw
$version = [regex]::Match($manifest,'(?m)^version\s*=\s*"([^"]+)"').Groups[1].Value
if ($version -notmatch '^\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?$') { throw 'バージョンを確認できません' }
$releaseRoot = Join-Path $projectRoot "release\$version"
$stage = Join-Path $releaseRoot ('stage-'+[guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $stage -Force | Out-Null
$notices = Join-Path $stage 'THIRD_PARTY_NOTICES.txt'
& (Join-Path $projectRoot 'tools\generate-notices.ps1') -Cargo $cargoCommand -OutputPath $notices
$executable = Join-Path $projectRoot 'target\release\poe-chat-rust.exe'
$buildInfo = Join-Path $projectRoot 'target\release\build-info.json'
$info = Get-Content -LiteralPath $buildInfo -Raw | ConvertFrom-Json
if ($info.version -ne $version -or $info.sha256 -ne (Get-FileHash -LiteralPath $executable).Hash.ToLowerInvariant()) { throw 'ビルド情報と実行ファイルが一致しません。build.ps1を実行してください' }
Copy-Item -LiteralPath $executable -Destination (Join-Path $stage 'ぽえちゃっと.exe')
Copy-Item -LiteralPath $buildInfo -Destination (Join-Path $stage 'BUILD_INFO.json')
$documents = @('README.md','LICENSE','CHANGELOG.md','KNOWN_ISSUES.md')
foreach ($name in $documents) { Copy-Item -LiteralPath (Join-Path $projectRoot $name) -Destination $stage }
$allowed = @('ぽえちゃっと.exe','THIRD_PARTY_NOTICES.txt','BUILD_INFO.json') + $documents
$actual = @(Get-ChildItem -LiteralPath $stage -File | Select-Object -ExpandProperty Name)
if (@(Compare-Object ($allowed | Sort-Object) ($actual | Sort-Object)).Count -gt 0) { throw '配布物に想定外のファイルがあります' }
$zipName = "poechat-$version-windows-x64.zip"
$zipPath = Join-Path $releaseRoot $zipName
Compress-Archive -LiteralPath @($allowed | ForEach-Object { Join-Path $stage $_ }) -DestinationPath $zipPath -Force
$hashes = @(
    "$((Get-FileHash -LiteralPath $zipPath -Algorithm SHA256).Hash.ToLowerInvariant())  $zipName"
    "$((Get-FileHash -LiteralPath (Join-Path $stage 'ぽえちゃっと.exe') -Algorithm SHA256).Hash.ToLowerInvariant())  ぽえちゃっと.exe"
)
[IO.File]::WriteAllLines((Join-Path $releaseRoot 'SHA256SUMS.txt'),$hashes,[Text.UTF8Encoding]::new($false))
# 従来の配布ファイル名も同じ公開用ZIPにそろえる。
Copy-Item -LiteralPath $zipPath -Destination (Join-Path $projectRoot 'ぽえちゃっと-windows-x64.zip') -Force
Copy-Item -LiteralPath $zipPath -Destination (Join-Path $projectRoot 'poe-chat-rust-windows-x64.zip') -Force
Copy-Item -LiteralPath $notices -Destination (Join-Path $projectRoot 'THIRD_PARTY_NOTICES.txt') -Force
Copy-Item -LiteralPath $notices -Destination (Join-Path $projectRoot 'dist\THIRD_PARTY_NOTICES.txt') -Force
Write-Output "公開用ZIP: $zipPath"
Write-Output "チェックサム: $releaseRoot\SHA256SUMS.txt"
$resolvedStage = [IO.Path]::GetFullPath($stage)
$resolvedRelease = [IO.Path]::GetFullPath($releaseRoot)
if (-not $resolvedStage.StartsWith($resolvedRelease+[IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or (Split-Path $resolvedStage -Leaf) -notlike 'stage-*') { throw '作業フォルダーの削除範囲が不正です' }
if ((Get-Item -LiteralPath $resolvedStage).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw '作業フォルダーがリンクになっています' }
Remove-Item -LiteralPath $resolvedStage -Recurse -Force
