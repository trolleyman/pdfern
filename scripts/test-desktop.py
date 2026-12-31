#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.12"
# dependencies = ["jeepney"]
# ///
"""Tests the desktop app with real mouse and keyboard input, in a private and invisible GNOME session.

    cargo build --release -p pdfrond-app
    scripts/test-desktop.py [folder for a screenshot of each test]

Needs gnome-shell, dbus-run-session, wl-copy and the test PDFs. The user's own session, settings and files are not touched.
"""
import os, re, shutil, struct, subprocess, sys, time, zlib
from desktop import Desktop, isolate

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
APP = os.path.join(os.environ.get("CARGO_TARGET_DIR", ROOT + "/target"), "release/pdfrond")
ORIGINAL = ROOT + "/corpus/pdfjs/tracemonkey.pdf"
FORM = ROOT + "/corpus/pdfjs/annotation-text-widget.pdf"
MARKED = ROOT + "/corpus/pdfjs/outlines_for_editor.pdf"
SIDE = 264  # How wide the sidebar is.
TABS = 38  # The height of the bar with the tabs, which moves the window.


def page_text(path, page, length=200):
    """The start of a page as Poppler reads it."""
    return subprocess.run(["pdftotext", "-f", str(page), "-l", str(page), path, "-"], capture_output=True, text=True).stdout[:length]


def bookmarks(path):
    """The titles of the bookmarks as Poppler reads them."""
    text = subprocess.run(["pdftohtml", "-xml", "-i", "-stdout", path], capture_output=True, text=True).stdout
    return re.findall(r"<item[^>]*>(.*?)</item>", text)


