@echo off
rem Compila claude-notif.exe. El toolchain GNU trae dlltool en self-contained, pero rustc lo busca en el PATH.
set "PATH=%USERPROFILE%\.cargo\bin;%USERPROFILE%\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin\self-contained;%PATH%"
cd /d "%~dp0"
cargo %*
