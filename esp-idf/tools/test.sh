#!/bin/sh
# Host tests: the pure C modules (compiled with the system C compiler) and the Python area tools in ../tools. No board, no ESP-IDF needed.
cd "$(dirname "$0")/.." || exit 1
set -e
T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT
cc -std=c11 -O1 -Wall -Wextra -Wno-unused-parameter -I main -o "$T/test_main" test/test_main.c \
    main/shipinfo.c main/view.c main/raster.c main/coast.c -lm
"$T/test_main"
python3 -I ../tools/test_tools.py
