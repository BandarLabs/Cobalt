#!/usr/bin/env python3
"""Writes the files that drive-sent.kobo finds waiting on the reader.

They are what `kobo send` would have left there: a Cooklang recipe, a saved
page, an export of two recipes and a page with no recipe in it. The recipes
were written for this test.

Usage: fixtures.py ../fixtures/sent
"""

import gzip
import hashlib
import io
import json
import pathlib
import sys
import zipfile

COOK = """---
title: Thin pancakes
servings: 4
tags: [Breakfast]
prep time: 10
cook time: 20
---

= Batter =

Whisk @eggs{3} and @plain flour{125%g}(sifted) in a #large bowl{} until smooth.

Pour in @milk{250%ml} a little at a time, then add @salt{=1%pinch}. Leave to stand for ~{15%minutes}.

= To cook =

Melt a little @butter{25%g} in a #frying pan{} over a medium heat.

Fry a thin layer of batter for ~{1%minute}, turn it over, and fry it again until it is brown in places.

> The batter keeps until the next day in a cold place.
"""

PAGE = """<!DOCTYPE html><html><head><title>Baked potatoes</title>
<script type="application/ld+json">%s</script></head><body><h1>Baked potatoes</h1></body></html>
""" % json.dumps({
    "@context": "https://schema.org",
    "@type": "Recipe",
    "name": "Baked potatoes with chives",
    "url": "https://recipes.example/baked-potatoes",
    "recipeYield": ["2", "2 servings"],
    "prepTime": "PT5M",
    "totalTime": "PT1H20M",
    "recipeCategory": "Supper",
    "recipeIngredient": ["2 large potatoes", "1 tbsp olive oil", "&frac12; tsp salt",
                         "4 tbsp soured cream", "Small bunch of chives"],
    "recipeInstructions": [
        {"@type": "HowToStep", "text": "Heat the oven to 200 C."},
        {"@type": "HowToStep", "text": "Rub the potatoes with the oil and salt."},
        {"@type": "HowToStep", "text": "Bake for 1 hour 15 minutes, until soft in the middle."},
        {"@type": "HowToStep", "text": "Cut each open and add the cream and chives."},
    ],
})

EXPORT = [
    {"name": "Bean chilli", "source": "A friend", "servings": "Serves 6", "cook_time": "1 hour",
     "categories": ["Supper"], "notes": "Better the next day.",
     "ingredients": "2 onions\n2 tbsp oil\n1 tsp chilli powder\n2 tins (400 g) kidney beans\n"
                    "1 tin (400 g) tomatoes\n\nTo serve:\nRice",
     "directions": "Fry the onions in the oil until soft.\n\nAdd the chilli powder and stir for "
                   "1 minute.\n\nAdd the beans and tomatoes and simmer for 45 minutes."},
    {"name": "Oat biscuits", "source": "A friend", "servings": "18 biscuits",
     "categories": ["Baking"],
     "ingredients": "100 g oats\n100 g flour\n75 g butter\n50 g sugar",
     "directions": "1. Rub the butter into the flour.\n2. Stir in the oats and sugar and press "
                   "together.\n3. Roll out, cut into rounds and bake for 12-15 minutes."},
]


def archive():
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as box:
        for recipe in EXPORT:
            entry = zipfile.ZipInfo(recipe["name"] + ".paprikarecipe", (2025, 1, 1, 0, 0, 0))
            box.writestr(entry, gzip.compress(json.dumps(recipe).encode(), mtime=0))
    return out.getvalue()


def main():
    root = pathlib.Path(sys.argv[1]) / "cobalt-sim-data" / "recipebox"
    root.mkdir(parents=True, exist_ok=True)
    for old in root.iterdir():
        old.unlink()
    files = [
        ("pancakes", "cook", COOK.encode()),
        ("Baked potatoes", "html", PAGE.encode()),
        ("Export", "zip", archive()),
        ("Opening hours", "html", b"<html><body>Open every day.</body></html>"),
    ]
    listed = []
    for title, kind, data in files:
        digest = hashlib.sha256(data).hexdigest()
        name = f"sent-{digest[:16]}.{kind}"
        (root / name).write_bytes(data)
        listed.append({"file": name, "title": title, "kind": kind, "bytes": str(len(data)),
                       "sha256": digest})
    listing = {"format": "app-inbox", "version": "1", "files": listed}
    (root / "inbox.v1").write_text(json.dumps(listing))


if __name__ == "__main__":
    main()
