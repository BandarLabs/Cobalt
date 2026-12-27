"""Makes fixtures/alice.epub, a whole novel to send, from pg11.txt.

    python3 -I fixture.py pg11.txt
"""
import html, pathlib, re, sys, zipfile

text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8-sig")
text = re.split(r"\*\*\* (?:START|END) OF .*\*\*\*", text)[1]
text = text[text.rindex("CHAPTER I.\nDown the Rabbit-Hole"):] if "CHAPTER I.\nDown the Rabbit-Hole" in text else text
chapters = re.split(r"\n(?=CHAPTER [IVXL]+\.\n)", "\n" + text.strip())
chapters = [chapter.strip() for chapter in chapters if chapter.strip()]
STAMP = (2000, 1, 1, 0, 0, 0)
out = pathlib.Path(__file__).resolve().parent.parent / "fixtures" / "alice.epub"
with zipfile.ZipFile(out, "w") as book:
    def put(name, words, how=zipfile.ZIP_DEFLATED):
        book.writestr(zipfile.ZipInfo(name, STAMP), words, how, 9)
    put("mimetype", "application/epub+zip", zipfile.ZIP_STORED)
    put("META-INF/container.xml", '<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>')
    items = "".join(f'<item id="c{n}" href="c{n}.xhtml" media-type="application/xhtml+xml"/>' for n in range(len(chapters)))
    spine = "".join(f'<itemref idref="c{n}"/>' for n in range(len(chapters)))
    put("book.opf", f'<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="i"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="i">alice</dc:identifier><dc:title>Alice\'s Adventures in Wonderland</dc:title><dc:creator>Lewis Carroll</dc:creator><dc:language>en</dc:language></metadata><manifest>{items}</manifest><spine>{spine}</spine></package>')
    for number, chapter in enumerate(chapters):
        head, *body = re.split(r"\n\s*\n", chapter)
        page = f"<h2>{html.escape(' '.join(head.split()))}</h2>" + "".join(
            f"<p>{html.escape(' '.join(part.split()))}</p>" for part in body if part.strip())
        put(f"c{number}.xhtml", f'<?xml version="1.0" encoding="utf-8"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>Alice</title></head><body>{page}</body></html>')
print(len(chapters), "chapters", out.stat().st_size, "bytes")
