"""The same page cleaner as src/clean.rs, for making the sample libraries.

The samples bundled with Reference are made by scripts, so that
anyone can make them again without building the command line tool. This file
follows src/clean.rs and src/markup.rs step for step; `python3 clean.py` runs
the page tests written in src/clean/tests.rs against it and says which ones
the two would answer differently.
"""

import html
import re

RUST = __file__.rsplit("/", 2)[0] + "/src/"


def rust_list(name):
    """Reads a list of strings from the Rust source, so there is one copy."""
    source = open(RUST + "clean.rs", encoding="utf8").read()
    body = source.split(f"const {name}: &[&str] = &[", 1)[1].split("];", 1)[0]
    return set(re.findall(r'"([^"]*)"', body))


DROPPED = rust_list("DROPPED")
DROPPED_CLASSES = rust_list("DROPPED_CLASSES")
DROPPED_IDS = rust_list("DROPPED_IDS")
WRAPPERS = rust_list("WRAPPERS")
VOID = set("area base br col embed hr img input link meta param source track wbr".split())
RAW = {"script", "style", "textarea", "title", "xmp"}
INLINE = {"a", "b", "i", "sup", "sub", "small"}
CELLS = {"td", "th"}
CONTAINERS = {"ul", "ol", "dl", "table", "blockquote"}


def one_line(text):
    return " ".join(text.split())


def esc(text):
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def esc_value(text):
    return esc(text).replace('"', "&quot;")


def raw_name(inside):
    return re.match(r"[^\s/]*", inside).group()


def tag_name(inside):
    return raw_name(inside).lower()


def tag_end(body, at):
    quote, valued, i = None, False, at
    while i < len(body):
        c = body[i]
        if quote:
            if c == quote:
                quote = None
        elif c == ">":
            return i
        elif c in "\"'" and valued:
            quote = c
        if quote is None and not c.isspace():
            valued = c == "="
        i += 1
    end = body.find(">", at)
    return end if end >= 0 else len(body)


class Tokens:
    def __init__(self, page, at=0):
        self.page, self.at = page, at

    def __iter__(self):
        return self

    def __next__(self):
        page = self.page
        while True:
            at = self.at
            if at >= len(page):
                raise StopIteration
            if page[at] != "<":
                end = page.find("<", at)
                self.at = end if end >= 0 else len(page)
                return ("text", page[at : self.at])
            if page.startswith("<!--", at):
                end = page.find("-->", at + 4)
                self.at = end + 3 if end >= 0 else len(page)
                continue
            if page.startswith(("<!", "<?"), at):
                end = page.find(">", at)
                self.at = end + 1 if end >= 0 else len(page)
                continue
            closing = page.startswith("</", at)
            body = at + (2 if closing else 1)
            if not (body < len(page) and page[body].isascii() and page[body].isalpha()):
                self.at = at + 1
                return ("text", "<")
            end = tag_end(page, body)
            self.at = min(end + 1, len(page))
            return ("close" if closing else "open", page[body:end])

    def skip_raw(self, name):
        found = re.compile("</" + re.escape(name) + r"[^>]*>", re.I).search(self.page, self.at)
        self.at = found.end() if found else len(self.page)

    def skip(self, name):
        if name in VOID:
            return
        if name in RAW:
            return self.skip_raw(name)
        deep = 1
        for kind, inside in self:
            if kind == "open":
                other = tag_name(inside)
                if other == name and not inside.endswith("/"):
                    deep += 1
                elif other in RAW:
                    self.skip_raw(other)
            elif kind == "close" and tag_name(inside) == name:
                deep -= 1
                if deep == 0:
                    return


class Attributes:
    PATTERN = re.compile(r"""([^\s=/]+)(?:\s*=\s*(?:"([^"]*)"?|'([^']*)'?|(\S*)))?""")

    def __init__(self, inside):
        self.all = {}
        for found in self.PATTERN.finditer(inside[len(raw_name(inside)) :]):
            value = next((v for v in found.groups()[1:] if v is not None), "")
            self.all.setdefault(found.group(1).lower(), html.unescape(value))

    def get(self, name, other=None):
        return self.all.get(name, other)

    def has_class(self, wanted):
        return any(one in wanted for one in self.get("class", "").split())

    def number(self, name):
        found = re.match(r"\s*(\d+)", self.get(name, ""))
        return int(found.group(1)) if found else None

    def hidden(self):
        if "hidden" in self.all:
            return True
        return bool(re.search(r"(?:^|;)\s*display\s*:\s*none", self.get("style", ""), re.I))


