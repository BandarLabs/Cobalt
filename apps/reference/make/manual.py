"""Makes the sample manual that comes with Reference.

    python3 -I make/manual.py

The manual is SDK.md at the root of this repository, cut into a page for each
of its chapters. Only what that file uses of Markdown is understood here.
"""

import re
import subprocess
import sys
from html import escape
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT / "crates/kobo-library-host/tools"))
import pack  # noqa: E402


def anchor(text):
    """The name a heading is linked to by, as the site that shows it makes it."""
    return re.sub(r"[^\w\- ]", "", text.lower()).replace(" ", "-")


def plain(text):
    text = re.sub(r"\[([^\]]*)\]\([^)]*\)", r"\1", text)
    return re.sub(r"[`*]", "", text)


class Pages:
    def __init__(self, text):
        self.pages = []
        self.places = {}
        fenced = False
        for line in text.split("\n"):
            fenced ^= line.lstrip().startswith("```")
            heading = None if fenced else re.match(r"(#{1,2}) (.*)", line)
            if heading:
                title = plain(heading[2])
                self.pages.append((title, []))
                self.places[anchor(heading[2])] = (len(self.pages) - 1, "")
            else:
                self.pages[-1][1].append(line)
                deeper = None if fenced else re.match(r"#{3,6} (.*)", line)
                if deeper:
                    name = anchor(deeper[1])
                    self.places[name] = (len(self.pages) - 1, name)

    def words(self, text):
        """Sets code, bold and links in a run of words."""
        # Code is taken out first and put back last, so that a star or a
        # bracket in it is not read as a mark. Inside a line it is set in
        # italics, as the converter sets it.
        code = []

        def aside(found):
            code.append(escape(found[1], quote=False))
            return f"\0{len(code) - 1}\0"

        # A name in square brackets alone is a link that only the generator
        # of the API pages can follow.
        text = re.sub(r"\[(`[^`]+`)\](?!\()", r"\1", text)
        text = escape(re.sub(r"`([^`]+)`", aside, text), quote=False)
        text = re.sub(r"\*\*([^*]+)\*\*", r"<b>\1</b>", text)
        text = re.sub(r"(?<![\w*])\*([^*\s][^*]*)\*(?!\w)", r"<i>\1</i>", text)
        text = re.sub(r"\[([^\]]*)\]\(([^)\s]*)\)", self.link, text)
        return re.sub(r"\0(\d+)\0", lambda found: f"<i>{code[int(found[1])]}</i>", text)

    def link(self, found):
        words, target = found[1], found[2]
        if target.startswith("https://"):
            return f'<a href="{target}">{words}</a>'
        if target.startswith("#") and target[1:] in self.places:
            page, name = self.places[target[1:]]
            return f'<a href="@{page}{"#" + name if name else ""}">{words}</a>'
        # A file of the repository, which is not in the manual.
        return words

    def page(self, number):
        title, lines = self.pages[number]
        out, headings = [f"<h1>{escape(title, quote=False)}</h1>"], []
        at = 0
        while at < len(lines):
            line = lines[at]
            at += 1
            if line.strip() in ("", "---") or line.lstrip().startswith("<"):
                continue
            if line.lstrip().startswith("```"):
                block = []
                while at < len(lines) and not lines[at].lstrip().startswith("```"):
                    block.append(lines[at])
                    at += 1
                at += 1
                indent = min((len(b) - len(b.lstrip()) for b in block if b.strip()), default=0)
                code = "\n".join(b[indent:] for b in block)
                out.append(f"<pre>{escape(code, quote=False)}</pre>")
                continue
            heading = re.match(r"(#{3,6}) (.*)", line)
            if heading:
                level, name = len(heading[1]) - 1, anchor(heading[2])
                headings.append((name, plain(heading[2])))
                words = escape(plain(heading[2]), quote=False)
                out.append(f'<h{level}><span id="{name}"></span>{words}</h{level}>')
                continue
            if line.startswith("|"):
                rows = [line]
                while at < len(lines) and lines[at].startswith("|"):
                    rows.append(lines[at])
                    at += 1
                out.append(self.table(rows))
                continue
            if re.match(r"\s*([-*]|\d+\.) ", line):
                items = [line]
                while at < len(lines) and (lines[at].strip() or self.goes_on(lines, at)):
                    items.append(lines[at])
                    at += 1
                out.append(self.items(items))
                continue
            block = [line]
            while at < len(lines) and lines[at].strip() and not re.match(
                r"\s*(```|\||#{1,6} |[-*] |\d+\. )", lines[at]
            ):
                block.append(lines[at])
                at += 1
            if line.startswith("> "):
                words = self.words(" ".join(b.removeprefix(">").strip() for b in block))
                out.append(f"<blockquote><p>{words}</p></blockquote>")
            else:
                out.append(f"<p>{self.words(' '.join(b.strip() for b in block))}</p>")
        return "".join(out), headings

    @staticmethod
    def goes_on(lines, at):
        """Whether a list goes on after a blank line."""
        return at + 1 < len(lines) and re.match(r"([-*]|\d+\.) |  +\S", lines[at + 1])

    def items(self, lines):
        kind = "ol" if re.match(r"\s*\d", lines[0]) else "ul"
        items = []
        for line in lines:
            mark = re.match(r"\s*([-*]|\d+\.) (.*)", line)
            if mark:
                items.append(mark[2])
            elif line.strip():
                items[-1] += " " + line.strip()
        return f"<{kind}>" + "".join(f"<li>{self.words(i)}</li>" for i in items) + f"</{kind}>"

    def table(self, rows):
        out = []
        for number, row in enumerate(rows):
            if number == 1:
                continue
            cells = re.split(r"(?<!\\)\|", row.strip().strip("|"))
            kind = "th" if number == 0 else "td"
            cells = (self.words(cell.strip().replace("\\|", "|")) for cell in cells)
            out.append("<tr>" + "".join(f"<{kind}>{c}</{kind}>" for c in cells) + "</tr>")
        return "<table>" + "".join(out) + "</table>"


def main():
    pages = Pages((ROOT / "SDK.md").read_text(encoding="utf8"))
    articles, titles, contents = [], [], []
    for number, (title, _) in enumerate(pages.pages):
        html, headings = pages.page(number)
        articles.append((title, html))
        titles.append((number, "", "", title))
        contents.append((0, number, "", title))
        for name, heading in headings:
            titles.append((number, name, title, heading))
            contents.append((1, number, name, heading))
    dated = subprocess.run(
        ["git", "log", "-1", "--format=%cs", "--", "SDK.md"],
        cwd=ROOT, capture_output=True, text=True, check=True,
    ).stdout.strip()
    out = HERE.parent / "sample/sdk.manual"
    meta = {
        "title": "The Kobo application SDK",
        "language": "en",
        "date": dated,
        "creator": "Cobalt contributors",
        "licence": "AGPL-3.0",
        "source": "SDK.md",
        "description": "How to write an app for Cobalt, from the first screen to the Store.",
        "front": 0,
    }
    pack.write(out, meta, articles, titles, contents)
    pack.check(out)


if __name__ == "__main__":
    main()
