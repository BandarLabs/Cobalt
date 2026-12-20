import contextlib
import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock

import install


BUILDS = sorted(
    {
        line.split(",")[2]
        for line in (install.HERE / "targets.inc").read_text().splitlines()
        if line.endswith(",6)")
    }
)


class USB(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        base = Path(tmp.name).resolve()
        self.root = base / "reader"
        self.kobo = self.root / ".kobo"
        self.kobo.mkdir(parents=True)
        self.pilot = self.root / ".adds/cobalt-tab"
        self.menu = self.root / ".adds/nm"
        self.update = self.kobo / "Kobo.tgz"
        self.output = io.StringIO()
        self.capture = contextlib.redirect_stdout(self.output)
        self.capture.__enter__()
        self.addCleanup(self.capture.__exit__, None, None, None)
        data = {
            "targets.inc": (install.HERE / "targets.inc").read_bytes(),
            "tab.arm": b"test plugin",
            "kobo-doctor": b"test doctor",
        }
        for name, content in data.items():
            (base / name).write_bytes(content)
        digests = {k: hashlib.sha256(v).hexdigest() for k, v in data.items()}
        patch = mock.patch.multiple(install, HERE=base, DIGESTS=digests, QT=5)
        patch.start()
        self.addCleanup(patch.stop)
        self.device()

    def device(self, fw="4.46.23852", model="N365", product="391"):
        self.phrase = f"TEST {model} {fw}"
        (self.kobo / "version").write_text(
            f"{model}12345,x,{fw},x,y,00000000-0000-0000-0000-000000000{product}\n"
        )

    def existing(self):
        self.menu.mkdir(parents=True)
        (self.menu / "doc").write_bytes(b"marker")
        (self.root / ".adds/cobalt-launch.sh").touch()
        (self.root / ".adds/cobalt/bin").mkdir(parents=True)
        (self.root / ".adds/cobalt/bin/kobod").touch()

    def apply(self, **kw):
        install.install(self.root, apply=True, ask=lambda _: self.phrase, **kw)

    def test_preview_and_cancel(self):
        install.QT = 6
        self.device(BUILDS[-1], "N367", "393")
        install.install(self.root)
        self.assertIn("WARNING", self.output.getvalue())
        self.assertNotIn("N36712345", self.output.getvalue())
        with self.assertRaisesRegex(ValueError, "Cancelled"):
            install.install(self.root, apply=True, ask=lambda _: "yes")
        self.assertEqual(list(self.root.iterdir()), [self.kobo])
        self.assertFalse(self.update.exists())

    def test_libra_requires_exact_product_build_and_package(self):
        for fw in BUILDS:
            with self.subTest(fw=fw):
                self.device(fw, "N428", "390")
                install.QT = 6
                self.assertEqual(install.identify(self.root), ("N428", fw))
                install.QT = 5
                with self.assertRaises(ValueError):
                    install.identify(self.root)
                install.QT = 6
                self.device(fw, "N428", "393")
                with self.assertRaises(ValueError):
                    install.identify(self.root)
        self.device("6.99.0", "N428", "390")
        with self.assertRaises(ValueError):
            install.identify(self.root)

    def test_staged_path_and_contents(self):
        self.apply()
        self.assertEqual((self.pilot / "mode").read_text(), "probe\n")
        self.assertEqual((self.pilot / "kobo-doctor").read_bytes(), b"test doctor")
        with tarfile.open(self.update) as t:
            self.assertEqual(t.getnames(), ["imageformats/libcobalttab.so"])
            self.assertEqual(t.extractfile(t.getmembers()[0]).read(), b"test plugin")
        self.assertFalse(self.menu.exists())

    def test_5_and_6_with_menu(self):
        self.existing()
        install.QT = 6
        for fw in BUILDS:
            self.device(fw)
            self.assertEqual(install.plan(self.root, False, False)[2], "probe")
            for flags in ({"launch": True}, {"alongside": True}):
                with self.assertRaises(ValueError):
                    self.apply(**flags)
        self.apply()
        self.assertEqual((self.pilot / "mode").read_text(), "probe\n")
        self.assertEqual(list(self.menu.iterdir()), [self.menu / "doc"])

    def test_nickelmenu_idempotent(self):
        self.existing()
        self.phrase = "ADD MENU"
        self.apply()
        self.apply()
        self.assertEqual((self.menu / "cobalt").read_bytes(), install.ENTRY)
        self.assertFalse(self.update.exists())
        self.assertFalse(self.pilot.exists())

    def test_preserve_manual_entry(self):
        self.existing()
        (self.menu / "config").write_bytes(b"# Other entries\n" + install.ENTRY)
        self.apply()
        self.assertFalse((self.menu / "cobalt").exists())
        self.assertFalse(self.update.exists())

    def test_do_not_overwrite(self):
        self.existing()
        (self.menu / "cobalt").write_bytes(b"custom")
        with self.assertRaises(ValueError):
            self.apply()
        self.assertEqual((self.menu / "cobalt").read_bytes(), b"custom")

    def test_alongside(self):
        self.existing()
        (self.menu / "cobalt").write_bytes(install.ENTRY)
        self.apply(alongside=True, launch=True)
        self.assertEqual((self.pilot / "mode").read_text(), "launch-alongside\n")
        self.assertFalse((self.pilot / "kobo-doctor").exists())
        self.assertEqual((self.menu / "cobalt").read_bytes(), install.ENTRY)

    def test_unknown_target(self):
        for args in (
            ("4.99.0",),
            ("4.46.23852", "P365", "395"),
            ("4.46.23852", "N365", "393"),
            (BUILDS[1],),
        ):
            self.device(*args)
            with self.assertRaises(ValueError):
                self.apply()
        self.assertFalse(self.update.exists())

    def test_conflicting_update(self):
        for name in install.UPDATES:
            file = self.kobo / name
            file.write_bytes(b"stock")
            with self.assertRaises(ValueError):
                self.apply()
            self.assertEqual(file.read_bytes(), b"stock")
            file.unlink()
        self.assertFalse(self.pilot.exists())

    def test_changed_after_prompt(self):
        def change(_):
            self.device("4.45.23697")
            return "TEST N365 4.46.23852"

        with self.assertRaises(ValueError):
            install.install(self.root, apply=True, ask=change)
        self.assertFalse(self.update.exists())

    def test_racing_writer(self):
        publish = install.publish

        def collide(src, dest):
            if dest == self.update:
                dest.write_bytes(b"other update")
            publish(src, dest)

        with mock.patch.object(install, "publish", collide), self.assertRaises(OSError):
            self.apply()
        self.assertFalse(self.pilot.exists())
        self.assertEqual(self.update.read_bytes(), b"other update")

    def test_bad_digest(self):
        (install.HERE / "tab.arm").write_bytes(b"corrupt")
        with self.assertRaises(ValueError):
            self.apply()
        self.assertFalse(self.pilot.exists())

    def test_symlink(self):
        (self.root / ".adds").symlink_to(install.HERE)
        with self.assertRaises(ValueError):
            self.apply()
        self.assertFalse(self.update.exists())

    def trial(self, fw=BUILDS[0]):
        install.QT = 6
        self.device(fw)
        for name in install.PROGRAMS:
            content = name.encode()
            (install.HERE / name).write_bytes(content)
            install.DIGESTS[name] = hashlib.sha256(content).hexdigest()
        self.report = install.HERE / "report.json"
        self.report.write_text(
            json.dumps(
                {
                    "schema": "cobalt.hardware-observation",
                    "origin": "cobalt-device-probe",
                    "tab_checks": dict.fromkeys(
                        (
                            "event_fifo",
                            "session_bus",
                            "dbus_send",
                            "sickel",
                            "bootcount",
                            "reboot",
                        ),
                        True,
                    ),
                    "version": 1,
                    "observed": {
                        "touch": {"name": "fixture"},
                        "framebuffer": {"width": 1072},
                        "identity": {
                            "serial_prefix": "N365",
                            "device_code": 391,
                            "firmware_version": fw,
                            "kernel_release": "4.9.77",
                        },
                    },
                }
            )
        )

    def test_trial_is_separate_and_stages_runtime_before_plugin(self):
        self.trial()
        runtime = self.root / ".adds/cobalt/bin"
        publish = install.publish

        def observe(src, dest):
            if dest == self.update:
                for name in install.PROGRAMS:
                    self.assertEqual((runtime / name).read_bytes(), name.encode())
                self.assertEqual((self.pilot / "mode").read_text(), "trial\n")
                self.assertEqual(
                    (self.pilot / "report.json").read_bytes(), self.report.read_bytes()
                )
            publish(src, dest)

        with mock.patch.object(install, "publish", observe):
            self.apply(launch=True, report=self.report)
        with tarfile.open(self.update) as t:
            self.assertEqual(t.getnames(), ["imageformats/libcobalttab.so"])
        self.assertFalse((self.kobo / "KoboRoot.tgz").exists())
        self.assertFalse(self.menu.exists())
        self.assertFalse((self.pilot / "kobo-doctor").exists())

    def test_trial_requires_explicit_launch_and_probe(self):
        self.trial(BUILDS[-1])
        for kw in (
            {},
            {"launch": True},
            {"report": self.report},
            {"report": self.report, "launch": True, "alongside": True},
        ):
            with self.assertRaises(ValueError):
                self.apply(**kw)
        original = self.report.read_text()
        for word in (
            BUILDS[-1],
            "N365",
            "cobalt-device-probe",
            "4.9.77",
            "session_bus",
            "event_fifo",
        ):
            self.report.write_text(original.replace(word, "different"))
            with self.assertRaises(ValueError):
                self.apply(launch=True, report=self.report)
        self.assertFalse((self.root / ".adds").exists())

    def test_trial_preserves_existing_data(self):
        self.trial()
        self.existing()
        with self.assertRaisesRegex(ValueError, "Preserving"):
            self.apply(launch=True, report=self.report)
        self.assertFalse(self.update.exists())

    def test_trial_damaged_binary(self):
        self.trial()
        (install.HERE / "kobod").write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "Damaged"):
            self.apply(launch=True, report=self.report)
        self.assertFalse(self.update.exists())

    def test_trial_race_preserves_unrelated_file(self):
        self.trial(BUILDS[1])
        publish = install.publish

        def collide(src, dest):
            if dest == self.update:
                dest.write_bytes(b"stock")
            publish(src, dest)

        with mock.patch.object(install, "publish", collide), self.assertRaises(OSError):
            self.apply(launch=True, report=self.report)
        self.assertFalse(self.pilot.exists())
        self.assertFalse((self.root / ".adds/cobalt").exists())
        self.assertEqual(self.update.read_bytes(), b"stock")

    def test_missing_launcher(self):
        with self.assertRaises(ValueError):
            self.apply(launch=True)
        self.assertFalse(self.update.exists())
