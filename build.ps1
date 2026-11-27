param([switch]$Test, [Alias("Diagnostics")][switch]$Benchmark, [string]$Output)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
if (!$Output) { $Output = Join-Path $root "CatHide.exe" }
$Output = [System.IO.Path]::GetFullPath($Output)
$benchmarkFlag = if ($Benchmark) { "/DCATHIDE_BENCHMARK" } else { "" }
$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
if (!(Test-Path -LiteralPath $vswhere)) { throw '请安装 Visual Studio Build Tools（使用 C++ 的桌面开发）和 Windows SDK。' }
$vs = & $vswhere -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
if (!$vs) { throw '没有找到 MSVC C++ x64 工具链。' }
New-Item -ItemType Directory -Force -Path "$root\build" | Out-Null
$setup = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$lines = @(
 '@echo off',
 ('call "{0}" >nul' -f $setup),
 ('cd /d "{0}\build"' -f $root),
 ('rc /nologo /i "{0}\assets" /fo CatHide.res "{0}\assets\CatHide.rc"' -f $root),
 'if not %errorlevel%==0 exit /b %errorlevel%',
 ('cl /nologo /std:c++17 /utf-8 /EHsc /O2 /MT /W4 /DNOMINMAX /DUNICODE /D_UNICODE /DWIN32_LEAN_AND_MEAN {2} /Fe:"{1}" "{0}\src\App.cpp" "{0}\src\Render.cpp" "{0}\src\InlineEdit.cpp" "{0}\src\Core.cpp" "{0}\src\ImageIO.cpp" CatHide.res /link /SUBSYSTEM:WINDOWS /MANIFEST:NO /OPT:REF /OPT:ICF d3d11.lib dxgi.lib dxguid.lib d2d1.lib dwrite.lib dwmapi.lib windowscodecs.lib ole32.lib oleaut32.lib shell32.lib shlwapi.lib user32.lib gdi32.lib advapi32.lib uuid.lib comctl32.lib imm32.lib' -f $root,$Output,$benchmarkFlag),
 'if not %errorlevel%==0 exit /b %errorlevel%'
)
if ($Test) {
 $lines += ('cl /nologo /std:c++17 /utf-8 /EHsc /O2 /MT /W4 /DNOMINMAX /DUNICODE /D_UNICODE /DWIN32_LEAN_AND_MEAN /Fe:"{0}\build\CoreTests.exe" "{0}\tests\CoreTests.cpp" "{0}\src\Core.cpp" "{0}\src\ImageIO.cpp" /link windowscodecs.lib ole32.lib oleaut32.lib shell32.lib shlwapi.lib user32.lib gdi32.lib uuid.lib' -f $root)
 $lines += 'if not %errorlevel%==0 exit /b %errorlevel%'
 $lines += ('"{0}\build\CoreTests.exe" "{0}\build"' -f $root)
 $lines += 'if not %errorlevel%==0 exit /b %errorlevel%'
}
$batch = Join-Path $root 'build\compile.cmd'
$lines | Set-Content -LiteralPath $batch -Encoding utf8
$originalPath = $env:Path
$env:Path = $env:Path.Replace('"', '')
try { & cmd.exe /d /c "`"$batch`"" } finally { $env:Path = $originalPath }
if ($LASTEXITCODE -ne 0) { throw "构建失败，退出码 $LASTEXITCODE" }
Write-Host "已生成 $Output"


