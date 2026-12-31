@echo off
setlocal EnableExtensions
cd /d "%~dp0"
where node >nul 2>nul || (echo Falta Node.js 22.& pause & exit /b 1)
where npm >nul 2>nul || (echo Falta npm.& pause & exit /b 1)
where cargo >nul 2>nul || (echo Falta Rust/Cargo. Instala https://rustup.rs/& pause & exit /b 1)
where go >nul 2>nul || (echo Falta Go. Es necesario para compilar el aprovisionador WARP wgcf.& pause & exit /b 1)

echo [1/7] Instalando dependencias JavaScript reproducibles...
pushd "%~dp0codigo\web"
npm ci || goto js_error

echo [2/7] Generando bundle WhatsApp desde su fuente...
npm run build || goto js_error

echo [3/7] Ejecutando pruebas JavaScript sobre el bundle generado...
npm test || goto js_error
popd

echo [4/7] Compilando aprovisionador WARP por dispositivo (wgcf v2.3.1)...
if not exist "%~dp0wgcf" mkdir "%~dp0wgcf"
go install github.com/ViRb3/wgcf/v2@v2.3.1 || goto go_error
for /f "delims=" %%G in ('go env GOPATH') do set "GOPATH_VALUE=%%G"
if not exist "%GOPATH_VALUE%\bin\wgcf.exe" (echo No se encontro wgcf.exe en Go bin.& goto go_error)
copy /Y "%GOPATH_VALUE%\bin\wgcf.exe" "%~dp0wgcf\wgcf.exe" >nul || goto go_error

echo [5/7] Formateando y probando los modulos Rust independientes...
pushd "%~dp0codigo\host-tests"
cargo fmt --all || goto host_rust_error
cargo test --locked || goto host_rust_error
popd

echo [6/7] Formateando y compilando Fortune Browser...
pushd "%~dp0codigo"
cargo fmt --all || goto rust_error
cargo test --locked || goto rust_error
cargo build --release --locked || goto rust_error
copy /Y "target\release\fortune-browser.exe" "%~dp0FortuneBrowser.exe" >nul || goto rust_error
popd

echo [7/7] Armando el paquete portable...
if exist "%~dp0dist\FortuneBrowser-win64" rmdir /S /Q "%~dp0dist\FortuneBrowser-win64"
mkdir "%~dp0dist\FortuneBrowser-win64" || goto package_error
copy /Y "%~dp0FortuneBrowser.exe" "%~dp0dist\FortuneBrowser-win64\FortuneBrowser.exe" >nul || goto package_error
copy /Y "%~dp0WebView2Loader.dll" "%~dp0dist\FortuneBrowser-win64\WebView2Loader.dll" >nul || goto package_error
xcopy "%~dp0sing-box" "%~dp0dist\FortuneBrowser-win64\sing-box\" /E /I /Y >nul || goto package_error
xcopy "%~dp0wgcf" "%~dp0dist\FortuneBrowser-win64\wgcf\" /E /I /Y >nul || goto package_error
xcopy "%~dp0wa" "%~dp0dist\FortuneBrowser-win64\wa\" /E /I /Y >nul || goto package_error
xcopy "%~dp0lists" "%~dp0dist\FortuneBrowser-win64\lists\" /E /I /Y >nul || goto package_error
copy /Y "%~dp0LEEME.txt" "%~dp0dist\FortuneBrowser-win64\LEEME.txt" >nul || goto package_error
powershell -NoProfile -ExecutionPolicy Bypass -Command "Compress-Archive -Path '%~dp0dist\FortuneBrowser-win64\*' -DestinationPath '%~dp0dist\FortuneBrowser-Windows-x64.zip' -Force" || goto package_error

echo.
echo Fortune Browser 0.9.8 se compilo y empaqueto correctamente.
echo Ejecutable: %~dp0FortuneBrowser.exe
echo ZIP portable: %~dp0dist\FortuneBrowser-Windows-x64.zip
echo Conserva la carpeta completa junto al ejecutable.
pause
exit /b 0

:js_error
popd
echo Fallo el pipeline JavaScript. No se sustituyo el ejecutable.
pause
exit /b 1
:go_error
echo Fallo la compilacion de wgcf. No se sustituyo el ejecutable.
pause
exit /b 1
:host_rust_error
popd
echo Fallaron el formato o las pruebas Rust independientes.
pause
exit /b 1
:rust_error
popd
echo Fallo Rust. No se sustituyo el ejecutable.
pause
exit /b 1
:package_error
echo No se pudo crear el paquete portable.
pause
exit /b 1
