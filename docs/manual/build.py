"""Turn manual.html into BibleLive-User-Manual.pdf.

    python docs/manual/build.py

Needs Microsoft Edge (part of Windows) and PyMuPDF (pip install pymupdf).
Edge prints the page twice: the first time to learn which page each chapter
starts on, the second time with those numbers in the contents.
"""
import html
import pathlib
import re
import subprocess
import tempfile

import pymupdf

HERE = pathlib.Path(__file__).resolve().parent
OUT = HERE.parent.parent / "BibleLive-User-Manual.pdf"
EDGE = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe"


def print_pdf(text: str, out: pathlib.Path) -> None:
    page = HERE / "_print.html"  # beside manual.html, so its pictures are found
    page.write_text(text, encoding="utf-8")
    try:
        with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as profile:
            subprocess.run(
                [EDGE, "--headless", "--disable-gpu", f"--user-data-dir={profile}", "--no-first-run",
                 "--no-pdf-header-footer", "--generate-pdf-document-outline", "--virtual-time-budget=8000",
                 f"--print-to-pdf={out}", page.as_uri()],
                check=True, timeout=90, capture_output=True)
    finally:
        page.unlink()


source = (HERE / "manual.html").read_text(encoding="utf-8")
chapters = re.findall(r'<h1 id="(\w+)"><span>(\d+)</span>(.*?)</h1>', source)


def fill(pages: dict) -> str:
    rows = "".join(f'<li><a href="#{i}"><b>{n}</b>{t}<i>{pages.get(i, 0)}</i></a></li>' for i, n, t in chapters)
    text = source.replace("<!--TOC-->", rows)
    return re.sub(r"<!--P:(\w+)-->", lambda m: str(pages.get(m[1], 0)), text)


with tempfile.TemporaryDirectory() as tmp:
    draft = pathlib.Path(tmp) / "draft.pdf"
    print_pdf(fill({}), draft)
    with pymupdf.open(draft) as doc:
        starts = {" ".join(title.split()): page for _, title, page in doc.get_toc()}
pages = {i: next(p for t, p in starts.items() if t.endswith(html.unescape(name))) for i, _, name in chapters}
print_pdf(fill(pages), OUT)
print(OUT.name, pages)
