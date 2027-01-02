#!/usr/bin/env python3
"""Asks two observatories where things stand, for the tests to compare with.

    python3 fixtures.py

Writes ../fixtures. Nothing here shares code or numbers with the app: the
positions and the rise and set times come from the United States Naval
Observatory's Astronomical Applications API, the planets with their
brightness from the Jet Propulsion Laboratory's Horizons system.
"""

import json
import urllib.parse
import urllib.request
from pathlib import Path

HERE = Path(__file__).resolve().parent.parent
OUT = HERE / "fixtures"

# Greenwich dates and times, latitudes and longitudes, chosen to reach every
# continent, both halves of the world and most of the years offered.
CASES = [
    ("2026-12-25", "20:00", 51.5, -0.12), ("2026-12-25", "14:30", 12.97, 77.59),
    ("2026-06-21", "22:00", 40.71, -74.0), ("2026-03-20", "10:00", -33.87, 151.21),
    ("2027-08-02", "21:00", 37.98, 23.73), ("2027-01-15", "02:00", -34.6, -58.38),
    ("2027-10-10", "18:00", 30.04, 31.24), ("2028-07-22", "12:00", -36.85, 174.76),
    ("2028-02-29", "05:00", 19.43, -99.13), ("2029-04-13", "22:00", 48.85, 2.35),
    ("2030-09-01", "13:00", 35.68, 139.69), ("2030-11-25", "20:00", -33.93, 18.42),
    ("2031-05-05", "03:00", 64.15, -21.94), ("2032-12-31", "23:59", 1.35, 103.82),
    ("2024-04-08", "02:00", 32.78, -96.8), ("2020-12-21", "17:30", 41.9, 12.5),
    ("2015-06-30", "20:30", -1.29, 36.82), ("2010-01-01", "00:00", 55.75, 37.62),
    ("2005-11-07", "04:00", 21.31, -157.86), ("2000-01-01", "12:00", 61.22, -149.9),
    ("1999-08-11", "02:00", -12.05, -77.04), ("2035-09-02", "15:00", 28.61, 77.21),
    ("2040-09-08", "19:00", -26.2, 28.05), ("2049-12-31", "21:00", 69.65, 18.96),
]
# The cases also asked of Horizons.
PLANET_CASES = (0, 2, 5, 9, 15, 18, 20, 23)
PLANETS = (("Mercury", 199), ("Venus", 299), ("Mars", 499), ("Jupiter", 599), ("Saturn", 699))
# Local dates, places and hours ahead of Greenwich for rising and setting.
RISES = [
    ("2026-12-25", 12.97, 77.59, 5.5), ("2026-08-02", 51.5, -0.12, 1),
    ("2030-06-21", 40.71, -74.0, -4), ("2001-01-01", -33.87, 151.2, 11),
    ("2015-03-20", 69.65, 18.96, 1), ("2045-10-10", 35.68, 139.69, 9),
    ("1999-07-04", -54.8, -68.3, -3), ("2026-06-21", 69.65, 18.96, 2),
    ("2010-04-15", 0.0, -78.5, -5), ("2049-11-11", 30.04, 31.24, 2),
]
# The Observatory's spellings that differ from the star catalogue's.
SPELLINGS = {"rigil kent.": "rigil kentaurus", "al na'ir": "alnair", "al nair": "alnair"}
BODIES = {"Sun", "Moon", "Mercury", "Venus", "Mars", "Jupiter", "Saturn"}
MOST_STARS = 14


def ask(address):
    with urllib.request.urlopen(address, timeout=60) as answer:
        return json.load(answer)


def write(name, rows):
    text = "".join("\t".join(str(cell) for cell in row) + "\n" for row in rows)
    (OUT / name).write_text(text, encoding="utf-8")


def positions():
    lines = (HERE / "data/star-names.tsv").read_text(encoding="utf-8").splitlines()
    numbers = {line.split("\t")[1].lower(): line.split("\t")[0] for line in lines}
    rows = []
    for date, time, latitude, longitude in CASES:
        answer = ask(
            "https://aa.usno.navy.mil/api/celnav"
            f"?date={date}&time={time}&coords={latitude},{longitude}"
        )
        stars = 0
        for entry in answer["properties"]["data"]:
            name, place = entry["object"], entry["almanac_data"]
            if name not in BODIES:
                name = numbers.get(SPELLINGS.get(name.lower(), name.lower()))
                stars += name is not None
                if name is None or stars > MOST_STARS:
                    continue
            height, bearing = f"{place['hc']:.4f}", f"{place['zn']:.4f}"
            rows.append((date, time, latitude, longitude, name, height, bearing))
    write("positions.tsv", rows)


def planets():
    rows = []
    for case in PLANET_CASES:
        date, time, latitude, longitude = CASES[case]
        for name, number in PLANETS:
            asked = {
                "format": "json",
                "COMMAND": f"'{number}'",
                "EPHEM_TYPE": "OBSERVER",
                "CENTER": "'coord@399'",
                "COORD_TYPE": "GEODETIC",
                "SITE_COORD": f"'{longitude},{latitude},0'",
                "TLIST": f"'{date} {time}'",
                "QUANTITIES": "'4,9'",
                "CSV_FORMAT": "YES",
                "ANG_FORMAT": "DEG",
            }
            answer = ask(
                "https://ssd.jpl.nasa.gov/api/horizons.api?" + urllib.parse.urlencode(asked)
            )["result"]
            cells = answer.split("$$SOE")[1].split("$$EOE")[0].strip().split(",")
            bearing, height, bright = (float(cell) for cell in cells[3:6])
            rows.append(
                (date, time, latitude, longitude, name,
                 f"{height:.4f}", f"{bearing:.4f}", f"{bright:.2f}")
            )
    write("planets.tsv", rows)


def rises():
    rows = []
    for date, latitude, longitude, ahead in RISES:
        day = ask(
            "https://aa.usno.navy.mil/api/rstt/oneday"
            f"?date={date}&coords={latitude},{longitude}&tz={ahead}"
        )["properties"]["data"]
        for name in ("Sun", "Moon"):
            told = {entry["phen"]: entry["time"] for entry in day[name.lower() + "data"]}
            rows.append(
                (date, latitude, longitude, int(ahead * 60), name,
                 told.get("Rise", "-"), told.get("Set", "-"), day["fracillum"].strip("%"))
            )
    write("rises.tsv", rows)


OUT.mkdir(exist_ok=True)
positions()
planets()
rises()
