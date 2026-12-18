@echo off
chcp 65001 >nul
setlocal

:: Create bin directory if not exists
if not exist "bin" (
    echo Creating bin directory...
    mkdir bin
)

:: Build Rust project with Cargo
echo Building with cargo...
cargo build
if errorlevel 1 goto :error

:: Copy compiled tomato.exe to bin directory
if exist "target\debug\tomato.exe" (
    echo Copying tomato.exe to bin directory...
    copy /Y "target\debug\tomato.exe" "bin\"
) else (
    echo Warning: tomato.exe not found in target\debug
)

:: Package the Java tests separately from the original Java 8 runtime.
pushd jre
call build.bat
if errorlevel 1 (
    popd
    goto :error
)
popd
copy /Y "jre\target\tomato-tests.jar" "bin\"
if errorlevel 1 goto :error
copy /Y "jre\lib\rt.jar" "bin\"
if errorlevel 1 goto :error

javac -encoding UTF-8 -d target jre\tools\RuntimeData.java
if errorlevel 1 goto :error
java -cp target RuntimeData bin\lib bin\tomato-tests.jar
if errorlevel 1 goto :error

echo.
echo ==============================
echo Build completed successfully!
echo ==============================
goto :end

:error
echo.
echo ==============================
echo Build failed! Please check the error information above.
echo ==============================
pause
exit /b 1

:end
pause
exit /b 0