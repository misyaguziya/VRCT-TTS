# makensis writes the three redistributable x64 DLLs into the installer.
param([Parameter(Mandatory)][string]$OutputFile)
$ErrorActionPreference = 'Stop'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw 'Visual C++ x64 build tools were not found' }
$version = (Get-Content (Join-Path $vs 'VC\Auxiliary\Build\Microsoft.VCRedistVersion.default.txt') -Raw).Trim()
$crt = Get-Item (Join-Path $vs "VC\Redist\MSVC\$version\x64\Microsoft.VC*.CRT\vcruntime140.dll")
[IO.File]::WriteAllText($OutputFile, $crt.DirectoryName)
