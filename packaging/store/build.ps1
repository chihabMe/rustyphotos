# Makes the package for the Microsoft Store. The Store signs it.
# The three names come from Partner Center, under "Product identity".
param(
  [string]$Exe = 'target\release\rustyphotos.exe',
  [string]$Out = 'target\store',
  [string]$Identity = 'RustyPhotos',
  [string]$Publisher = 'CN=RustyPhotos',
  [string]$ShownPublisher = 'RustyPhotos contributors'
)
$ErrorActionPreference = 'Stop'
# The Store refuses versions that start with 0, so 0.3.1 is 1.3.1.0 there, and 1.0.0 will be 2.0.0.0.
$n = (Select-String -Path Cargo.toml -Pattern '^version = "(\d+)\.(\d+)\.(\d+)"').Matches[0].Groups
$version = "$([int]$n[1].Value + 1).$($n[2].Value).$($n[3].Value).0"
$kit = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" |
  Sort-Object { [version]$_.Directory.Parent.Name } | Select-Object -Last 1 -ExpandProperty DirectoryName
$dir = Join-Path $Out 'app'
Remove-Item $Out -Recurse -Force -ErrorAction SilentlyContinue
New-Item "$dir\assets" -ItemType Directory | Out-Null
Copy-Item $Exe "$dir\rustyphotos.exe"
Copy-Item packaging\store\assets\*.png "$dir\assets"
$m = Get-Content packaging\store\AppxManifest.xml -Raw
$m = $m -replace '<!--.*?-->\s*', ''
$m = $m.Replace('SHOWNPUBLISHER', $ShownPublisher).Replace('"IDENTITY"', "`"$Identity`"")
$m = $m.Replace('"PUBLISHER"', "`"$Publisher`"").Replace('"VERSION"', "`"$version`"")
[IO.File]::WriteAllText("$pwd\$dir\AppxManifest.xml", $m)
& "$kit\makepri.exe" createconfig /cf "$Out\pri.xml" /dq en-us /o | Out-Null
& "$kit\makepri.exe" new /pr $dir /cf "$Out\pri.xml" /mn "$dir\AppxManifest.xml" /of "$dir\resources.pri" /o | Out-Null
if ($LASTEXITCODE) { throw 'makepri failed' }
& "$kit\makeappx.exe" pack /d $dir /p "$Out\RustyPhotos.msix" /o | Select-Object -Last 3
if ($LASTEXITCODE) { throw 'makeappx failed' }
Get-Item "$Out\RustyPhotos.msix" | Select-Object Name, Length
