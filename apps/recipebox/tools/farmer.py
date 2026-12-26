#!/usr/bin/env python3
"""Takes the three recipes that come with Recipe Box out of their book.

The book is The Boston Cooking-School Cook Book by Fannie Merritt Farmer, in
the revised edition of 1906 as reprinted in 1910, Project Gutenberg ebook 65061:

    https://www.gutenberg.org/cache/epub/65061/pg65061.txt

The words are the book's. The method is cut into steps at the places listed
here, and nothing else is changed: line breaks are joined, and a step that
began after a semicolon is given a capital.

Usage: farmer.py pg65061.txt ../data/recipes.txt
"""

import re
import sys

SOURCE = ("The Boston Cooking-School Cook Book, Fannie Merritt Farmer, 1910")
URL = "https://www.gutenberg.org/ebooks/65061"
# Title in the book, category, and the first words of each step after the
# first.
WANTED = [
    ("Split Pea Soup", "Soups", ["Simmer three", "Add butter", "Dilute with", "The water in"]),
    ("Soft Molasses Gingerbread", "Baking", ["Remove from fire", "Then add milk", "Bake fifteen"]),
    ("Indian Pudding", "Puddings", ["add molasses", "pour into", "serve with", "If baked"]),
]


def section(lines, title):
    at = next(i for i, line in enumerate(lines)
              if line.strip() == title and line.startswith("          ") and not lines[i + 1].strip())
    at += 2
    ingredients = []
    while lines[at].strip():
        ingredients.append(lines[at].strip())
        at += 1
    at += 1
    method = []
    while lines[at].strip():
        method.append(lines[at].strip())
        at += 1
    return ingredients, " ".join(method)


def steps(method, starts):
    places = [0]
    for start in starts:
        place = method.index(start, places[-1])
        assert method[place - 2] in ".;,", (start, method[place - 5:place])
        places.append(place)
    cut = [method[a:b].strip() for a, b in zip(places, places[1:] + [len(method)])]
    assert re.sub(r"\s", "", "".join(cut)) == re.sub(r"\s", "", method)
    cut = [re.sub(r"[;,]$", ".", step) for step in cut]
    return [step[0].upper() + step[1:] for step in cut]


def main():
    lines = open(sys.argv[1], encoding="utf-8-sig").read().split("\n")
    recipes = []
    for title, category, starts in WANTED:
        ingredients, method = section(lines, title)
        out = [f"T {title}", f"s {SOURCE}", f"u {URL}", f"c {category}"]
        out += [f"i {line}" for line in ingredients]
        out += [f"p {step}" for step in steps(method, starts)]
        recipes.append((title.lower(), out))
    recipes.sort()
    with open(sys.argv[2], "w", encoding="utf-8") as box:
        box.write("recipebox 1\n")
        for _, out in recipes:
            box.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
