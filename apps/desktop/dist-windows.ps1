$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
Set-Location $PSScriptRoot
cargo build --release --locked
$version = (cargo metadata --locked --format-version 1 --no-deps | ConvertFrom-Json).packages.Where({ $_.name -eq 'z-torrent-desktop' }).version
$out = 'target/dist/windows-x64'
New-Item -ItemType Directory -Force $out | Out-Null
$stage = New-Item -ItemType Directory -Path (Join-Path $env:TEMP ([guid]::NewGuid().ToString()))
try {
    Copy-Item ../../target/release/z-torrent-desktop.exe $stage.FullName
    vpk pack -u ZTorrent -v $version -p $stage.FullName -e z-torrent-desktop.exe --packTitle Z-Torrent --icon icons/app.ico -o $out
    if (!(Test-Path "$out/*Setup.exe")) { throw 'Missing setup executable' }
    Get-ChildItem "$out/*" -Include *Setup.exe,*.nupkg | Get-FileHash -Algorithm SHA256 |
        ForEach-Object { "$($_.Hash)  $(Split-Path -Leaf $_.Path)" } | Set-Content "$out/SHA256SUMS-windows" -Encoding ascii
} finally {
    Remove-Item -LiteralPath $stage.FullName -Recurse -Force
}
