@echo off
rem Сборка C+ Cleaner. Нужны: Rust (stable-x86_64-pc-windows-msvc) и MSVC (E:\BuildTools\msvc).
rem Результат: %OUT%\cplus-cleaner.exe (по умолчанию target\release рядом с исходниками).
setlocal
if exist "E:\BuildTools\msvc\setup_x64.bat" call "E:\BuildTools\msvc\setup_x64.bat"
if exist "E:\BuildTools\rust\cargo\bin" set "PATH=E:\BuildTools\rust\cargo\bin;%PATH%"
if "%CARGO_TARGET_DIR%"=="" set "CARGO_TARGET_DIR=%~dp0target"
cd /d "%~dp0"
cargo build --release
exit /b %ERRORLEVEL%