def main():
    shots = os.path.abspath(sys.argv[1]) if len(sys.argv) > 1 else None
    settings = os.environ["XDG_CONFIG_HOME"] + "/pdfrond/settings"
    # A copy, since the tests change it.
    PAPER = shutil.copy(ORIGINAL, os.environ["PDFROND_TEST_HOME"])
    original = open(PAPER, "rb").read()
    picture = os.environ["PDFROND_TEST_HOME"] + "/picture.png"
    row = b"\0" + b"\xc8\x32\x32" * 120
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    with open(picture, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 120, 80, 8, 2, 0, 0, 0))
                + chunk(b"IDAT", zlib.compress(row * 80)) + chunk(b"IEND", b""))
    d = Desktop()
    failed = []

    def check(name, got, want):
        good = want(got) if callable(want) else got == want
        print("ok  " if good else "FAIL", name, "" if good else repr(got))
        if not good:
            failed.append(name)
        if shots:
            d.shot(f"{shots}/{name.replace(' ', '-')}.png")

    def at(x, y):
        """A place in the window, from the top left below the tabs."""
        w = d.window()
        return w["x"] + x, w["y"] + TABS + y

    def select(times, a, b):
        """Presses `times` times on one point, drags to another, and copies."""
        d.move(*a)
        for _ in range(times - 1):
            d.button(True)
            d.button(False)
        d.button(True)
        for i in range(1, 9):
            d.move(a[0] + (b[0] - a[0]) * i / 8, a[1] + (b[1] - a[1]) * i / 8)
        d.button(False)
        time.sleep(0.3)
        d.key("ctrl-c")
        time.sleep(0.3)
        text = d.clipboard()
        time.sleep(0.5)  # So that the next press is not one more click of the same.
        return text

    def place():
        w = d.window()
        return w["x"], w["y"], w["w"], w["h"]

    try:
        d.start(APP, PAPER)
        time.sleep(1.5)
        # The session drops a press right after the pointer first enters the window.
        d.move(*at(600, 500))
        time.sleep(1)

        before = place()
        bar = at(700, -TABS / 2)
        d.drag(bar, (bar[0] + 30, bar[1] + 25))
        check("the title bar moves the window", place(), lambda p: p[0] > before[0] and p[1] > before[1])
        d.click(*at(700, -TABS / 2), 2)
        time.sleep(0.6)
        check("a double click maximises", d.window()["max"], bool)
        d.click(*at(700, -TABS / 2), 2)
        time.sleep(0.6)
        check("another restores", d.window()["max"], lambda m: not m)

        a, b, below = at(514, 560), at(634, 560), at(564, 590)
        check("select characters", select(1, a, b), "lable, traditional compile")
        check("select a word", select(2, a, a), "available")
        check("select words", select(2, a, b), "available, traditional compilers")
        check("select words backwards", select(2, b, a), "available, traditional compilers")
        check("select a line", select(3, a, a), "is available, traditional compilers need to emit generic code that can\n")
        check("select lines", select(3, a, below), lambda t: t.startswith("is available") and t.endswith("languages\n") and t.count("\n") == 3)

        d.key("ctrl-,")
        w = d.window()
        # In the first row of the panel, which is in the middle of the pages.
        middle = w["y"] + TABS + 44 + (w["h"] - TABS - 44) / 2
        d.click(w["x"] + w["w"] / 2 + 156, middle - 240)
        check("choose dark mode", open(settings).read() if os.path.exists(settings) else "", lambda t: "appearance=dark" in t)
        d.key("escape")

        d.key("ctrl-]")
        d.key("ctrl-z")
        d.key("ctrl-shift-z")
        d.key("ctrl-q")
        time.sleep(0.5)
        check("closing asks about changes", d.app.poll(), None)
        check("nothing is saved without asking", open(PAPER, "rb").read() == original, True)
        d.key("enter")
        check("saving then closes", d.wait(lambda: d.app.poll() is not None, 5), True)
        saved = open(PAPER, "rb").read()
        check("saving adds to the file", saved.startswith(original) and b"/Rotate 90" in saved[len(original):], True)

        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        select(1, a, b)
        d.key("ctrl-h")
        w = d.window()
        # The bar with the tools is in the middle of the space beside the sidebar.
        d.click(*at((SIDE + w["w"]) / 2 - 65, w["h"] - TABS - 35))
        d.click(*at(420, 300))
        d.type("needs a source")
        d.key("escape")
        with open(picture, "rb") as f:
            copy = subprocess.Popen(["wl-copy", "-f", "-t", "image/png"], stdin=f, env=d.env)
        time.sleep(1)
        d.key("ctrl-v")
        time.sleep(1)
        d.key("ctrl-s")
        time.sleep(1)
        copy.kill()
        marks = open(PAPER, "rb").read()[len(original):]
        check("highlight a selection", b"/Subtype /Highlight" in marks or b"/Subtype/Highlight" in marks, True)
        check("add a comment", b"needs a source" in marks, True)
        check("paste a picture", b"/Stamp" in marks and b"/Image" in marks, True)
        d.key("delete")
        d.key("ctrl-s")
        time.sleep(1)
        check("remove the picture", len(open(PAPER, "rb").read()) != len(original) + len(marks), True)
        d.stop_app()

        shutil.copy(FORM, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        # Tab goes to a field from the one before it, so only the first has to be found.
        left = (SIDE + w["w"]) / 2 - 408
        d.click(*at(left + 300, 140))
        d.key("ctrl-a")
        d.type("first")
        d.key("tab")
        d.key("ctrl-a")
        d.type("second")
        d.key("ctrl-s")
        time.sleep(1)
        filled = open(PAPER, "rb").read()[os.path.getsize(FORM):]
        check("fill in a form", b"(first)" in filled and b"(second)" in filled, True)
        d.stop_app()

        # Typed, turned, typed in again, and moved, which is one step to undo and another.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        d.key("t")
        d.click(*at(700, 450))
        d.type("turned")
        d.drag(at(726, 414), at(853, 440))
        d.type(" box")
        d.key("escape")
        d.key("ctrl-s")
        time.sleep(1)
        typed = open(PAPER, "rb").read()[len(original):]
        check("type in a turned text box", b"(turned box)" in typed and b"/FreeText" in typed, True)
        d.key("ctrl-z")
        d.key("ctrl-s")
        time.sleep(1)
        check("undo a text box in one step", "turned" in page_text(PAPER, 1, 10 ** 6), False)
        d.stop_app()

        # Cleared to type something else, with saving in between.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        d.key("t")
        d.click(*at(700, 450))
        d.type("before")
        d.key("escape")
        d.click(*at(720, 452))
        d.key("ctrl-a")
        d.key("backspace")
        d.key("ctrl-s")
        time.sleep(1)
        d.type("after")
        d.key("ctrl-s")
        time.sleep(1)
        check("saving does not end typing", "after" in page_text(PAPER, 1, 10 ** 6), True)
        d.stop_app()

        # Alt, down to Tools, and its first entry: highlight.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        select(1, a, b)
        for key in ["alt"] + ["down"] * 6 + ["enter", "enter"]:
            d.key(key)
        d.key("ctrl-s")
        time.sleep(1)
        check("highlight from the menu", b"/Highlight" in open(PAPER, "rb").read()[len(original):], True)
        d.stop_app()

        # Two clicks and a drag with the highlighter, from between two lines. Without text there, it would have drawn a stroke.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        d.click(*at((SIDE + w["w"]) / 2 - 162, w["h"] - TABS - 35))
        select(2, (a[0], a[1] + 6), (b[0], b[1] + 6))
        d.key("ctrl-s")
        time.sleep(1)
        marks = open(PAPER, "rb").read()[len(original):]
        check("highlight words from between lines", (b"/Highlight" in marks, b"/Ink" in marks), (True, False))
        d.stop_app()

        # A new stamp, which then follows the mouse until a click.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        d.click(*at((SIDE + w["w"]) / 2 + 181, w["h"] - TABS - 35))
        d.type("paid")
        d.key("enter")
        d.click(*at((SIDE + w["w"]) / 2, 165))
        d.key("ctrl-s")
        time.sleep(1)
        check("place a new stamp", b"/Stamp" in open(PAPER, "rb").read()[len(original):], True)
        # The tool stays in use.
        before = os.path.getsize(PAPER)
        d.click(*at((SIDE + w["w"]) / 2 - 100, 500))
        d.key("ctrl-s")
        time.sleep(1)
        check("and another one", b"/Stamp" in open(PAPER, "rb").read()[before:], True)
        d.stop_app()

        # New text becomes part of the page, not a text box, and can be typed in again.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        middle = (SIDE + w["w"]) / 2
        d.click(*at(middle - 204, w["h"] - TABS - 35))
        d.click(*at(middle, 461))
        d.type("new")
        d.key("escape")
        time.sleep(1)
        d.click(*at(middle + 14, 461))
        d.key("end")
        d.type("er")
        d.key("ctrl-s")
        time.sleep(1)
        check("add text to a page", ("newer" in page_text(PAPER, 1, 10 ** 6), b"/FreeText" in open(PAPER, "rb").read()[len(original):]), (True, False))
        d.stop_app()

        # A header, in which the number of the page is put with the button in the bar of the tool.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        middle = (SIDE + w["w"]) / 2
        d.click(*at(middle, 90), 2)
        time.sleep(0.5)
        d.type("Sheet ")
        d.click(*at(middle - 156, w["h"] - TABS - 116))
        d.type("!")
        d.key("backspace")
        d.key("tab")
        d.type("wrong")
        d.key("ctrl-z")
        d.type("right")
        # Saving does not end it, and Escape keeps what was typed since.
        d.key("ctrl-s")
        time.sleep(1)
        d.type("most")
        d.key("escape")
        d.key("ctrl-s")
        time.sleep(1)
        check("type a header", [("Sheet %d\n" % n in text, "rightmost" in text) for n in (1, 5) for text in [page_text(PAPER, n, 10 ** 6)]], [(True, True)] * 2)
        d.key("ctrl-z")
        d.key("ctrl-z")
        d.key("ctrl-s")
        time.sleep(1)
        check("undo a header", "Sheet" in page_text(PAPER, 1, 10 ** 6), False)
        d.stop_app()

        # A watermark, from the list behind "...", stronger with the button in the bar of the tool.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        middle = (SIDE + w["w"]) / 2
        d.click(*at(middle + 267, w["h"] - TABS - 35))
        d.click(*at(middle + 168, w["h"] - TABS - 161))
        time.sleep(0.5)
        d.type("DRAFT")
        d.click(*at(middle + 310, w["h"] - TABS - 85))
        d.key("escape")
        d.key("ctrl-s")
        time.sleep(1)
        made = open(PAPER, "rb").read()[len(original):]
        check("add a watermark", (b"/Watermark" in made, re.findall(rb"/Opacity ?([\d.]+)", made), b"(DRAFT)" in made), lambda m: m[0] and m[2] and [round(float(v), 2) for v in m[1]] == [0.3])
        d.key("ctrl-z")
        d.key("ctrl-s")
        time.sleep(1)
        check("undo a watermark", open(PAPER, "rb").read().rfind(b"/PfWatermark") < len(original) + len(made), True)
        d.stop_app()

        # A click at the top of a page while cropping, where headers are typed otherwise.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        # Alt, down to Tools, and in there to "Crop pages...".
        for key in ["alt"] + ["down"] * 6 + ["enter"] + ["down"] * 10 + ["enter"]:
            d.key(key)
        time.sleep(0.5)
        d.click(*at(600, 75))
        d.click(*at(700, 75))
        check("a click at the top while cropping", d.app.poll(), None)
        d.stop_app()

        # Two files with changes, when the app ends without a warning. Both open again.
        shutil.copy(ORIGINAL, PAPER)
        OTHER = shutil.copy(FORM, os.environ["PDFROND_TEST_HOME"] + "/other.pdf")
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        d.key("ctrl-]")
        subprocess.run([APP, OTHER], env=d.env, stdout=d.log, stderr=d.log, timeout=10)
        time.sleep(1.5)
        d.key("ctrl-]")
        time.sleep(6)
        d.app.kill()
        d.app.wait()
        time.sleep(1)
        d.start(APP)
        time.sleep(1)
        d.key("enter")
        time.sleep(2.5)
        titles = {d.window()["title"]}
        d.key("ctrl-tab")
        time.sleep(0.5)
        titles.add(d.window()["title"])
        check("both files open after a crash", sorted(name in " ".join(titles) for name in ["tracemonkey", "other"]), [True, True])
        if shots:
            d.shot(f"{shots}/after-a-crash.png")
        d.app.kill()
        d.app.wait()
        # Otherwise the next one asks about these files again.
        shutil.rmtree(os.path.dirname(settings) + "/recovery", ignore_errors=True)

        # Alt, File, and down to "Open recent", with this file and the other one beside it.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        for key in ["alt", "down", "enter"] + ["down"] * 4 + ["right", "down", "enter"]:
            d.key(key)
        time.sleep(1)
        check("open a recent file from the menu", d.window()["title"], lambda t: "other" in t)
        # Up from the top is the last entry, Quit, and before that are Print and "Show in folder".
        for key in ["alt", "down", "enter"] + ["up"] * 4 + ["enter"]:
            d.key(key)
        check("copy the path from the menu", d.clipboard(), OTHER)
        d.stop_app()

        # The title goes into the gap above the abstract.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        d.click(*at((SIDE + w["w"]) / 2 - 236, w["h"] - TABS - 35))
        middle = (SIDE + w["w"]) / 2
        d.drag(at(middle, 165), at(middle, 473))
        d.key("ctrl-s")
        time.sleep(1)
        text = page_text(PAPER, 1, 10 ** 6)
        check("move text of a page", 0 <= text.find("Andreas Gal") < text.find("Trace-based Just-in-Time"), True)
        d.stop_app()

        # A line, the middle of which is rubbed out.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        w = d.window()
        middle = (SIDE + w["w"]) / 2
        d.click(*at(middle + 10, w["h"] - TABS - 35))
        d.drag(at(middle - 150, 200), at(middle + 150, 200))
        time.sleep(2)
        d.click(*at(middle + 42, w["h"] - TABS - 35))
        d.drag(at(middle, 150), at(middle, 250))
        # Then one click with the tool for text, and typing in it.
        d.click(*at(middle - 204, w["h"] - TABS - 35))
        d.click(*a)
        d.type("QQ")
        d.key("ctrl-s")
        time.sleep(1)
        drawn = open(PAPER, "rb").read()[len(original):]
        lines = re.findall(rb"/InkList ?\[(.*?)\] ?[/>]", drawn, re.S)
        check("erase a part of a drawing", [line.count(b"[") for line in lines][-1:], [2])
        check("type in the text of a page", "QQ" in page_text(PAPER, 1, 10 ** 6), True)
        d.stop_app()

        notes = os.environ["PDFROND_TEST_HOME"] + "/notes.md"
        with open(notes, "w") as f:
            f.write("---\ntitle: The notes\n---\n# Heading\n\nSome *text*.\n")
        d.start(APP, notes)
        time.sleep(1.5)
        check("open a Markdown file", d.window()["title"], lambda t: "notes.md" in t)
        d.stop_app()

        # Two bookmarks, the second with Ctrl. While one is renamed, the key is for its title.
        shutil.copy(MARKED, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        d.click(*at(97, 66))
        d.click(*at(150, 95))
        d.remote("NotifyKeyboardKeysym", "ub", 0xFFE3, True)
        d.click(*at(150, 95 + 28))
        d.remote("NotifyKeyboardKeysym", "ub", 0xFFE3, False)
        d.key("delete")
        d.key("ctrl-s")
        time.sleep(1)
        before, after = bookmarks(MARKED), bookmarks(PAPER)
        check("delete several bookmarks", ([t for t in before if t not in after], len(before) - len(after)), (before[:2], 2))
        d.key("ctrl-z")
        time.sleep(0.5)
        d.click(*at(150, 95), 2)
        d.key("delete")
        d.type("Start")
        d.key("enter")
        d.key("ctrl-s")
        time.sleep(1)
        check("rename a bookmark", bookmarks(PAPER), ["Start"] + before[1:])
        d.stop_app()

        # The first page goes behind the second, and then away.
        shutil.copy(ORIGINAL, PAPER)
        d.start(APP, PAPER)
        time.sleep(1.5)
        d.move(*at(600, 500))
        time.sleep(1)
        d.drag(at(127, 150), at(127, 560))
        time.sleep(1)
        d.key("ctrl-s")
        time.sleep(1)
        order = [n for n in range(1, 4) if "Trace-based Just-in-Time" in page_text(PAPER, n)]
        check("drag a page to another place", order, [2])
        d.key("delete")
        time.sleep(1)
        d.key("ctrl-s")
        time.sleep(1)
        check("delete a page", ["Trace-based Just-in-Time" in page_text(PAPER, n) for n in (1, 2)], [False, False])
        d.key("ctrl-q")
        check("ctrl q closes", d.wait(lambda: d.app.poll() is not None, 5), True)
    finally:
        d.close()
    print(f"{len(failed)} failed" if failed else "all passed")
    return bool(failed)


if __name__ == "__main__":
    isolate()
    sys.exit(main())
