@echo off
rem Windows variant of cibuildwheel-before-build.sh.
rem
rem cibuildwheel on Windows runs cmd.exe (not bash) for `before-build`
rem unless the script ends in .sh. We mirror the bash logic for the
rem two Windows targets we ship: x86_64-pc-windows-msvc and
rem aarch64-pc-windows-msvc.

setlocal enabledelayedexpansion

if "%CARGO_TARGET%"=="" (
  for /f "tokens=2" %%i in ('rustc -vV ^| findstr /b "host:"') do set CARGO_TARGET=%%i
)
echo ==^> [cibuildwheel/before-build] target = %CARGO_TARGET%

cargo build -p moonproof-ffi-uniffi --release --target %CARGO_TARGET% || exit /b 1
cargo build -p moonproof-ffi-uniffi --release --bin uniffi-bindgen --target %CARGO_TARGET% || exit /b 1

set CDYLIB=moonproof_ffi.dll
set CDYLIB_PATH=%CD%\target\%CARGO_TARGET%\release\%CDYLIB%
set PY_OUT=%CD%\bindings\python
set PKG=%PY_OUT%\moonproof

if not exist "%PKG%" mkdir "%PKG%"

rem When cross-compiling, build host-native bindgen.
for /f "tokens=2" %%i in ('rustc -vV ^| findstr /b "host:"') do set HOST_TRIPLE=%%i
if NOT "%CARGO_TARGET%"=="%HOST_TRIPLE%" (
  cargo build -p moonproof-ffi-uniffi --release --bin uniffi-bindgen || exit /b 1
  set BINDGEN_BIN=%CD%\target\release\uniffi-bindgen.exe
) else (
  set BINDGEN_BIN=%CD%\target\%CARGO_TARGET%\release\uniffi-bindgen.exe
)

"%BINDGEN_BIN%" generate --library "%CDYLIB_PATH%" --language python --out-dir "%PY_OUT%" || exit /b 1

if exist "%PY_OUT%\moonproof_ffi.py" move /Y "%PY_OUT%\moonproof_ffi.py" "%PY_OUT%\moonproof.py" >nul

copy /Y "%PY_OUT%\moonproof.py" "%PKG%\_native.py" >nul
copy /Y "%CDYLIB_PATH%" "%PKG%\%CDYLIB%" >nul

(
  echo """Moonproof Python bindings — proxy module that re-exports every public
  echo symbol from the UniFFI-generated `_native` submodule. The submodule is
  echo built per-platform; do not hand-edit.
  echo """
  echo from ._native import *  # noqa: F401,F403
) > "%PKG%\__init__.py"

echo ==^> [cibuildwheel/before-build] staged %CDYLIB% + moonproof/_native.py
