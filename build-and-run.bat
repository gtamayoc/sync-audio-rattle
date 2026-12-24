@echo off
cd /d "%~dp0"
echo Compilando sync-audio-rattle en modo release...
cargo build --release
if errorlevel 1 (
    echo.
    echo Error al compilar. Revisa los mensajes anteriores.
    pause
    exit /b 1
)
echo.
echo Iniciando sync-audio-rattle.exe...
start "" "%~dp0target\release\sync-audio-rattle.exe"
exit /b 0
