"""The part of `kobo musicstand score` that runs inside its own Python.

The models that hear notes, and the engraver that draws a score, are
Python packages. `kobo musicstand models install` puts them in a folder of
their own, and `kobo` runs this file with that folder's Python. Everything
else, reading the notes as a score included, is done by `kobo` itself.

Each command writes its answer as JSON to the file it is given, so that
whatever the packages print on the way cannot be mistaken for it.

    helper.py transcribe solo|band AUDIO FOLDER ANSWER
    helper.py engrave MUSICXML FOLDER WIDTH HEIGHT ANSWER
"""
import json
import os
import sys


def transcribe(model, audio, folder, answer):
    tracks = []
    if model == "solo":
        from basic_pitch.inference import predict

        _, midi, events = predict(audio)
        midi.write(os.path.join(folder, "heard.mid"))
        notes = [[float(start), float(end), int(pitch), int(velocity)]
                 for start, end, pitch, velocity, *_ in events]
        tracks.append({"name": "Music", "drum": False, "notes": notes})
    else:
        import dettato

        result = dettato.transcribe(audio)
        result.save_midi(os.path.join(folder, "heard.mid"))
        for track in result.tracks:
            notes = [[float(row[0]), float(row[1]), int(row[2]), int(row[3])]
                     for row in track.notes]
            tracks.append({"name": track.name, "drum": bool(track.is_drum), "notes": notes})
    with open(answer, "w", encoding="utf-8") as out:
        json.dump({"tracks": tracks}, out)


def engrave(musicxml, folder, width, height, answer):
    import verovio

    toolkit = verovio.toolkit()
    toolkit.setOptions({
        "pageWidth": int(width),
        "pageHeight": int(height),
        "pageMarginTop": 60,
        "pageMarginBottom": 60,
        "pageMarginLeft": 50,
        "pageMarginRight": 50,
        "scale": 100,
        "adjustPageHeight": False,
        "breaks": "auto",
        "header": "auto",
        "footer": "none",
        "svgViewBox": True,
        "svgRemoveXlink": True,
        "spacingStaff": 10,
        "spacingSystem": 14,
    })
    if not toolkit.loadFile(musicxml):
        raise SystemExit("the score could not be read by the engraver")
    pages = toolkit.getPageCount()
    for page in range(1, pages + 1):
        with open(os.path.join(folder, f"page-{page:02}.svg"), "w", encoding="utf-8") as out:
            out.write(toolkit.renderToSVG(page))
    with open(answer, "w", encoding="utf-8") as out:
        json.dump({"pages": pages}, out)


def main(arguments):
    if len(arguments) == 5 and arguments[0] == "transcribe":
        transcribe(*arguments[1:])
    elif len(arguments) == 6 and arguments[0] == "engrave":
        engrave(*arguments[1:])
    else:
        raise SystemExit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
