#!/usr/bin/env python3
"""Reads a paper in the journals' own markup and writes it as simple HTML.

This is where the rules in src/paper.rs, src/inline.rs and src/reference.rs were worked out.
It is kept so they can be tried on a paper without building the application.

    python3 -I tools/jats.py PMC4758960.xml > paper.html
    python3 -I tools/jats.py --check PMC4758960.xml ...
        says which words of each paper the page leaves out, and why.
"""
import re, sys, html
import xml.etree.ElementTree as E

# Kept as they are written. Everything else that is not known is passed
# through, so a tag nobody has seen costs its meaning and not its words.
SAME = {"italic": "em", "bold": "strong", "sub": "sub", "sup": "sup", "underline": "u", "monospace": "code", "sc": "span"}
# Machinery: files, codes, and things only a printer needs.
SILENT = {"object-id", "alt-text", "long-desc", "permissions", "tex-math", "annotation", "processing-meta", "email", "fn-type", "x", "media", "inline-supplementary-material", "chem-struct"} - {"x"}


def name(e):
    return e.tag.split("}")[-1] if isinstance(e.tag, str) else ""


def attr(e, want):
    for key, value in e.attrib.items():
        if key.split("}")[-1] == want:
            return value
    return ""


def words(e):
    return " ".join("".join(e.itertext()).split())


def child(e, *path):
    for want in path:
        e = next((c for c in e if name(c) == want), None) if e is not None else None
    return e


