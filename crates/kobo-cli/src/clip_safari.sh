# Send to Kobo, the Safari Quick Action. Whatever the service is handed
# arrives as arguments: every web address in it is sent. kobo clip_install
# writes this into the workflow with the kobo command filled in below.
#
# Right-clicking a link in Safari selects the link's words, and a service
# that takes text is handed only those words: the address is in the rich
# text, which this kind of workflow never sees. So words with no address are
# looked up among the links of the page Safari is showing, and the one link
# they name is sent. When no link or more than one has those words, a
# notification says so and nothing is sent. The page itself is sent only
# when nothing at all was handed over.
#
# Globbing is off, so the ? and * in an address are never matched against
# files.
set -f
kobo=@KOBO@
title='Send to Kobo'

notify() {
  # The text goes as an argument, so nothing in it is read as script.
  osascript -e 'on run argv' -e 'display notification (item 2 of argv) with title (item 1 of argv)' -e 'end run' "$title" "$1" >/dev/null 2>&1
}

# An address inside prose has the sentence's punctuation trimmed from its
# end, and a closing bracket only when the address did not open one, so the
# parentheses in a Wikipedia address survive and the one around a link in a
# sentence does not.
trim() {
  awk '{ u = $0; while (u != "") { c = substr(u, length(u), 1);
    if (index(".,;:!?\"\047", c)) { u = substr(u, 1, length(u) - 1); continue }
    if (c == ")") { o = gsub(/\(/, "(", u); x = gsub(/\)/, ")", u); if (x > o) { u = substr(u, 1, length(u) - 1); continue } }
    if (c == "]") { o = gsub(/\[/, "[", u); x = gsub(/\]/, "]", u); if (x > o) { u = substr(u, 1, length(u) - 1); continue } }
    break } print u }'
}

addresses() {
  grep -Eo 'https?://[^[:space:]"<>]+' | trim
}

# The links on the page read from standard input whose words are
# KOBO_WORDS, each once, made whole against KOBO_PAGE when they are written
# relative to it. Read from the environment, so no backslash in the words is
# taken as an escape.
named() {
  tr '\r\n\t' '   ' | awk '
    function swap(s, from, to,   out, i) {
      out = ""
      while ((i = index(s, from)) > 0) { out = out substr(s, 1, i - 1) to; s = substr(s, i + length(from)) }
      return out s
    }
    function plain(s) {
      s = swap(s, "&nbsp;", " "); s = swap(s, "&#160;", " ")
      s = swap(s, "&lt;", "<"); s = swap(s, "&gt;", ">"); s = swap(s, "&quot;", "\"")
      s = swap(s, "&#39;", "\047"); s = swap(s, "&#x27;", "\047"); s = swap(s, "&#x2F;", "/")
      s = swap(s, "&amp;", "&")
      gsub(/[ \t\r\n]+/, " ", s); sub(/^ /, "", s); sub(/ $/, "", s)
      return s
    }
    # Compared without spaces: Safari puts a line between blocks in a
    # link where the page source may have none, and none inside a word
    # split by a tag.
    function key(s) { s = plain(s); gsub(/ /, "", s); return s }
    function href(tag,   low, i, rest, q, j) {
      low = tolower(tag)
      i = index(low, " href=")
      if (i == 0) return ""
      rest = substr(tag, i + 6)
      q = substr(rest, 1, 1)
      if (q == "\"" || q == "\047") { rest = substr(rest, 2); j = index(rest, q) }
      else { j = index(rest, " ") }
      if (j > 0) rest = substr(rest, 1, j - 1)
      return plain(rest)
    }
    function whole(link,   low, origin, folder, i) {
      low = tolower(link)
      if (low ~ /^https?:\/\//) return link
      if (page !~ /^https?:\/\/[^\/]/) return ""
      if (low ~ /^[a-z][a-z0-9+.-]*:/ || substr(link, 1, 1) == "#" || link == "") return ""
      match(page, /^https?:\/\/[^\/?#]*/); origin = substr(page, 1, RLENGTH)
      if (substr(link, 1, 2) == "//") { match(page, /^https?:/); return substr(page, 1, RLENGTH) link }
      if (substr(link, 1, 1) == "/") return origin link
      folder = page; sub(/[?#].*$/, "", folder)
      if (length(folder) == length(origin)) folder = folder "/"
      else sub(/[^\/]*$/, "", folder)
      return folder link
    }
    BEGIN { RS = "<"; want = key(ENVIRON["KOBO_WORDS"]); page = ENVIRON["KOBO_PAGE"] }
    {
      close_at = index($0, ">")
      if (close_at == 0) { if (inside) words = words "<" $0; next }
      tag = substr($0, 1, close_at - 1); text = substr($0, close_at + 1); low = tolower(tag)
      if (low ~ /^a( |$)/) { inside = 1; link = href(tag); words = text; next }
      if (low ~ /^\/a( |$)/) {
        if (inside && want != "" && key(words) == want) {
          found = whole(link)
          if (found != "" && !(found in seen)) { seen[found] = 1; print found }
        }
        inside = 0; next
      }
      if (inside) words = words text
    }'
}

found=
words=
for given in "$@"; do
  case "$given" in
    http://*|https://*) case "$given" in *[[:space:]]*) pages=$(printf '%s\n' "$given" | addresses) ;; *) pages=$given ;; esac ;;
    *) pages=$(printf '%s\n' "$given" | addresses) ;;
  esac
  if [ -z "$pages" ]; then
    case "$given" in
      *[![:space:]]*) words=${words:+$words }$given ;;
    esac
  fi
  for page in $pages; do
    found=1
    "$kobo" clip "$page" --notify
  done
done
[ -n "$found" ] && exit 0

if [ -n "$words" ]; then
  # Asked of Safari only when Safari is the application the words came from.
  case "$(lsappinfo info -only bundleid "$(lsappinfo front 2>/dev/null)" 2>/dev/null)" in
    *'"com.apple.Safari"'*)
      showing=$(osascript -e 'tell application "Safari" to get URL of front document' 2>/dev/null)
      links=$(osascript -e 'tell application "Safari" to get source of front document' 2>/dev/null |
        KOBO_WORDS=$words KOBO_PAGE=$showing named)
      ;;
    *) links= ;;
  esac
  case "$links" in
    '')
      notify 'Nothing was sent: Safari passed only the words of a link or selection, with no web address in them. Open the link, then select its address and choose Services, then Send to Kobo.'
      ;;
    *"
"*)
      notify 'Nothing was sent: more than one link on this page has those words. Open the link you meant, then select its address and choose Services, then Send to Kobo.'
      ;;
    *)
      "$kobo" clip "$links" --notify
      ;;
  esac
  exit 0
fi

page=$(osascript -e 'tell application "Safari" to get URL of front document' 2>/dev/null)
case "$page" in
  http://*|https://*) "$kobo" clip "$page" --notify ;;
  *) notify 'Right-click a link and choose Services, then Send to Kobo.' ;;
esac
