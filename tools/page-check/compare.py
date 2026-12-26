#!/usr/bin/env python3
"""Compares where a reference browser and our layout put every element.

    compare.py save URL NAME            keeps a page as one file without scripts
    compare.py pack FOLDER NAME         the same from what `--saved` paints
    compare.py rects NAME... [--real-fonts] [--top N] [--width W] [--deep]

A page is kept as the reference browser has it after its scripts ran, with
its style sheets, fonts and pictures inside, so that both see the same. By
default all text is set in a font of squares, which has the same width
everywhere: whatever differs then is the layout itself and not the letters.

REFERENCE_BROWSER is the program, which is run with a profile of its own.
KEPT is the folder for pages and results.
"""
import base64, html, json, os, re, subprocess, sys, urllib.parse, urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
KEPT = os.environ.get("KEPT", os.path.join(HERE, "target", "compare"))
BROWSER = os.environ.get("REFERENCE_BROWSER", "")
SQUARES = os.path.join(os.environ.get("WPT_SUITE", ""), "fonts", "Ahem.ttf")

def browse(args, wait=60):
    base = [BROWSER, "--headless=new", "--no-first-run", "--disable-extensions",
            "--user-data-dir=" + os.path.join(KEPT, "profile"),
            "--force-device-scale-factor=2", "--hide-scrollbars"]
    try:
        r = subprocess.run(base + args, capture_output=True, timeout=wait)
        return r.stdout.decode("utf-8", "replace")
    except subprocess.TimeoutExpired as e:
        return (e.stdout or b"").decode("utf-8", "replace")

def agent():
    """What the browser calls itself when somebody sits before it."""
    told = browse(["--dump-dom", "data:text/html,<script>document.write(navigator.userAgent)</script>"])
    m = re.search(r"</script>([^<]*)", told)
    return m.group(1).replace("Headless", "") if m else "page-check"

AGENT = ""
seen = {}
def get(url):
    if url not in seen and not AGENT:
        seen[url] = None
    if url not in seen:
        try:
            q = urllib.request.Request(url, headers={"User-Agent": AGENT})
            with urllib.request.urlopen(q, timeout=20) as r:
                seen[url] = (r.headers.get_content_type(), r.read(6 << 20))
        except Exception as e:
            print("  not there:", url[:100], e, file=sys.stderr)
            seen[url] = None
    return seen[url]

def as_data(url, most=600_000):
    got = get(url)
    if not got or len(got[1]) > most:
        return None
    return "data:%s;base64,%s" % (got[0], base64.b64encode(got[1]).decode())

def sheet(text, base, deep=0):
    """A style sheet with whatever it names put into it."""
    def bring(m):
        url = urllib.parse.urljoin(base, m.group(1) or m.group(2) or m.group(3) or "")
        media = m.group(4).strip()
        got = get(url) if deep < 4 else None
        if not got:
            return ""
        inner = sheet(got[1].decode("utf-8", "replace"), url, deep + 1)
        return "@media %s{%s}" % (media, inner) if media else inner
    text = re.sub(r"""@import\s+(?:url\(\s*["']?([^"')]*)["']?\s*\)|"([^"]*)"|'([^']*)')([^;]*);""", bring, text)
    def link(m):
        u = m.group(2).strip()
        if u.startswith(("data:", "#")):
            return m.group(0)
        data = as_data(urllib.parse.urljoin(base, u), 300_000)
        return 'url("%s")' % data if data else 'url("data:,")'
    return re.sub(r"""url\(\s*(["']?)([^"')]*)\1\s*\)""", link, text)

def attr(tag, name):
    m = re.search(r"""\s%s\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))""" % name, tag, re.I)
    return html.unescape(next(g for g in m.groups() if g is not None)) if m else None

def save(url, name):
    global AGENT
    AGENT = agent()
    os.makedirs(KEPT, exist_ok=True)
    page = browse(["--window-size=536,724", "--virtual-time-budget=15000", "--user-agent=" + AGENT,
                   "--dump-dom", url], 90)
    keep(page, url, name)

def pack(folder, name):
    """The same from a folder with all a page loaded, as `--saved` has it."""
    page = url = None
    for row in open(os.path.join(folder, "index.tsv")):
        status, _, at, kind, file = (row.rstrip("\n").split("\t") + [""] * 5)[:5]
        if status == "page":
            url = at
        elif status == "200" and file:
            with open(os.path.join(folder, file), "rb") as f:
                seen[at] = (kind.split(";")[0], f.read())
            if at == url and page is None:
                page = seen[at][1].decode("utf-8", "replace")
    keep(page or "", url, name)