class Paper:
    def __init__(self, root):
        self.root = root if name(root) == "article" else next(e for e in root.iter() if name(e) == "article")
        self.out = []
        self.floats = {}
        self.order = []
        self.left_out = []

    def esc(self, text):
        return html.escape(text or "", quote=True)

    # words inside a paragraph
    def inline(self, e):
        out = self.esc(e.text)
        parts = list(e)
        taxon = attr(e, "content-type") == "taxon-name"
        for at, c in enumerate(parts):
            tail = c.tail or ""
            # The genus and the species are written with nothing between them.
            if taxon and not tail and at + 1 < len(parts):
                tail = " "
            # A line break in the file between a letter and its index is only
            # where the file was folded.
            if tail.strip() == "" and "\n" in tail and at + 1 < len(parts) and name(parts[at + 1]) in ("sub", "sup"):
                tail = ""
            out += self.inline_one(c) + self.esc(tail)
        return out

    def inline_one(self, c):
        n = name(c)
        if n in SAME:
            return f"<{SAME[n]}>{self.inline(c)}</{SAME[n]}>"
        if n == "named-content" and attr(c, "content-type") == "genus-species":
            return f"<em>{self.inline(c)}</em>"
        if n in SILENT or not n:
            return ""
        if n == "break":
            return "<br>"
        if n == "etal" and not words(c):
            return "et al."
        if n == "xref":
            rid = attr(c, "rid").split()
            inner = self.inline(c)
            if attr(c, "ref-type") == "bibr" and rid and inner:
                return f'<a href="#{self.esc(rid[0])}">{inner}</a>'
            if rid and inner and attr(c, "ref-type") in ("sec", "fig", "table", "app", "boxed-text", "disp-formula", "statement", "fn", "table-fn"):
                return f'<a href="#{self.esc(rid[0])}">{inner}</a>'
            return inner
        if n in ("ext-link", "uri", "self-uri"):
            href = attr(c, "href") or words(c)
            inner = self.inline(c)
            if href.startswith(("http://", "https://")):
                return f'<a href="{self.esc(href)}">{inner}</a>'
            return inner
        if n in ("inline-formula", "alternatives", "disp-formula"):
            return self.formula(c, False)
        if n == "math":
            return self.math(c, "", False)
        if n in ("inline-graphic", "graphic"):
            return ""
        if n == "fn":
            return f" ({self.inline(c).strip()})"
        if n in ("label",) :
            return self.inline(c) + " "
        if n == "p":
            return self.inline(c) + " "
        return self.inline(c)

    def formula(self, e, display):
        label = child(e, "label")
        tex = next((t for t in e.iter() if name(t) == "tex-math"), None)
        maths = next((t for t in e.iter() if name(t) == "math"), None)
        latex = tex_of(tex) if tex is not None else ""
        if maths is not None:
            out = self.math(maths, latex, display)
        elif latex:
            out = f'<math alttext="{self.esc(latex)}" display="{"block" if display else "inline"}"><mtext>{self.esc(latex)}</mtext></math>'
        else:
            art = next((t for t in e.iter() if name(t) in ("graphic", "inline-graphic")), None)
            if display and art is not None:
                out = f'<img src="{self.esc(attr(art, "href"))}" alt="Formula">'
            else:
                out = "".join(self.esc(e.text) + self.inline_one(c) + self.esc(c.tail) for c in e if name(c) != "label") or self.inline(e)
        if display and label is not None:
            out += f"<p>{self.inline(label)}</p>"
        return out

    def math(self, e, latex, display):
        def write(m):
            n = name(m)
            if n in ("annotation", "annotation-xml"):
                return ""
            keep = "".join(f' {k}="{self.esc(m.get(k))}"' for k in ("mathvariant", "open", "close", "separators", "accent", "linethickness") if m.get(k) is not None)
            return f"<{n}{keep}>{self.esc(m.text)}" + "".join(write(c) + self.esc(c.tail) for c in m) + f"</{n}>"
        inside = "".join(write(c) for c in e) or self.esc(e.text)
        alt = f' alttext="{self.esc(latex)}"' if latex else ""
        return f'<math{alt} display="{"block" if display else "inline"}">{inside}</math>'

    # blocks
    def anchor(self, e):
        i = attr(e, "id")
        return f' id="{self.esc(i)}"' if i else ""

    def blocks(self, e, level):
        """Everything inside an element that holds blocks."""
        loose = self.esc(e.text)
        for c in e:
            n = name(c)
            if n in BLOCKS:
                self.para(loose)
                loose = self.esc(c.tail)
                self.block(c, level)
            else:
                loose += self.inline_one(c) + self.esc(c.tail)
        self.para(loose)

    def para(self, markup, attrs=""):
        if re.sub(r"<[^>]*>|\s", "", markup):
            self.out.append(f"<p{attrs}>{markup.strip()}</p>")

    def heading(self, text, level, attrs=""):
        if text.strip():
            self.out.append(f"<h{min(level, 6)}{attrs}>{text.strip()}</h{min(level, 6)}>")

    def titled(self, e):
        label, title = child(e, "label"), child(e, "title")
        parts = [self.inline(x).strip() for x in (label, title) if x is not None]
        return " ".join(p for p in parts if p)

    def section(self, e, level, instead=""):
        title = self.titled(e) or instead
        if title:
            self.heading(title, level, self.anchor(e))
        for c in e:
            if name(c) not in ("label", "title", "sec-meta"):
                self.block(c, level + 1 if title else level)

    def block(self, c, level):
        n = name(c)
        if n in ("sec", "app", "glossary", "ack", "notes", "bio"):
            instead = {"ack": "Acknowledgements", "glossary": "Abbreviations", "notes": "", "app": "Appendix"}.get(n, "")
            self.section(c, level, instead)
        elif n in ("app-group", "fn-group", "sec-group", "statement", "speech", "verse-group"):
            self.section(c, level, "Notes" if n == "fn-group" else "")
        elif n == "p":
            self.paragraph(c, level)
        elif n in ("fig", "fig-group", "table-wrap", "table-wrap-group", "boxed-text"):
            self.placed(c, level)
        elif n == "disp-formula":
            self.out.append(self.formula(c, True))
        elif n == "disp-formula-group":
            for f in c:
                self.block(f, level)
        elif n == "list":
            self.list(c, level)
        elif n == "def-list":
            title = self.titled(c)
            if title:
                self.heading(title, level)
            for item in c:
                if name(item) == "def-item":
                    term, meaning = child(item, "term"), child(item, "def")
                    m = " ".join(self.inline(p).strip() for p in meaning) if meaning is not None else ""
                    t = self.inline(term).strip() if term is not None else ""
                    self.para(f"<strong>{t}</strong> {m}")
        elif n in ("disp-quote", "verse-line", "attrib"):
            self.out.append("<blockquote>")
            self.blocks(c, level)
            self.out.append("</blockquote>")
        elif n in ("preformat", "code"):
            self.out.append(f"<pre>{self.esc(''.join(c.itertext()))}</pre>")
        elif n == "table":
            self.table(c)
        elif n == "graphic":
            self.picture([c], "")
        elif n == "supplementary-material":
            text = " ".join(x for x in (self.titled(c), self.caption(c)) if x)
            self.para(text, self.anchor(c))
        elif n in ("fn", "caption", "def"):
            self.para(" ".join(self.inline(p).strip() for p in c), self.anchor(c))
        elif n in ("label", "title", "subtitle"):
            self.para(self.inline(c))
        elif n in ("ref-list",):
            self.references(c, level)
        elif n in SILENT:
            pass
        else:
            self.blocks(c, level)

    def paragraph(self, c, level):
        """A paragraph, which the journals let hold lists and figures."""
        loose = self.esc(c.text)
        first = self.anchor(c)
        for part in c:
            if name(part) in BLOCKS:
                self.para(loose, first)
                first = ""
                loose = self.esc(part.tail)
                self.block(part, level)
            else:
                loose += self.inline_one(part) + self.esc(part.tail)
        self.para(loose, first)
        for x in c.iter():
            if name(x) == "xref":
                for rid in attr(x, "rid").split():
                    if rid in self.floats:
                        self.placed(self.floats.pop(rid), level)

    def list(self, c, level):
        kind = attr(c, "list-type")
        tag = "ol" if kind == "order" else "ul"
        title = child(c, "title")
        if title is not None:
            self.para(f"<strong>{self.inline(title)}</strong>")
        self.out.append(f"<{tag}>")
        for item in c:
            if name(item) != "list-item":
                continue
            label = child(item, "label")
            lead = self.inline(label).strip() + " " if label is not None else ""
            texts, inner = [], []
            for p in item:
                if name(p) == "label":
                    continue
                if name(p) == "p" and not any(name(x) in BLOCKS for x in p):
                    texts.append(self.inline(p).strip())
                else:
                    inner.append(p)
            self.out.append(f"<li>{lead}{'<br>'.join(texts)}</li>")
            for p in inner:
                self.block(p, level)
        self.out.append(f"</{tag}>")

    def caption(self, e):
        cap = child(e, "caption")
        if cap is None:
            return ""
        return " ".join(self.inline(p).strip() for p in cap).strip()

    def placed(self, c, level):
        n = name(c)
        i = attr(c, "id")
        self.floats.pop(i, None)
        if n in ("fig-group", "table-wrap-group"):
            text = " ".join(x for x in (self.titled(c), self.caption(c)) if x)
            self.para(text, self.anchor(c))
            for x in c:
                if name(x) not in ("label", "title", "caption"):
                    self.block(x, level)
            return
        if n == "boxed-text":
            self.out.append("<blockquote>")
            title = " ".join(x for x in (self.titled(c), self.caption(c)) if x)
            self.para(f"<strong>{title}</strong>" if title else "", self.anchor(c))
            for x in c:
                if name(x) not in ("label", "title", "caption"):
                    self.block(x, level)
            self.out.append("</blockquote>")
            return
        label = self.titled(c)
        cap = self.caption(c)
        art = [g for g in c.iter() if name(g) == "graphic"]
        if n == "fig":
            others = own_licence(c)
            if others:
                cap += " (This figure has its own copyright and is not shown.)"
                self.left_out.append(i)
                self.para(f"<strong>{label}</strong> {cap}", self.anchor(c))
            else:
                self.picture(art, f"<strong>{label}</strong> {cap}".replace("<strong></strong>", "").strip(), self.anchor(c), words(child(c, "label")) if child(c, "label") is not None else "Figure")
            for x in c:
                if name(x) in ("p", "attrib", "disp-formula", "table"):
                    self.block(x, level)
            return
        self.para(f"<strong>{label}</strong> {cap}", self.anchor(c))
        tables = [t for t in c.iter() if name(t) == "table"]
        for t in tables:
            self.table(t)
        if not tables:
            self.picture(art, "", "", words(child(c, "label")) if child(c, "label") is not None else "Table")
        for foot in c:
            if name(foot) == "table-wrap-foot":
                for f in foot:
                    self.out.append(f"<p{self.anchor(f)}><small>{' '.join(self.inline(p).strip() for p in f) if name(f) != 'p' else self.inline(f)}</small></p>")

    def picture(self, art, caption, attrs="", alt="Figure"):
        shown = [g for g in art if attr(g, "content-type") != "thumb" and attr(g, "specific-use") != "print-only"]
        self.out.append(f"<figure{attrs}>")
        for g in shown:
            self.out.append(f'<img src="{self.esc(attr(g, "href"))}" alt="{self.esc(alt)}">')
        if caption:
            self.out.append(f"<figcaption>{caption}</figcaption>")
        self.out.append("</figure>")

    def table(self, t):
        self.out.append("<table>")
        for row in t.iter():
            if name(row) != "tr":
                continue
            head = any(row in list(h.iter()) for h in t if name(h) == "thead")
            cells = ""
            for cell in row:
                tag = "th" if name(cell) == "th" or head else "td"
                span = "".join(f' {k}="{cell.get(k)}"' for k in ("colspan", "rowspan") if cell.get(k, "1") != "1")
                cells += f"<{tag}{span}>{self.inline(cell).strip()}</{tag}>"
            self.out.append(f"<tr>{cells}</tr>")
        self.out.append("</table>")

    def references(self, e, level):
        self.heading(self.titled(e) or "References", level)
        for ref in e:
            if name(ref) == "ref-list":
                self.references(ref, level + 1)
            elif name(ref) == "ref":
                label = child(ref, "label")
                lead = words(label).strip("[]. ") + ". " if label is not None and words(label) else ""
                texts = [citation(c, self) for c in ref.iter() if name(c) in ("mixed-citation", "element-citation", "citation", "nlm-citation")]
                notes = [self.inline(p).strip() for c in ref if name(c) == "note" for p in c]
                self.para(self.esc(lead) + " ".join(texts + notes), self.anchor(ref))
            elif name(ref) == "p":
                self.block(ref, level)

    def write(self):
        for group in self.root:
            if name(group) == "floats-group":
                for f in group:
                    i = attr(f, "id") or f"float-{len(self.floats)}"
                    self.floats[i] = f
        meta = child(self.root, "front", "article-meta")
        meta = meta if meta is not None else self.root
        title = child(meta, "title-group", "article-title")
        self.heading(self.inline(title) if title is not None else "Untitled", 1)
        for a in meta:
            if name(a) in ("abstract", "trans-abstract") and attr(a, "abstract-type") not in ("toc", "graphical", "teaser", "web-summary", "precis"):
                self.section(a, 2, "Abstract")
        body = child(self.root, "body")
        if body is not None:
            for c in body:
                self.block(c, 2)
        if self.floats:
            self.heading("Figures and tables", 2)
            while self.floats:
                self.placed(self.floats.pop(next(iter(self.floats))), 2)
        back = child(self.root, "back")
        if back is not None:
            for c in back:
                self.block(c, 2)
        return "\n".join(self.out)


