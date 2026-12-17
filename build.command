#!/bin/bash
# Finder 双击入口，补充 Rust 和 Homebrew 的常用安装路径。
export PATH="$PATH:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin"
exec "$(dirname "$0")/build.sh"