def heading_level(name):
    return int(name[1]) if re.fullmatch("h[1-6]", name) else None


class Open:
    def __init__(self, source, tag, at, inside):
        self.source, self.tag, self.at, self.inside = source, tag, at, inside
        self.count, self.begun = 0, False


class Out:
    """The page being written. A list of characters would be slow to cut."""

    def __init__(self):
        self.text = ""


class Cleaner:
    def __init__(self, resolve, keep_ids, wanted, title):
        self.resolve, self.keep_ids, self.wanted, self.title = resolve, keep_ids, wanted, title
        self.out, self.stack, self.ids, self.headings, self.cuts = "", [], [], [], []
        self.heading, self.space, self.fresh, self.after_heading = None, False, True, False
        self.nested = self.layout = self.letters = 0
        self.pictures = self.aside = ""
        self.link = None
        self.aside_from = None

    def inside(self, tag):
        return any(o.tag == tag for o in self.stack)

    def in_cell(self):
        return any(o.tag in CELLS for o in self.stack)

    def block(self):
        return next((o.tag for o in reversed(self.stack) if o.tag not in INLINE), "")

    def trim_breaks(self):
        while self.out.endswith("<br>") and not self.inside("pre"):
            self.out = self.out[:-4]

    def push(self, source, tag, attributes=""):
        if tag not in INLINE:
            self.trim_breaks()
        at = len(self.out)
        if tag != "table":
            self.out += f"<{tag}{attributes}>"
        self.stack.append(Open(source, tag, at, len(self.out)))
        if tag not in INLINE:
            self.space, self.fresh = False, True

    def pop(self):
        o = self.stack.pop()
        if o.tag not in INLINE:
            self.trim_breaks()
        if o.tag == "tr":
            return self.end_row(o)
        if o.tag == "table":
            if o.begun:
                self.close_table()
            self.out += self.pictures
            self.pictures, self.fresh = "", True
            return
        if o.tag == "pre":
            self.out = self.out[: max(len(self.out.rstrip()), o.inside)]
        if heading_level(o.tag):
            self.end_heading()
        if len(self.out) == o.inside and o.tag not in CELLS:
            self.out = self.out[: o.at]
            while self.cuts and self.cuts[-1][0] > o.at:
                self.cuts.pop()
            return
        self.out += f"</{o.tag}>"
        if o.tag not in INLINE:
            self.space, self.fresh = False, True

    def close_table(self):
        if not self.out.endswith("<table>"):
            self.out += "</table>"
            return
        self.out = self.out[: -len("<table>")]
        while self.cuts and self.cuts[-1][0] > len(self.out):
            self.cuts.pop()

    def pop_to(self, keep):
        while len(self.stack) > keep:
            self.pop()

    def end_block(self):
        if self.in_cell():
            return self.cell_gap(" ")
        while self.stack:
            tag = self.stack[-1].tag
            if not (tag in INLINE or tag in ("p", "dt", "figcaption", "pre") or heading_level(tag)):
                break
            self.pop()
        if self.block() in ("li", "dd") and not self.fresh:
            self.out += "<br>"
            self.space, self.fresh = False, True

    def cell_gap(self, gap):
        if self.fresh:
            return
        if gap == " ":
            self.space = True
        elif not self.out.endswith(gap):
            self.out += gap
            self.space = False

    def cut(self, heading):
        clear = (
            self.aside_from is None
            and not self.after_heading
            and all(o.tag in CONTAINERS and (o.tag != "table" or o.begun) for o in self.stack)
        )
        if clear and self.out:
            self.cuts.append((len(self.out), [(o.tag, o.count) for o in self.stack], heading))
        self.after_heading = False

    def write_ids(self):
        for one in self.ids:
            self.out += f'<span id="{esc_value(one)}"></span>'
        self.ids = []

    def home(self):
        block = self.block()
        if block in ("", "blockquote"):
            self.cut(False)
            self.push("", "p")
        elif block in ("ul", "ol"):
            self.item("")
        elif block == "dl":
            self.cut(False)
            self.push("", "dd")
        self.write_ids()

    def item(self, source):
        self.cut(False)
        if self.stack:
            self.stack[-1].count += 1
        self.push(source, "li")

    def gap(self):
        space = self.space and not self.fresh
        self.space = False
        if self.fresh or self.ids:
            self.home()
        if space and not self.out.endswith(" "):
            self.out += " "
            if self.heading:
                self.heading[2] += " "
        if self.link and not self.inside("a"):
            self.push("a", "a", f' href="{esc_value(self.link)}"')

    def words(self, text):
        if self.block() in ("table", "tr"):
            return
        for part in re.split(r"([^\S\xa0]+)", text):
            if not part:
                continue
            if not part.replace("\xa0", "x").strip():
                self.space = True
                continue
            part = re.sub("[\xad\u200b\u200e\u200f\ufeff\x00-\x1f\x7f-\x9f]", "", part)
            if not part:
                continue
            self.gap()
            self.out += esc(part)
            self.fresh = False
            self.letters += sum(c.isalnum() for c in part)
            if self.heading:
                self.heading[2] += part

    def listing(self, text):
        if self.fresh and text.startswith("\n"):
            text = text[1:]
        text = text.replace("\t", "    ").replace("\xa0", " ")
        text = re.sub("[\x00-\x09\x0b-\x1f\x7f-\x9f]", "", text)
        if text:
            self.out += esc(text)
            self.letters += sum(c.isalnum() for c in text)
            self.fresh = False

    def formula(self, inside, body):
        if self.inside("pre") or self.block() in ("table", "tr"):
            return
        self.gap()
        self.math_tag("math", inside)
        for kind, value in Tokens(body):
            if kind == "text":
                self.out += esc(one_line(html.unescape(value)))
            elif kind == "open":
                self.math_tag(tag_name(value), value)
            else:
                self.out += f"</{tag_name(value)}>"
        if not self.out.endswith("</math>"):
            self.out += "</math>"
        self.fresh = False

    def math_tag(self, name, inside):
        attributes = Attributes(inside)
        self.out += "<" + name
        for kept in ("display", "alttext", "mathvariant", "encoding"):
            if attributes.get(kept) is not None:
                self.out += f' {kept}="{esc_value(attributes.get(kept))}"'
        self.out += "/>" if inside.endswith("/") else ">"

    def name(self, attributes, always):
        one = attributes.get("id", "").strip()
        if not one or any(c.isspace() for c in one):
            return None
        kept = always or self.keep_ids or one in self.wanted
        if kept and one not in self.ids:
            self.ids.append(one)
        return one if kept else None

    def read(self, region):
        tokens = Tokens(region)
        for kind, value in tokens:
            if kind == "text":
                text = html.unescape(value)
                self.listing(text) if self.inside("pre") else self.words(text)
            elif kind == "close":
                self.close(tag_name(value))
            else:
                name = tag_name(value)
                if name == "math":
                    before = tokens.at
                    tokens.skip("math")
                    self.formula(value, region[before : tokens.at])
                    continue
                attributes = Attributes(value)
                if (
                    name in DROPPED
                    or attributes.has_class(DROPPED_CLASSES)
                    or attributes.get("id") in DROPPED_IDS
                    or (attributes.hidden() and not attributes.has_class(["mwe-math-mathml-a11y"]))
                ):
                    tokens.skip(name)
                    continue
                self.open(name, attributes)
                if value.endswith("/") and name not in VOID:
                    self.close(name)

    def open(self, name, attributes):
        if self.inside("pre"):
            if name == "br":
                self.out += "\n"
            return
        level = heading_level(name)
        if level:
            return self.open_heading(name, level, attributes)
        one = self.name(attributes, self.heading is not None)
        if self.heading and one and self.heading[1].startswith("s-"):
            self.heading[1] = one
        if name == "br":
            if self.in_cell() or self.heading:
                self.space = True
            elif not self.fresh:
                self.out += "<br>"
                self.space, self.fresh = False, True
        elif name == "img":
            self.picture(attributes)
        elif name == "a":
            own = attributes.has_class(["header", "anchor", "selflink"])
            href = attributes.get("href")
            if href is not None and not (own or self.heading or self.link):
                self.link = self.resolve.link(href.strip())
        elif name in ("b", "strong"):
            self.inline(name, "b")
        elif name in ("i", "em", "cite", "dfn"):
            self.inline(name, "i")
        elif name in ("code", "kbd", "samp", "tt", "var"):
            if not self.heading:
                self.inline(name, "i")
        elif name in ("sup", "sub", "small"):
            self.inline(name, name)
        elif name == "hr":
            self.end_block()
            if not self.stack:
                self.out += "<hr>"
        elif name in ("p", "summary"):
            self.end_block()
            if not self.in_cell() and self.block() not in ("li", "dd", "table", "tr"):
                self.cut(False)
                self.push(name, "p")
                if name == "summary" or attributes.has_class(["admonition-title", "rubric"]):
                    self.push("", "b")
        elif name == "figcaption":
            self.end_block()
            if not self.in_cell() and self.nested == 0:
                self.push(name, "figcaption")
        elif name == "blockquote":
            self.end_block()
            if not self.in_cell() and self.block() not in ("li", "dd"):
                self.cut(False)
                self.push(name, "blockquote")
        elif name in ("ul", "ol", "dl", "menu"):
            self.open_list(name, attributes)
        elif name in ("li", "dt", "dd"):
            self.open_item(name, attributes)
        elif name == "table":
            self.open_table(attributes)
        elif name == "caption":
            if self.nested or self.layout:
                self.end_block()
            elif self.stack and self.stack[-1].tag == "table" and not self.stack[-1].begun:
                self.push(name, "p")
                self.push("", "b")
        elif name == "tr":
            self.open_row()
        elif name in CELLS:
            self.open_cell(name, attributes)
        elif name == "pre":
            if self.in_cell():
                self.dissolve_table()
            self.end_block()
            self.cut(False)
            self.write_ids()
            self.push(name, "pre")
        elif name in WRAPPERS:
            self.end_block()
            if self.in_cell() or self.block() in ("li", "dd", "table", "tr"):
                return
            if attributes.has_class(["hatnote"]):
                self.cut(False)
                self.push(name, "p")
                self.push("", "i")
            elif attributes.has_class(["gallerytext", "thumbcaption"]):
                self.push(name, "figcaption")

    def inline(self, name, tag):
        if self.block() in ("table", "tr") or self.inside(tag):
            return
        self.gap()
        self.push(name, tag)

    def open_heading(self, name, level, attributes):
        self.end_block()
        if self.in_cell() or self.block() in ("table", "tr"):
            return
        if any(o.tag in ("li", "dd") for o in self.stack):
            return self.push(name, "b")
        if level > 1:
            self.place_aside()
        self.cut(True)
        waiting = self.ids[-1] if self.ids else None
        one = self.name(attributes, True) or waiting
        if one is None:
            one = f"s-{len(self.headings) + 1}"
            self.ids.append(one)
        self.heading = [level, one, ""]
        self.push(name, f"h{level}")

    def end_heading(self):
        if self.heading is None:
            return
        level, one, text = self.heading
        self.heading = None
        if one_line(text):
            self.headings.append((level, one, one_line(text)))
            self.after_heading = True

    def open_list(self, name, attributes):
        self.end_block()
        if self.in_cell() or self.block() in ("table", "tr") or attributes.has_class(["gallery"]):
            return
        self.cut(False)
        start = attributes.number("start")
        start = start if start and start > 1 else None
        tag = name if name in ("ol", "dl") else "ul"
        self.push(name, tag, f' start="{start}"' if start and tag == "ol" else "")
        if start:
            self.stack[-1].count = start - 1

    def last(self, tags):
        return next((i for i in reversed(range(len(self.stack))) if self.stack[i].tag in tags), None)

    def open_item(self, name, attributes):
        if self.in_cell():
            return self.cell_gap(" \xb7 ")
        self.end_block()
        at = self.last(("ul", "ol", "dl"))
        if at is None or any(o.tag == "table" for o in self.stack[at + 1 :]):
            return
        self.pop_to(at + 1)
        if name == "dt":
            self.cut(False)
            self.push(name, "dt")
            self.push("", "b")
        elif name == "dd" or self.stack[at].tag == "dl":
            self.cut(False)
            self.push(name, "dd")
        elif not attributes.has_class(["gallerybox"]):
            self.item(name)

    def open_table(self, attributes):
        if self.inside("table"):
            self.end_block()
            self.nested += 1
            return
        self.end_block()
        if self.layout or attributes.has_class(["highlighttable"]) or attributes.get("role") == "presentation":
            self.layout += 1
            return
        if (
            attributes.has_class(["infobox"])
            and self.aside_from is None
            and all(h[0] < 2 for h in self.headings)
            and not self.stack
        ):
            self.aside_from = (len(self.stack), len(self.out))
        self.push("table", "table")

    def dissolve_table(self):
        at = self.last(("table",))
        if at is not None:
            self.pop_to(at)
            self.layout += 1 + self.nested
            self.nested = 0
            self.end_aside()

    def open_row(self):
        if self.nested or self.layout:
            return self.end_block()
        at = self.last(("table",))
        if at is None:
            return
        self.pop_to(at + 1)
        if self.stack[at].begun:
            self.cut(False)
        else:
            self.stack[at].begun = True
            self.out += "<table>"
        self.push("tr", "tr")

    def open_cell(self, name, attributes):
        if self.nested or self.layout:
            return self.end_block()
        at = self.last(("table",))
        if at is None:
            return
        if not any(o.tag == "tr" for o in self.stack[at:]):
            self.open_row()
        while self.stack and self.stack[-1].tag != "tr":
            self.pop()
        written = ""
        for reach in ("colspan", "rowspan"):
            value = attributes.number(reach)
            if value and value > 1:
                written += f' {reach}="{value}"'
        self.push(name, name, written)

    def end_row(self, o):
        row = self.out[o.inside :]
        cells = row.count("</td>") + row.count("</th>")
        empty = all(
            not value.strip() if kind == "text" else kind == "close" or tag_name(value) != "math"
            for kind, value in Tokens(row)
        )
        self.fresh = True
        if cells == 0 or empty:
            self.out = self.out[: o.at]
            return
        if cells == 1 and "colspan=" in row:
            words = row[row.find(">") + 1 : row.rfind("</t")]
            if row.startswith("<th"):
                words = "<b>" + words.replace("<b>", "").replace("</b>", "") + "</b>"
            self.out = self.out[: o.at]
            self.close_table()
            self.out += f"<p>{words}</p><table>"
            return
        if "<td" in row and "<th" in row:
            rest = row.split("</th>", 1)[1]
            said = any(kind == "text" and value.strip() for kind, value in Tokens(rest))
            if not said and "<math" not in rest:
                self.out = self.out[: o.at]
                return
            self.out = self.out[: o.inside] + row.replace("<th", "<td").replace("</th>", "</td>")
        self.out += "</tr>"

    def end_aside(self):
        if self.aside_from and len(self.stack) <= self.aside_from[0]:
            at = self.aside_from[1]
            self.aside_from = None
            self.aside += self.out[at:]
            self.out, self.fresh = self.out[:at], True

    def place_aside(self):
        if self.aside and not self.stack:
            self.cut(False)
            self.out += self.aside
            self.aside, self.fresh = "", True

    def picture(self, attributes):
        small = any((attributes.number(n) or 99) < 40 for n in ("width", "height"))
        source = (attributes.get("src") or attributes.get("data-src") or "").strip()
        if not source or small:
            return
        name = self.resolve.picture(source)
        if name is None:
            return
        alt = one_line(attributes.get("alt", ""))
        written = f'<img src="{esc_value(name)}" alt="{esc_value(alt)}">'
        if self.inside("table"):
            self.pictures += written
            return
        self.end_block()
        if self.block() in ("", "blockquote"):
            self.cut(False)
        self.out += written
        self.space, self.fresh = False, True

    def floor(self):
        at = self.last(("td", "th", "tr", "table"))
        return at or 0

    def close_from(self, name, floor):
        for at in reversed(range(floor, len(self.stack))):
            if self.stack[at].source == name:
                return self.pop_to(at)

    def close(self, name):
        if self.inside("pre"):
            if name == "pre":
                self.close_from(name, 0)
            return
        if name == "table":
            if self.nested:
                self.nested -= 1
                self.end_block()
            elif self.layout:
                self.layout -= 1
                self.end_block()
            else:
                self.close_from(name, 0)
                self.end_aside()
        elif name in ("tr", "td", "th") and (self.nested or self.layout):
            self.end_block()
        elif name == "a":
            self.link = None
            self.close_from(name, self.floor())
        elif name in ("p", "div", "section", "figure", "article", "header", "aside"):
            self.close_from(name, self.floor())
            self.end_block()
        elif name in ("li", "dd", "dt", "ul", "ol", "dl", "menu") and self.in_cell():
            self.cell_gap(" ")
        else:
            self.close_from(name, self.floor())

    def finish(self):
        self.pop_to(0)
        self.end_aside()
        self.out += self.aside
        self.html = self.out
        return self


