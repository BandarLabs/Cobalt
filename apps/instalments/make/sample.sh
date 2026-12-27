#!/bin/sh
# Fetches the chosen novels a few at a time, runs the app's own rules over them,
# keeps what was measured and lets go of the files.
#
#   sample.sh FOLDER TEST_PROGRAM
#
# FOLDER has titles.tsv: a number and a title to a line, with + between the
# numbers of a novel in volumes. TEST_PROGRAM is what
# cargo test -p kobo-instalments --no-run built. The answer is in FOLDER/all.tsv,
# and all-report.txt says more about each. Stopped and started again, it goes on
# where it was.
folder=$1
program=$2
mkdir -p "$folder/raw"

measure() {
  INSTALMENTS_SAMPLE=$folder "$program" --ignored a_sample_of_real_novels || exit 1
  cat "$folder/measured.tsv" >> "$folder/all.tsv"
  cat "$folder/report.txt" >> "$folder/all-report.txt"
  rm -f "$folder"/raw/*.gz
}

cut -f1 "$folder/titles.tsv" | while read -r numbers; do
  grep -qxF "$numbers" "$folder/titles.done" 2>/dev/null && continue
  for id in $(echo "$numbers" | tr '+' ' '); do
    [ -s "$folder/raw/$id.gz" ] && continue
    curl -sf --compressed -m 300 --retry 3 -o "$folder/part" \
      "https://gutenberg.pglaf.org/cache/epub/$id/pg$id.txt" &&
      gzip -c "$folder/part" > "$folder/raw/$id.gz" || echo "could not fetch $id"
    sleep 2
  done
  echo "$numbers" >> "$folder/titles.done"
  [ "$(du -sm "$folder/raw" | cut -f1)" -ge 55 ] && measure
done
measure