BLOCKS = {"p", "sec", "fig", "fig-group", "table-wrap", "table-wrap-group", "boxed-text", "disp-formula", "disp-formula-group", "list", "def-list", "disp-quote", "preformat", "code", "graphic", "supplementary-material", "table", "statement", "speech", "verse-group", "ref-list", "app", "fn-group", "glossary", "ack", "notes"}


def own_licence(fig):
    p = child(fig, "permissions")
    said = words(p).lower() if p is not None else ""
    if p is not None:
        links = " ".join(attr(x, "href") for x in p.iter()) + said
        if not re.search(r"creativecommons\.org/(licenses/by(-sa)?/|publicdomain/)|cc[ -]by([ ,.]|$)|public domain", links.lower()):
            return True
    cap = child(fig, "caption")
    told = words(cap).lower() if cap is not None else ""
    return "with permission" in told or "by permission" in told or "all rights reserved" in told


def tex_of(e):
    raw = "".join(e.itertext())
    m = re.search(r"\\begin\{document\}(.*?)\\end\{document\}", raw, re.S)
    raw = (m.group(1) if m else raw).strip()
    for mark in ("$$", "$"):
        if raw.startswith(mark) and raw.endswith(mark) and len(raw) >= 2 * len(mark):
            raw = raw[len(mark) : -len(mark)]
            break
    return " ".join(raw.split())