def region(source):
    title, best = "", None
    tokens = Tokens(source)
    for kind, inside in tokens:
        if kind != "open":
            continue
        name = tag_name(inside)
        if name == "title" and not title:
            end = source.find("</", tokens.at)
            title = one_line(html.unescape(source[tokens.at : max(end, tokens.at)]))
        if name in RAW:
            tokens.skip_raw(name)
            continue
        if name not in ("body", "article", "main", "div", "section"):
            continue
        attributes = Attributes(inside)
        if attributes.get("id") == "mw-content-text":
            rank = 5
        elif attributes.get("role") == "main":
            rank = 4
        else:
            rank = {"main": 3, "article": 2, "body": 1}.get(name)
        if rank and (best is None or best[0] < rank):
            best = (rank, tokens.at, name)
    if best is None:
        return title, source
    end = Tokens(source, best[1])
    end.skip(best[2])
    return title, source[best[1] : end.at]


def clean(source, resolve, keep_ids=False):
    title, part = region(source)
    wanted = set()
    if not keep_ids:
        from urllib.parse import unquote

        for kind, inside in Tokens(part):
            if kind == "open" and tag_name(inside) == "a":
                href = Attributes(inside).get("href", "")
                if href.startswith("#"):
                    wanted.add(unquote(href[1:]))
    cleaner = Cleaner(resolve, keep_ids, wanted, title)
    cleaner.read(part)
    return cleaner.finish()


def check():
    """Runs the pages in src/clean/tests.rs, and compares what they come to."""

    class Named:
        def link(self, href):
            if href.startswith("#"):
                return "@7" + href
            return None if href.startswith("http") else f"@{len(href.encode())}"

        def picture(self, source):
            return None if "missing" in source else "@1"

    def text(literal):
        literal = re.sub(r"\\\n\s*", "", literal)
        literal = re.sub(r"\\u\{([0-9a-f]+)\}", lambda m: chr(int(m.group(1), 16)), literal)
        return literal.replace('\\"', '"').replace("\\n", "\n").replace("\\t", "\t")

    source = open(RUST + "clean/tests.rs", encoding="utf8").read()
    pair = re.compile(r'html\(\s*"((?:[^"\\]|\\.|\\\n)*)"\s*\),\s*"((?:[^"\\]|\\.|\\\n)*)"', re.S)
    seen = wrong = 0
    for page, wanted in pair.findall(source):
        seen += 1
        got = clean(text(page), Named()).html
        if got != text(wanted):
            wrong += 1
            print("page  ", text(page), "\nwanted", text(wanted), "\ngot   ", got, "\n")
    print(f"{seen} pages, {wrong} different")


if __name__ == "__main__":
    check()
