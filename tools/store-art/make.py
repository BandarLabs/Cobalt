#!/usr/bin/env python3
"""Cuts the pictures the Store shows apps by out of the apps' own screenshots.

Every app has a square of its own screen, close enough to be read at the size
of a row, and up to three whole screens for its page. They are committed
beside this file's output in crates/kobo-store-art, because a build has no
screenshots to cut and a reader has no connection to fetch them with.

    python3 tools/store-art/make.py            every app
    python3 tools/store-art/make.py sudoku     only these

An app that is not in PICTURES is refused, so a new one is given its picture
in the change that adds it.
"""
import glob
import json
import os
import sys

from PIL import Image, ImageDraw, ImageFont, ImageOps

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
OUT = os.path.join(ROOT, "crates/kobo-store-art/art")
SITE = "docs/media/site/apps"
SIDE = 392
SCREEN = (310, 419)
WHOLE = 1072


def shot(app, name):
    for folder in (f"apps/{app}/screenshots", f"examples/{app}/screenshots", f"{SITE}/{app}"):
        found = sorted(glob.glob(f"{ROOT}/{folder}/**/{name}.png", recursive=True))
        if found:
            return found[0]
    path = f"{ROOT}/{SITE}/{name}.png"
    if os.path.exists(path):
        return path
    raise SystemExit(f"{app} has no screenshot named {name}")


