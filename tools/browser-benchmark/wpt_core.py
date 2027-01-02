"""Pinned upstream WPT inputs and full-file verdicts, independent of peer reports."""

import subprocess

REVISION = '378208ebc46feee452369329e2c06599f1d27ac8'


def git(root, *args):
    return subprocess.check_output(['git', '-C', root, *args], text=True).strip()


def verdict(status, passed, total):
    if not 0 <= passed <= total:
        raise ValueError('Invalid subtest counts')
    if status != 'OK':
        return status
    if not total:
        return 'EMPTY'
    return 'PASS' if passed == total else 'FAIL'
