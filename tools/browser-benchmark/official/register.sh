#!/bin/bash
# Install an out-of-tree product for this run only.
set -eu
mkdir -p "$R/registration/smalt-0.1.dist-info"
printf '[wptrunner.products]\nsmalt = smalt:product\n' >"$R/registration/smalt-0.1.dist-info/entry_points.txt"
printf 'Metadata-Version: 2.1\nName: smalt\nVersion: 0.1\n' >"$R/registration/smalt-0.1.dist-info/METADATA"