LETTERS = ("italic", "bold", "sub", "sup", "sc", "underline", "monospace", "roman", "named-content", "styled-content")


def between(before, after):
    """What stands between two parts written with nothing between them."""
    if before is None:
        return ""
    if before in ("name", "string-name") and after in ("name", "string-name"):
        return ", "
    return "" if before in LETTERS or after in LETTERS else " "


def citation(e, paper):
    doi = next((words(x) for x in e.iter() if name(x) == "pub-id" and attr(x, "pub-id-type") == "doi"), "")
    pmc = next((words(x) for x in e.iter() if name(x) == "pub-id" and attr(x, "pub-id-type") in ("pmcid", "pmc")), "")
    in_link = lambda x: attr(x, "href").partition("doi.org/")[2] if "doi.org/10." in attr(x, "href") else ""
    doi = doi or next((in_link(x) for x in e.iter() if in_link(x)), "")
    if name(e) == "element-citation" or not (e.text or "").strip() and not any((c.tail or "").strip() for c in e):
        text = built(e, paper)
    else:
        def flat(x):
            out = paper.esc(x.text)
            before = None
            for c in x:
                n = name(c)
                if n == "pub-id" or n == "ext-link" and in_link(c):
                    said = ""
                elif n in ("string-name", "person-group", "name", "ext-link"):
                    said = flat(c) if n != "name" else person(c, paper)
                else:
                    said = paper.inline_one(c)
                if said:
                    out += between(before, n) + said
                    before = n
                if c.tail:
                    out += paper.esc(c.tail)
                    before = None
            return out
        text = flat(e)
    text = re.sub(r"\s+", " ", text).strip()
    if "..." not in text:
        text = text.replace("..", ".")
    text = re.sub(r"(\s*(\[(PubMed|PMC free article|Google Scholar|DOI|CrossRef|Ref list)\]|\[\]|\(\)|(https?://(dx\.)?doi\.org/?|[Dd][Oo][Ii]:?|PMID:?|PMCID:?)(?=[\s.;,]|$)|[;,](?=\s*[.;,]|$)))+[\s.;,]*$", "", text).rstrip()
    if text and text[-1] not in ".?!":
        text += "."
    if pmc:
        number = pmc if pmc.startswith("PMC") else "PMC" + pmc
        text += f' <a href="https://europepmc.org/article/PMC/{number}">{number}</a>'
    elif doi:
        text += f' <a href="https://doi.org/{paper.esc(doi)}">doi:{paper.esc(doi)}</a>'
    return text


