"""Render the Seedha pitch deck to PDF and per-slide PNGs.

Run from the repository root:
    python deck/render.py

Uses the locally installed Chrome through Playwright. The deck is authored at
1280x720 (16:9) and the @page rule is 13.333in x 7.5in, so one HTML section is
one PDF page.
"""

from pathlib import Path

from playwright.sync_api import sync_playwright

ROOT = Path(__file__).resolve().parent
HTML = ROOT / "seedha-deck.html"
PDF = ROOT / "seedha-pitch.pdf"
SHOTS = ROOT / "shots"


def main() -> None:
    SHOTS.mkdir(exist_ok=True)

    with sync_playwright() as p:
        browser = p.chromium.launch(channel="chrome")
        page = browser.new_page(viewport={"width": 1280, "height": 720})
        page.goto(HTML.as_uri(), wait_until="load")
        page.evaluate("document.fonts.ready")
        page.wait_for_timeout(300)

        slides = page.locator("section.slide")
        count = slides.count()
        if count != 12:
            raise SystemExit(f"expected 12 slides, found {count}")

        for i in range(count):
            slides.nth(i).screenshot(path=str(SHOTS / f"slide-{i + 1:02d}.png"))

        page.pdf(
            path=str(PDF),
            width="13.333in",
            height="7.5in",
            margin={"top": "0", "right": "0", "bottom": "0", "left": "0"},
            print_background=True,
            prefer_css_page_size=True,
        )
        browser.close()

    print(f"wrote {PDF} ({PDF.stat().st_size / 1024:.0f} KB)")
    print(f"wrote {count} screenshots to {SHOTS}")


if __name__ == "__main__":
    main()
