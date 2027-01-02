"""Writes assets/quotes.txt, which the app ships, from make/quotes.txt.

Usage: python3 make/generate.py

Run make/check.py first: this only puts the lines in order. A quotation is
easier to work out the longer it is and the more short words and apostrophes it
has, so those come first. Its name is taken from its own letters, and the app
makes its code from the name, so neither changes when the order does.
"""

import hashlib
import pathlib
import re
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from quotes import HERE, read  # noqa: E402


# What the list says of a quotation before it is solved. Each work is put here
# by hand, under the plainest word for what it is.
KINDS = {
    "A novel": """Barchester Towers|Dracula|A Tale of Two Cities|Bleak House
        |David Copperfield|Great Expectations|Oliver Twist|The Pickwick Papers
        |Jane Eyre|Robinson Crusoe|The Age of Innocence|The House of Mirth
        |Wuthering Heights|Crime and Punishment|Adam Bede|Middlemarch
        |The Mill on the Floss|The Time Machine|The War of the Worlds
        |Moby-Dick|The Call of the Wild|Emma|Mansfield Park|Northanger Abbey
        |Persuasion|Pride and Prejudice|Sense and Sensibility
        |Three Men in a Boat|Lord Jim|The Awakening|Anna Karenina
        |War and Peace|Little Women|Adventures of Huckleberry Finn
        |Pudd'nhead Wilson|The Adventures of Tom Sawyer|Frankenstein
        |Don Quixote|The Scarlet Letter|The Picture of Dorian Gray
        |The Way of All Flesh|My Ántonia|O Pioneers!|Vanity Fair""",
    "A detective story": """A Study in Scarlet|The Adventures of Sherlock Holmes
        |The Sign of the Four|The Innocence of Father Brown""",
    "A children's book": """The Secret Garden|Peter Pan
        |The Wonderful Wizard of Oz|Anne of Green Gables
        |Alice's Adventures in Wonderland|Through the Looking-Glass
        |The Jungle Book""",
    "A tale": """A Christmas Carol|Rasselas|Candide|The Legend of Sleepy Hollow""",
    "A short story": "Dubliners",
    "A fable": "Fables",
    "A play": """Man and Superman|Pygmalion|A Woman of No Importance
        |An Ideal Husband|Lady Windermere's Fan
        |The Importance of Being Earnest""",
    "An essay": """The Essays of Elia|Essays|Heretics|Orthodoxy
        |Tremendous Trifles|Civil Disobedience
        |The Idle Thoughts of an Idle Fellow|Essays: First Series
        |Essays: Second Series|Virginibus Puerisque|The Souls of Black Folk
        |Table-Talk""",
    # Not "Maxims", which would be the name of the book.
    "Sayings": "Maxims for Revolutionists|Maxims",
    "Philosophy": """The Analects|The Enchiridion|Beyond Good and Evil
        |The Tao Teh King|Meditations|The Republic""",
    "Politics": """On Liberty|A Vindication of the Rights of Woman|The Prince
        |Common Sense|The Rights of Man, part 2""",
    "A memoir": """Autobiography|Up from Slavery
        |Narrative of the Life of Frederick Douglass|Walden""",
    "A travel book": """Following the Equator|The Innocents Abroad
        |Travels with a Donkey in the Cévennes""",
    "A work of science": "On the Origin of Species",
}
KIND = {
    " ".join(work.split()): kind
    for kind, works in KINDS.items()
    for work in works.split("|")
}


def name(text):
    letters = re.sub("[^A-Z]", "", text.upper())
    return hashlib.sha256(letters.encode()).hexdigest()[:8]


def ease(text):
    """Higher for a quotation with more to go on."""
    words = re.findall(r"[a-z]+", text.lower())
    score = sum(map(len, words))
    score += sum({1: 8, 2: 3, 3: 3}.get(len(word), 0) for word in words)
    score += 5 * text.count("'")
    score += 2 * len(re.findall(r"([a-z])\1", text.lower()))
    return score


def spread(quotes):
    """The same order, moved about a little so that no author follows himself."""
    left = sorted(quotes, key=lambda quote: (-ease(quote["text"]), quote["text"]))
    ordered = []
    while left:
        last = ordered[-1]["author"] if ordered else None
        index = next((i for i, quote in enumerate(left) if quote["author"] != last), 0)
        ordered.append(left.pop(index))
    return ordered


def main():
    quotes = spread(read())
    names = {name(quote["text"]) for quote in quotes}
    if len(names) != len(quotes):
        raise SystemExit("Two quotations have the same letters.")
    lines = [
        "# Made by make/generate.py from make/quotes.txt. Do not edit by hand.",
        "# name|author|work|year or translator|quotation|kind of work",
    ]
    for quote in quotes:
        fields = [quote["author"], quote["work"], quote["when"], quote["text"]]
        fields.append(KIND[quote["work"]])
        lines.append("|".join([name(quote["text"]), *fields]))
    out = HERE.parent / "assets" / "quotes.txt"
    out.parent.mkdir(exist_ok=True)
    out.write_text("\n".join(lines) + "\n", "utf-8")
    print(f"{len(quotes)} quotations, {out.stat().st_size} bytes")


if __name__ == "__main__":
    main()