def person(e, paper):
    last, first = child(e, "surname"), child(e, "given-names")
    return " ".join(paper.inline(x).strip() for x in (last, first) if x is not None)


def built(e, paper):
    """A reference given only as its parts."""
    who = []
    for x in e.iter():
        if name(x) in ("name", "string-name") and child(x, "surname") is not None:
            who.append(person(x, paper))
        elif name(x) == "collab":
            who.append(paper.inline(x).strip())
        elif name(x) == "etal":
            who.append("et al")
    get = lambda n: next((paper.inline(x).strip() for x in e if name(x) == n), "")
    out = [", ".join(who)] if who else []
    out += [x for x in (get("article-title") or get("chapter-title"),) if x]
    where = f"<em>{get('source')}</em>" if get("source") else ""
    if get("year"):
        where += (" " if where else "") + get("year")
    if get("volume"):
        where += ";" + get("volume")
        if get("issue"):
            where += f"({get('issue')})"
    pages = get("fpage") or get("elocation-id")
    if pages:
        where += ":" + pages + ("\u2013" + get("lpage") if get("lpage") and get("lpage") != pages else "")
    out += [where] if where else []
    out += [get("publisher-name")] if get("publisher-name") else []
    out += [paper.inline(x).strip() for x in e if name(x) == "comment"]
    return ". ".join(x.rstrip(".") for x in out if x)


def check(path):
    root = E.parse(path).getroot()
    paper = Paper(root)
    page = paper.write()
    plain = html.unescape(re.sub(r"<[^>]*>", " ", re.sub(r"</?(em|strong|sub|sup|u|a|span|small|code)\b[^>]*>", "", page)))
    shown = "".join(plain.split())
    miss = []
    top = paper.root
    for part in top:
        if name(part) not in ("body", "back", "floats-group"):
            continue
        for e in part.iter():
            if name(e) in ("p", "title", "td", "th", "label") and not any(name(c) in BLOCKS or name(c) in ("fn", "inline-formula", "alternatives") for c in e.iter() if c is not e):
                w = "".join(words(e).split())
                if w and w not in shown:
                    miss.append((name(e), words(e)[:90]))
    return page, miss, paper


if __name__ == "__main__":
    if sys.argv[1] == "--check":
        for path in sys.argv[2:]:
            page, miss, paper = check(path)
            print(path.split("/")[-1], len(page), "headings", len(re.findall("<h[2-6]", page)), "figures", page.count("<img"), "tables", page.count("<table>"), "refs left out", paper.left_out, "missing", len(miss), miss[:6])
    else:
        print(check(sys.argv[1])[0])
