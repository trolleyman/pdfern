#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["playwright"]
# ///
"""Tests the web version with real mouse and keyboard input, in a Chrome that nobody sees.

    scripts/build-web-app.py
    scripts/test-web.py [folder for screenshots]

Needs Google Chrome and the test PDFs.
"""
import functools, http.server, shutil, sys, tempfile, threading
from pathlib import Path
from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent.parent
FILES = ["tracemonkey.pdf", "pr6531_1.pdf"]


class Quiet(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_):
        pass


def serve(folder):
    """Serves a folder on this computer only, and returns the address."""
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Quiet, directory=folder))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/"


def main():
    if not (ROOT / "dist/web/pdfrond_bg.wasm").is_file():
        sys.exit("Build it first, with scripts/build-web-app.py")
    shots = Path(sys.argv[1]) if len(sys.argv) > 1 else None
    if shots:
        shots.mkdir(parents=True, exist_ok=True)
    failed, problems = [], []

    with tempfile.TemporaryDirectory() as folder, sync_playwright() as playwright:
        # With links to what was built, so that no test file gets into a release.
        site = Path(folder)
        for item in (ROOT / "dist/web").iterdir():
            (site / item.name).symlink_to(item)
        for name in FILES:
            shutil.copy(ROOT / "corpus/pdfjs" / name, site)
        address = serve(folder)
        browser = playwright.chromium.launch(channel="chrome", args=["--ignore-gpu-blocklist", "--use-angle=gl-egl"])
        context = browser.new_context(viewport={"width": 1300, "height": 850}, permissions=["clipboard-read", "clipboard-write"])

        def check(page, name, got, want):
            good = want(got) if callable(want) else got == want
            print("ok  " if good else "FAIL", name, "" if good else repr(got))
            if not good:
                failed.append(name)
            if shots:
                page.screenshot(path=shots / f"{name.replace(' ', '-')}.png")

        def open_page(query=""):
            page = context.new_page()
            page.on("console", lambda m: problems.append(m.text[:300]) if "panick" in m.text or "ERROR" in m.text else None)
            page.on("pageerror", lambda e: problems.append(str(e)[:300]))
            page.goto(address + query)
            # The loading screen goes once the app draws.
            page.wait_for_function("!document.getElementById('loading')", timeout=60000)
            page.wait_for_timeout(1500)
            return page

        def copied(page):
            page.keyboard.press("Control+c")
            page.wait_for_timeout(400)
            return page.evaluate("navigator.clipboard.readText()")

        def clear(page):
            page.evaluate("navigator.clipboard.writeText('')")

        page = open_page("?file=tracemonkey.pdf")
        page.mouse.dblclick(560, 182)
        check(page, "select a word", copied(page), lambda t: len(t) > 2 and " " not in t.strip())
        clear(page)
        page.mouse.move(480, 420)
        page.mouse.down()
        page.mouse.move(600, 440, steps=5)
        page.mouse.move(690, 520, steps=5)
        page.mouse.up()
        check(page, "select by dragging", copied(page), lambda t: "\n" in t and len(t) > 40)
        clear(page)
        page.keyboard.press("Escape")
        page.keyboard.press("Control+a")
        page.wait_for_timeout(1500)
        check(page, "select everything", len(copied(page)), lambda n: n > 50000)
        page.keyboard.press("Escape")
        before = page.screenshot()
        page.keyboard.press("Control+f")
        page.wait_for_timeout(300)
        page.keyboard.type("trace tree")
        page.wait_for_timeout(1500)
        page.keyboard.press("Enter")
        page.wait_for_timeout(500)
        check(page, "find", page.screenshot() != before, True)
        page.keyboard.press("Escape")
        # Steps of a mouse wheel as Chrome on Linux has them. The pages are still on their way right after them.
        page.evaluate("""() => {
            const canvas = document.querySelector("canvas");
            for (let i = 0; i < 12; i++) {
                canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: 100, wheelDeltaY: -120, clientX: 600, clientY: 400, bubbles: true, cancelable: true }));
            }
        }""")
        early = page.screenshot()
        page.wait_for_timeout(1500)
        check(page, "scroll smoothly", early != page.screenshot(), True)
        page.keyboard.press("End")
        page.wait_for_timeout(1200)
        check(page, "go to the end", page.screenshot() != before, True)
        # Headless Chrome crashes when it prints a PDF, whatever the page. So this only looks whether the app asks for it.
        page.evaluate("""() => {
            Object.defineProperty(HTMLIFrameElement.prototype, 'contentWindow', { get() { return { focus() {}, print() { window.asked = true } } } });
        }""")
        page.keyboard.press("Control+p")
        page.wait_for_timeout(1500)
        check(page, "print", page.evaluate("[!!document.getElementById('print'), !!window.asked]"), [True, True])
        page.close()

        page = open_page("?file=pr6531_1.pdf")
        locked = page.screenshot()
        page.keyboard.type("nope")
        page.keyboard.press("Enter")
        page.wait_for_timeout(500)
        refused = page.screenshot()
        check(page, "refuse a wrong password", refused != locked, True)
        page.keyboard.type("asdfasdf")
        page.keyboard.press("Enter")
        page.wait_for_timeout(1200)
        # It only has a picture.
        check(page, "unlock with the password", page.screenshot() not in (locked, refused), True)
        page.close()

        page = open_page()
        with page.expect_file_chooser(timeout=5000) as chooser:
            page.keyboard.press("Control+o")
        chooser.value.set_files(ROOT / "corpus/pdfjs/tracemonkey.pdf")
        page.wait_for_timeout(1500)
        clear(page)
        page.keyboard.press("Control+a")
        page.wait_for_timeout(1500)
        check(page, "open a chosen file", len(copied(page)), lambda n: n > 50000)
        page.close()

        page = open_page("#privacy")
        check(page, "show the privacy statement", page.screenshot() != open_page().screenshot(), True)
        browser.close()

    for problem in problems:
        print("said:", problem)
    print(f"{len(failed)} failed" if failed or problems else "all passed")
    return 1 if failed or problems else 0


if __name__ == "__main__":
    sys.exit(main())