def keep(page, url, name):
    """Writes a page with all it needs in one file, without its scripts."""
    m = re.search(r"<base\s[^>]*>", page, re.I)
    base = urllib.parse.urljoin(url, attr(m.group(0), "href") or "") if m else url
    page = re.sub(r"(?is)<script\b.*?</script>|<base\b[^>]*>|<noscript\b.*?</noscript>", "", page)
    page = re.sub(r"""(?is)\son[a-z]+\s*=\s*("[^"]*"|'[^']*')""", "", page)
    page = re.sub(r"(?is)<iframe\b(.*?)>", lambda m: "<iframe" + re.sub(
        r"""\s(src|srcdoc)\s*=\s*("[^"]*"|'[^']*')""", "", m.group(1)) + ">", page)
    def css(m):
        tag = m.group(0)
        rel = (attr(tag, "rel") or "").lower().split()
        if "stylesheet" not in rel or "alternate" in rel:
            return ""
        u = urllib.parse.urljoin(base, attr(tag, "href") or "")
        got = get(u)
        if not got:
            return ""
        media = attr(tag, "media")
        media = ' media="%s"' % html.escape(media) if media else ""
        text = sheet(got[1].decode("utf-8", "replace"), u).replace("</style", "<\\/style")
        return "<style%s>%s</style>" % (media, text)
    page = re.sub(r"(?is)(<style\b[^>]*>)(.*?)</style>",
                  lambda m: m.group(1) + sheet(m.group(2), base) + "</style>", page)
    page = re.sub(r"(?is)<link\b[^>]*>", css, page)
    def img(m):
        tag = m.group(0)
        u = attr(tag, "src")
        srcset = attr(tag, "srcset")
        if srcset and (not u or u.startswith("data:")):
            u = srcset.split(",")[0].split()[0]
        tag = re.sub(r"""(?is)\s(srcset|sizes|loading|src)\s*=\s*("[^"]*"|'[^']*'|[^\s>]+)""", "", tag)
        if u and not u.startswith("data:"):
            u = as_data(urllib.parse.urljoin(base, u), 6 << 20)
        # What takes the place of a missing one is not the same everywhere.
        u = u or "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw=="
        return tag[:4] + (' src="%s"' % u if u else "") + tag[4:]
    page = re.sub(r"(?is)<img\b[^>]*>", img, page)
    page = re.sub(r"(?is)<source\b[^>]*>", "", page)
    path = os.path.join(KEPT, name + ".html")
    with open(path, "w") as f:
        f.write(page)
    print(name, len(page) // 1024, "KB")

ASK = """<script>addEventListener("load", function () {
  // The font of squares has only the letters of old, and what stands in for
  // the others is not the same everywhere.
  if (SQUARES) {
    var w = document.createTreeWalker(document, 4), t;
    while (t = w.nextNode())
      if (/[^\\x00-\\x26\\x28-\\x7f\\xa0]/.test(t.data) && !/^(STYLE|TITLE)$/.test(t.parentNode.tagName))
        t.data = t.data.replace(/[^\\x00-\\x26\\x28-\\x7f\\xa0]/g, "x");
  }
  var out = [], all = document.querySelectorAll("*");
  for (var i = 0; i < all.length; i++) {
    var e = all[i], r = e.getBoundingClientRect(), up = e.parentElement, at = -1;
    // What is in closed parts has a place nobody sees, and a line break has
    // no size worth telling.
    var shut = e.closest("details:not([open])");
    if (/^(SCRIPT|STYLE|HEAD|META|LINK|TITLE|BR)$/.test(e.tagName) || e.closest("[hidden=until-found]") || shut && shut !== e && !e.closest("summary")) { e.__at = i; out.push(0); continue; }
    e.__at = i;
    if (up) at = up.__at;
    var c = typeof e.className === "string" ? e.className.trim().split(/\\s+/).slice(0, 3).join(".") : "";
    var svg = e.ownerSVGElement ? 1 : 0;
    out.push([e.localName + (e.id ? "#" + e.id : "") + (c ? "." + c : ""), at,
      r.x + scrollX, r.y + scrollY, r.width, r.height, svg]);
  }
  var t = JSON.stringify(out);
  document.documentElement.innerHTML = "<body><pre id=rects>" + t.replace(/&/g, "&amp;").replace(/</g, "&lt;") + "</pre>";
});</script>"""

def rects(name, real, width):
    page = open(os.path.join(KEPT, name + ".html")).read()
    extra = ASK.replace("SQUARES", "false" if real else "true")
    if not real:
        with open(SQUARES, "rb") as f:
            font = base64.b64encode(f.read()).decode()
        extra += ('<style>@font-face{font-family:Ahem;src:url("data:font/ttf;base64,%s")}'
                  '*,*::before,*::after,*::marker{font-family:Ahem!important;letter-spacing:0!important}</style>' % font)
    at = re.search(r"(?i)<head[^>]*>", page)
    end = page.lower().rfind("</body>")
    page = page[:end] + extra + page[end:] if end > 0 else page + extra
    path = os.path.join(KEPT, name + ".asked.html")
    with open(path, "w") as f:
        f.write(page)
    theirs = browse(["--window-size=%d,724" % width, "--virtual-time-budget=5000", "--dump-dom", "file://" + path])
    m = re.search(r"<pre id=\"rects\">(.*?)</pre>", theirs, re.S)
    if not m:
        print(name, "the reference browser said nothing")
        return None
    theirs = json.loads(html.unescape(m.group(1)))
    r = subprocess.run([os.environ.get("PAGE_CHECK") or os.path.join(HERE, "target", "checked", "page-check"), "page", "--width", str(width), "--height", "637", path],
                       capture_output=True, timeout=120).stdout.decode("utf-8", "replace")
    m = re.search(r"<pre id=\"rects\">(.*?)</pre>", r, re.S)
    if not m:
        print(name, "we said nothing:", r[-400:])
        return None
    return theirs, json.loads(html.unescape(m.group(1)))

def compare(name, theirs, ours, top, deep):
    if len(theirs) != len(ours):
        print(name, "has", len(theirs), "elements there and", len(ours), "here")
    n = min(len(theirs), len(ours))
    good = total = 0
    found = []
    size_differs = set()
    for i in range(n):
        a, b = theirs[i], ours[i]
        if not a or not b:
            continue
        if a[0] != b[0]:
            print("  the trees part at", i, a[0], b[0])
            break
        if a[4] == a[5] == b[4] == b[5] == 0 or a[6]:
            continue
        total += 1
        off = max(abs(a[k] - b[k]) for k in (2, 3, 4, 5))
        good += off < 1.5
        # Told from the parent, so that one that is off does not take all
        # that comes after it along.
        up = a[1]
        pa = theirs[up] if up >= 0 and theirs[up] else [0, 0, 0, 0, 0, 0]
        pb = ours[up] if up >= 0 and ours[up] else [0, 0, 0, 0, 0, 0]
        d = [(b[2] - pb[2]) - (a[2] - pa[2]), (b[3] - pb[3]) - (a[3] - pa[3]), b[4] - a[4], b[5] - a[5]]
        if max(map(abs, d)) >= 1.5:
            size_differs.add(i)
            found.append((i, d))
    # The cause is where nothing within is off, or nothing that came before
    # it in the same parent.
    kids_off = {}
    for i, d in found:
        kids_off.setdefault(theirs[i][1], []).append(i)
    causes = [(i, d) for i, d in found
              if deep or (i not in kids_off and (max(abs(d[2]), abs(d[3])) >= 1.5
                          or i == kids_off[theirs[i][1]][0]))]
    high = [max((e[3] + e[5] for e in x[:n] if e), default=0) for x in (theirs, ours)]
    print("%s: %d of %d in place (%.1f%%), page %d high there, %d here, %d causes" %
          (name, good, total, 100.0 * good / max(total, 1), high[0], high[1], len(causes)))
    causes.sort(key=lambda c: -max(map(abs, c[1])))
    kinds = {}
    for i, d in causes:
        kinds.setdefault(theirs[i][0], []).append((i, d))
    for kind, all in list(kinds.items())[:top]:
        i, d = all[0]
        a, b = theirs[i], ours[i]
        path = []
        k = a[1]
        while k >= 0 and len(path) < 4 and theirs[k]:
            path.append(theirs[k][0])
            k = theirs[k][1]
        print("  %dx %s  off by x%+.0f y%+.0f w%+.0f h%+.0f  there %s here %s  in %s" %
              (len(all), kind, *d, [round(x, 1) for x in a[2:6]], [round(x, 1) for x in b[2:6]], " < ".join(path)))

def main():
    args = sys.argv[1:]
    def flag(name, usual=None):
        if name not in args:
            return usual
        i = args.index(name)
        if usual is None:
            args.pop(i)
            return True
        args.pop(i)
        return int(args.pop(i))
    real, deep = flag("--real-fonts"), flag("--deep")
    top, width = flag("--top", 12), flag("--width", 536)
    if args[0] == "pack":
        pack(args[1], args[2])
    elif args[0] == "save":
        save(args[1], args[2])
    else:
        for name in args[1:]:
            got = rects(name, real, width)
            if got:
                compare(name, *got, top, deep)

main()
