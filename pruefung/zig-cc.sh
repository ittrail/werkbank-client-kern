#!/bin/bash
# C-Compiler und Linker für Linux und Windows auf dem Mac (brew install zig). ZIG_ZIEL nennt das Ziel; was cc-rs und rustc für clang anhängen, versteht zig nicht
a=(); for x in "$@"; do case $x in --target=* | -Wl,-Bdynamic | -Wl,--fix-cortex-a53-843419) ;; *) a+=("$x") ;; esac; done
exec zig cc -target "$ZIG_ZIEL" "${a[@]}"
