#!/bin/sh
# Brings the texts of the library over into a folder, for make/check.rs to
# read. One file at a time, with a pause, from the copy Project Gutenberg
# keeps for programs. It can be stopped and started again.
#
#   sh make/fetch.sh FOLDER
set -e
here=$(cd "$(dirname "$0")" && pwd)
folder=${1:?a folder to put the texts in}
mkdir -p "$folder"
cut -f2 "$here/plays.tsv" | grep '^[0-9]' | sort -un | while read -r file; do
  [ -s "$folder/pg$file.txt" ] && continue
  if curl -sf --compressed -m 120 --retry 2 -o "$folder/part" \
    "https://gutenberg.pglaf.org/cache/epub/$file/pg$file.txt"; then
    mv "$folder/part" "$folder/pg$file.txt"
  else
    echo "could not fetch $file"
  fi
  sleep 2
done
