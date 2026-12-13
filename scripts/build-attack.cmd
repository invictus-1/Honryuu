@echo off
rem Builds the attack test (engine\attack) into %USERPROFILE%\Dev\honryuu-deps\build\attack.
rem Needs OpenSSL built first (build-openssl.cmd).
setlocal
set DEPS=%USERPROFILE%\Dev\honryuu-deps
set PATH=C:\Windows\system32;C:\Windows;C:\Windows\System32\Wbem
call "C:\Program Files\Microsoft Visual Studio\2022\Community\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1
set PATH=%LOCALAPPDATA%\Programs\Python\Python312\Scripts;%PATH%
cmake -S "%~dp0..\engine" -B "%DEPS%\build\attack" -G Ninja -DCMAKE_BUILD_TYPE=Release -DHONRYUU_ATTACK=ON || exit /b 1
cmake --build "%DEPS%\build\attack" --target attack_torrent attack_magnet attack_tracker attack_http attack_resume attack_live || exit /b 1
echo ATTACK-OK
