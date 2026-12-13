@echo off
rem Builds libtorrent and the wall (engine\) into %USERPROFILE%\Dev\honryuu-deps\build\engine.
rem Needs OpenSSL built first (build-openssl.cmd).
setlocal
set DEPS=%USERPROFILE%\Dev\honryuu-deps
set PATH=C:\Windows\system32;C:\Windows;C:\Windows\System32\Wbem
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set PATH=%LOCALAPPDATA%\Programs\Python\Python312\Scripts;%PATH%
cmake -S "%~dp0..\engine" -B "%DEPS%\build\engine" -G Ninja -DCMAKE_BUILD_TYPE=Release || exit /b 1
cmake --build "%DEPS%\build\engine" --target honryuu_wall || exit /b 1
echo ENGINE-OK
