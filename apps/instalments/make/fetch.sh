#!/bin/sh
# Fetches plain text files into a folder, one at a time and two seconds apart,
# from the copy of Project Gutenberg that is kept for programs.
#
#   fetch.sh FOLDER ID...
folder=$1
shift
cd "$folder" || exit 1
for id in "$@"; do
  [ -s "pg$id.txt" ] && continue
  for host in gutenberg.pglaf.org aleph.pglaf.org; do
    curl -sf --compressed -m 600 --retry 2 -o "pg$id.part" \
      "https://$host/cache/epub/$id/pg$id.txt" && mv "pg$id.part" "pg$id.txt" && break
  done
  [ -s "pg$id.txt" ] || echo "could not fetch $id"
  sleep 2
done
