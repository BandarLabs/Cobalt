#!/usr/bin/env python3
"""Mac CHECKS regression. Run python3 test_select_all.py CHECKS_APP BROWSE_ENGINE."""
from pathlib import Path
import sys

from check_window import example_window


def check(program, engine):
    with example_window(program, engine) as (ask, expect):
        def select():
            ask("key a 0 m")
            ask("wait 500")

        def page_selected(wanted):
            expect("js String(window.getSelection()).includes('documentation examples')", wanted)

        page_selected("false")
        select()
        page_selected("true")

        ask("click 15 285")
        ask("wait 300")
        page_selected("false")
        expect("menu Open Location…", "ok")
        ask("wait 300")
        expect("field", "example.org")
        expect("type zztarget", "ok")
        expect("field", "zztarget chosen {8, 0}")
        select()
        expect("field", "zztarget chosen {0, 8}")
        page_selected("false")

        ask("key Escape 53")
        ask("wait 300")
        select()
        page_selected("true")
        print("PASS Cmd+A selects page, address text, then page again")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    check(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
