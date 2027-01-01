"""Out-of-tree product for the upstream WPT runner."""

import asyncio
import base64
import io
from pathlib import Path

from PIL import Image
from wptrunner.browsers.base import NullBrowser, get_timeout_multiplier
from wptrunner.executors import base
from wptrunner.products import Product

from smalt_page import visit, PageError
import visual_evidence


def options(logger, test_type, test_environment, run_info_data, **kwargs):
    return dict(
        base.executor_kwargs(test_type, test_environment, run_info_data, **kwargs),
        binary=kwargs["binary"],
        ca=kwargs["ca_cert_path"],
    )


def product():
    return Product(
        name="smalt",
        browser_classes={None: NullBrowser},
        check_args=lambda **kw: None,
        get_browser_kwargs=lambda *args, **kw: {},
        get_executor_kwargs=options,
        env_options={"server_host": "127.0.0.1"},
        get_env_extras=lambda **kw: [],
        get_timeout_multiplier=get_timeout_multiplier,
        executor_classes={
            "reftest": References,
            "crashtest": Crash,
            "testharness": Harness,
            "test262": Harness,
        },
    )


class Page:
    supports_testdriver = True

    def __init__(self, *args, binary, ca, **kwargs):
        super().__init__(*args, **kwargs)
        self.binary = binary
        self.ca = ca
        self.scripts = Path(base.__file__).parent

    def capture(self, test, mode):
        path = self.scripts / (
            "testharness_webdriver_resume.js" if mode == "harness" else "test-wait.js"
        )
        script = path.read_text()
        if mode != "harness":
            script %= {"classname": mode}
        try:
            return asyncio.run(
                asyncio.wait_for(
                    visit(
                        self.binary,
                        self.ca,
                        self.test_url(test),
                        test.url,
                        mode,
                        script,
                    ),
                    test.timeout * self.timeout_multiplier,
                )
            )
        except asyncio.TimeoutError as e:
            raise PageError("TIMEOUT", "Page deadline expired") from e

    def do_test(self, test):
        try:
            return self.measure(test)
        except PageError as e:
            return test.make_result(e.status, str(e)), []


class Harness(Page, base.TestharnessExecutor):
    def measure(self, test):
        result = self.capture(test, "harness")
        return self.convert_result(test, [test.url, *result])


class Crash(Page, base.CrashtestExecutor):
    def measure(self, test):
        self.capture(test, "test-wait")
        return test.make_result("PASS", None), []


class References(Page, base.RefTestExecutor):
    def measure(self, test):
        result = base.RefTestImplementation(self).run_test(test)
        visual_evidence.record(test.url, result)
        return self.convert_result(test, result)

    def screenshot(self, node, viewport_size, dpi, page_ranges):
        if viewport_size not in (None, (800, 600)) or dpi not in (None, 96):
            return False, ("ERROR", "Unsupported capture geometry")
        try:
            rgb = self.capture(node, "reftest-wait")
        except PageError as e:
            return False, (e.status, str(e))
        buf = io.BytesIO()
        Image.frombytes("RGB", (800, 600), rgb).save(
            buf, format="PNG", compress_level=2
        )
        return True, base64.b64encode(buf.getvalue()).decode("ascii")