def opened(path):
    picture = Image.open(path).convert("RGB")
    if picture.width != WHOLE:
        picture = picture.resize((WHOLE, picture.height * WHOLE // picture.width), Image.LANCZOS)
    return picture


# The screenshot an app's square is cut from, where in it that is as left, top
# and side, and the screens its page shows. The tint is what a colour panel
# lays under a picture that is ink on paper.
TEXT = 560
PICTURES = {
    "arxiv": ("formulas", (170, 690, 640), "#cfe0f0", ["listing", "abstract", "figure"]),
    "audiobook": (None, None, None, ["player", "chapters", "sleep"]),
    "backgammon": ("backgammon-match", (16, 316, 558), "#c9e2cf", ["backgammon-match", "backgammon-opening", "backgammon-selected"]),
    "birds": ("birds-colour", (110, 170, 700), None, ["birds"]),
    "brief": ("brief", (14, 282, 640), "#f2e2b8", ["brief", "story"]),
    "browser": ("article", (14, 105, 640), "#f3d2bd", ["article", "links", "index"]),
    "calibre-web": ("reading", (14, 50, TEXT), "#d8e6c8", ["private-catalog", "reading"]),
    "chat": ("answer", (14, 225, 640), "#cfe8e4", ["answer", "type", "service"]),
    "crossword": ("completed", (214, 254, 648), "#f6d3c4", ["clue-entry", "completed", "crossword-midi"]),
    "deck": ("fifteen-pads", (52, 225, 590), "#dcd6f0", ["fifteen-pads", "run-finished"]),
    "draft": ("line", None, "#a9d3d6", ["keys", "page", "menu"]),
    "fanshelf": ("reading", (14, 45, TEXT), "#f3cfd6", ["shelf", "reading", "work"]),
    "fieldbook": ("tally", (14, 370, 640), "#cfe3c4", ["tally", "search", "packs"]),
    "flashcards": ("question-japanese-svg", (276, 400, 520), "#f6e2a8", ["media", "deck-picker", "long-answer"]),
    "frame": ("frame", (50, 230, 970), None, ["frame", "settings"]),
    "gallery": ("controls", (14, 330, 660), "#d9dfe8", ["buttons", "controls", "text"]),
    "grimoire": ("party-member", (14, 185, 650), "#ecd3b4", ["initiative", "party-member", "rule"]),
    "gutenbird": (None, None, None, ["shelf", "book", "reading"]),
    "habits": ("done", (14, 325, 640), "#d6ebc6", ["done", "stats", "edit"]),
    "hn": ("thread", (14, 165, 640), "#f6cfa8", ["stories", "thread"]),
    "homepanel": ("grid", (45, 250, 450), "#cfe0f6", ["grid", "climate", "edit"]),
    "inkling": ("solved", (212, 242, 650), "#cfe8d2", ["knowledge", "solved", "stats"]),
    "kitchencard": ("ingredients", (14, 395, 640), "#f4dcb4", ["tonight", "cooking", "ingredients"]),
    "lichess": ("computer-selection", (53, 297, 966), "#f0d9a8", ["computer-selection", "home", "game"]),
    "linkwarden": ("inbox", (14, 205, 640), "#cde2ee", ["inbox", "reader"]),
    "logicpack": ("completed", (50, 210, 972), "#e3d3f3", ["completed", "slitherlink", "hashi"]),
    "magnet": ("magnet", (322, 390, 440), "#d5dbe6", ["magnet", "no-magnet"]),
    "mirror": ("mirror", (208, 454, 576), "#c4d2ff", ["mirror", "desktop"]),
    "morse": ("sending", (190, 300, 700), "#f7e08c", ["sending"]),
    "musicstand": ("zoom-staff", (14, 330, 700), "#efe3c8", ["stand", "library", "setlist"]),
    "needles": ("project", (290, 470, 520), "#f0c9d4", ["project", "patterns", "pattern"]),
    "nonograms": ("picture-completed", (268, 198, 538), "#e3d3f3", ["play", "picture-completed", "large-board"]),
    "panels": ("reader", (78, 190, 900), "#cfe6da", ["library", "reader"]),
    "paperterm": ("terminal", (14, 190, 420), "#cdd8cf", ["terminal", "welcome"]),
    "parlor": ("draughts", (48, 322, 976), "#bfe0c4", ["draughts", "reversi", "morris"]),
    "parser": ("parser-game", (14, 105, 640), "#d9d0e8", ["parser-game"]),
    "post": ("reply-sent", (14, 290, 620), "#f3dcc4", ["inbox", "reply-sent", "draft"]),
    "pubquiz": ("question", (14, 255, 640), "#f6d9a0", ["home", "question", "setup"]),
    "readeck": ("inbox", (14, 190, 640), "#d2e4d4", ["inbox", "controls"]),
    "readlater": ("readlater-article", (14, 105, TEXT), "#dcdcf2", ["readlater-queue", "readlater-article"]),
    "rss": ("articles", (14, 298, 640), "#f7d5ae", ["articles", "browse-feeds"]),
    "rss-miniflux": ("reading", (268, 120, 536), "#e6ddc4", ["unread", "reading"]),
    "sidekick": ("question", (14, 190, 640), "#d3dcea", ["sidekick", "asking", "question"]),
    "stash": ("home", (14, 165, 640), "#e2dcea", ["home", "note", "filter"]),
    "sudoku": ("game", (112, 244, 848), "#c9dcf5", ["game", "completed"]),
    "syncthing": ("first-sync", (14, 200, 700), "#cbe4ea", ["first-sync", "syncthing-folders"]),
    "tailscale": ("tailscale-connected", (14, 200, 700), "#dadada", ["tailscale-connected", "tailscale-sign-in"]),
    "tictactoe": ("game", (48, 330, 976), "#f5d0cc", ["game", "solo"]),
    "todo": ("list", (14, 262, 600), "#f5e6ae", ["list", "compose"]),
    "vault": ("note", (14, 45, TEXT), "#dfe4c4", ["home", "note", "search"]),
    "verses": ("reading", (125, 50, 640), "#ead7e6", ["today", "reading", "browse-offline"]),
    "zotero-reader": ("reading", (14, 115, TEXT), "#cfdce6", ["reading"]),
}


def covers(paths, places):
    """Covers beside and under one another, each filling its place."""
    picture = Image.new("RGB", (SIDE, SIDE), "white")
    for path, (left, top, wide, tall) in zip(paths, places):
        picture.paste(ImageOps.fit(Image.open(path).convert("RGB"), (wide, tall), Image.LANCZOS), (left, top))
    return picture


def line():
    """The line under the caret of Draft, set as Draft sets it, but larger."""
    picture = Image.new("RGB", (SIDE, SIDE), "white")
    pen = ImageDraw.Draw(picture)
    face = ImageFont.truetype(f"{ROOT}/crates/kobo-text/fonts/Literata-Regular.ttf", 50)
    for nth, words in enumerate(["She counted", "the boats", "out, as her", "mother had"]):
        pen.text((40, 40 + nth * 68), words, fill="black", font=face)
    end = 40 + pen.textlength("mother had", font=face) + 4
    pen.rectangle((end, 40 + 3 * 68 + 8, end + 3, 40 + 3 * 68 + 62), fill="black")
    return picture


def square(app, source, cut):
    if app == "gutenbird":
        # Two of the covers its first shelf opens on, whole, as they stand there.
        shelf = f"{HERE}/covers"
        picture = Image.new("RGB", (SIDE, SIDE), "#d9e4ec")
        for nth, name in enumerate(["dracula", "frankenstein"]):
            cover = ImageOps.fit(Image.open(f"{shelf}/{name}.jpg").convert("RGB"), (168, 258), Image.LANCZOS)
            picture.paste(cover, (20 + nth * 184, 67))
        return picture
    if app == "audiobook":
        return covers([f"{ROOT}/examples/audiobook/assets/classics/{AUDIO}"], [(0, 0, SIDE, SIDE)])
    if app == "draft":
        return line()
    left, top, side = cut
    return opened(shot(app, source)).crop((left, top, left + side, top + side)).resize((SIDE, SIDE), Image.LANCZOS)


AUDIO = "oz.jpg"


def keep(picture, path, colour):
    """The panel's sixteen greys, or as few colours as a photograph needs."""
    if colour:
        picture = picture.quantize(128, dither=Image.Dither.NONE)
        picture.save(path, optimize=True)
        return
    grey = picture.convert("L").point(lambda level: round(level / 17))
    packed = grey.convert("P")
    packed.putpalette([level * 17 for level in range(16) for _ in range(3)])
    packed.save(path, optimize=True, bits=4)


def table():
    """What the reader is told of every picture: its bytes, its screens and
    the tint a colour panel lays under it."""
    rows = []
    for app in sorted(PICTURES):
        tint, screens = PICTURES[app][2], PICTURES[app][3]
        shade = "None" if tint is None else f"Some([{', '.join(str(int(tint[at:at + 2], 16)) for at in (1, 3, 5))}])"
        pages = "".join(f'            include_bytes!("../art/{app}-{nth}.png"),\n' for nth in range(1, len(screens) + 1))
        rows.append(
            f'    Shown {{\n        id: "{app}",\n        tint: {shade},\n        square: include_bytes!("../art/{app}.png"),\n'
            f"        screens: &[\n{pages}        ],\n    }},\n"
        )
    with open(f"{OUT}/../src/table.rs", "w") as file:
        file.write("//! Written by tools/store-art/make.py.\nuse crate::Shown;\n\npub const SHOWN: &[Shown] = &[\n" + "".join(rows) + "];\n")


def main(wanted):
    os.makedirs(OUT, exist_ok=True)
    apps = {}
    for path in glob.glob(f"{ROOT}/apps/*/cobalt-app.json") + glob.glob(f"{ROOT}/examples/*/cobalt-app.json"):
        with open(path) as file:
            apps[json.load(file)["id"]] = path
    missing = sorted(set(apps) - set(PICTURES))
    if missing:
        raise SystemExit("No picture for " + ", ".join(missing))
    for app in wanted or sorted(PICTURES):
        source, cut, tint, screens = PICTURES[app]
        keep(square(app, source, cut), f"{OUT}/{app}.png", tint is None)
        for nth, name in enumerate(screens, 1):
            picture = opened(shot(app, name)).resize(SCREEN, Image.LANCZOS)
            keep(picture, f"{OUT}/{app}-{nth}.png", False)
    table()


if __name__ == "__main__":
    main(sys.argv[1:])
