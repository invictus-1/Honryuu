@echo off
rem Builds OpenSSL 3.5.10 as a static library (no assembler, so no NASM needed).
rem Sources unpacked in %DEPS%\src\openssl, result in %DEPS%\out\openssl.
rem Usage: build-openssl.cmd <new empty build folder name>
rem The library keeps the folders it's told here, and looks for its settings in them. So they're made-up
rem ones that only an administrator could make, and not those of this PC.
setlocal
set DEPS=%USERPROFILE%\Dev\honryuu-deps
rem nmake fails with "out of environment space" if PATH is very long
set PATH=C:\Windows\system32;C:\Windows;C:\Windows\System32\Wbem
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set PATH=%DEPS%\tools\perl\perl\bin;%PATH%
mkdir "%DEPS%\build\%1" || exit /b 1
cd /d "%DEPS%\build\%1" || exit /b 1
perl "%DEPS%\src\openssl\openssl-3.5.10\Configure" VC-WIN64A no-asm no-shared no-tests no-docs no-apps no-module no-legacy no-engine no-filenames --prefix="C:\Program Files\Honryuu\openssl" --openssldir="C:\Program Files\Honryuu\openssl\ssl" || exit /b 1
rem nmake stops with "out of environment space" on the 43 KB DEPS line, which is
rem only a list of dependency files and isn't used by any build rule
perl -i -pe "s/^DEPS=.*/DEPS=/" makefile || exit /b 1
nmake /nologo build_libs || exit /b 1
nmake /nologo install_dev "INSTALLTOP=%DEPS%\out\openssl" || exit /b 1
echo OPENSSL-OK
