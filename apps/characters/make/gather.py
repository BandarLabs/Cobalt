"""Reads every novel in novels.tsv into a list, one at a time.

    python3 -I gather.py CASTS OUT [most]

CASTS is the program built from examples/casts.rs, and OUT the folder the
lists go into. A text is fetched from Project Gutenberg's copy for programs,
read, and deleted before the next one is asked for, two seconds later. What is
in OUT already is not fetched again, so this can be stopped at any time. An
empty file there is a novel that was refused; OUT/log.tsv says why.
"""
import gzip, pathlib, subprocess, sys, tempfile, time, urllib.error, urllib.request

HERE = pathlib.Path(__file__).resolve().parent
HOST = "https://gutenberg.pglaf.org/cache/epub/{0}/pg{0}.txt"
PAUSE = 2


def fetched(number):
    for wait in (0, 20, 60):
        time.sleep(wait)
        try:
            # Packed, a text is a third of the size, for both ends.
            asked = urllib.request.Request(HOST.format(number), headers={"Accept-Encoding": "gzip"})
            with urllib.request.urlopen(asked, timeout=60) as answer:
                text = answer.read()
                packed = answer.headers.get("Content-Encoding") == "gzip"
                return gzip.decompress(text) if packed else text
        except urllib.error.HTTPError as error:
            if error.code in (403, 429):
                sys.exit(f"the host refuses: {error}")
            if error.code == 404:
                return None
        except (OSError, EOFError):
            pass
        finally:
            time.sleep(PAUSE)
    return None


def main():
    casts, out = pathlib.Path(sys.argv[1]).resolve(), pathlib.Path(sys.argv[2])
    most = int(sys.argv[3]) if len(sys.argv) > 3 else None
    out.mkdir(parents=True, exist_ok=True)
    rows = (HERE / "novels.tsv").read_text(encoding="utf-8").splitlines()
    for row in rows[:most]:
        novel = row.split("\t")[0]
        if (out / f"{novel}.txt").exists():
            continue
        texts = [fetched(number) for number in novel.split("+")]
        if None in texts:
            print(novel, "could not be fetched", flush=True)
            continue
        with tempfile.TemporaryDirectory(dir=out.parent) as here:
            here = pathlib.Path(here)
            (here / f"{novel}.txt").write_bytes(b"\n".join(texts))
            (here / "one.tsv").write_text(row + "\n", encoding="utf-8")
            said = subprocess.run([casts, here / "one.tsv", here, out], capture_output=True, text=True)
        with open(out / "log.tsv", "a", encoding="utf-8") as log:
            log.write(said.stdout)
        if said.returncode:
            print(novel, said.stderr.strip()[-200:], flush=True)


if __name__ == "__main__":
    main()
