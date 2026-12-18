@echo off
chcp 65001 >nul
title Tomato Tests Build Tool
echo ========================================
echo    Tomato Tests Project Build Tool
echo ========================================
echo.

echo 1. Cleaning and building the project...
call mvn clean package
if errorlevel 1 exit /b 1
echo.
echo ========================================
echo Build completed successfully!
echo.
echo Output file: target\tomato-tests.jar
echo.
