"""Turn a USFM Bible (as eBible.org publishes them) into the JSON the app bundles.

    python usfm_to_json.py <folder with .usfm files> <english bible json> <out.json>

Only the verse text is kept: headings, introductions, footnotes and
cross-references are left out. The wording itself is never changed. Verses
printed together ("3-4") are stored whole under each of their numbers, so
every verse can be found and shown.
"""
import json
import pathlib
import re
import sys

BOOKS = """GEN EXO LEV NUM DEU JOS JDG RUT 1SA 2SA 1KI 2KI 1CH 2CH EZR NEH EST JOB PSA PRO ECC SNG
ISA JER LAM EZK DAN HOS JOL AMO OBA JON MIC NAM HAB ZEP HAG ZEC MAL MAT MRK LUK JHN ACT ROM 1CO 2CO
GAL EPH PHP COL 1TH 2TH 1TI 2TI TIT PHM HEB JAS 1PE 2PE 1JN 2JN 3JN JUD REV""".split()

# Lines that are not verse text: titles, headings, introductions, psalm titles.
SKIP = re.compile(r"\\(id|ide|usfm|sts|rem|h|toc\d?|toca\d|mt\d?|mte\d?|ms\d?|mr|s\d?|sr|r|d|sp|sd\d?|cl|cp|cd|i(?!t\b)\w*|qa)\b\s*")
NOTE = re.compile(r"\\(f|fe|x|ef|ex)\s.*?\\\1\*", re.S)
WORD = re.compile(r"\\\+?w\s+([^|\\]*)(?:\|[^\\]*)?\\\+?w\*")


def convert(path):
    raw = path.read_text(encoding="utf-8-sig")
    code = re.search(r"\\id\s+(\w+)", raw).group(1)
    name = {k: v.strip() for k, v in re.findall(r"\\(h|toc2|toc3)\s+(.*)", raw)}
    raw = WORD.sub(r"\1", NOTE.sub("", raw))
    chapters, verses, current = {}, None, []
    for line in raw.splitlines():
        line = line.strip()
        if m := re.match(r"\\c\s+(\d+)", line):
            verses, current = chapters.setdefault(int(m.group(1)), {}), []
            continue
        if verses is None or SKIP.match(line):
            continue
        for i, part in enumerate(re.split(r"\\v\s+(\d+[a-z]?(?:\s*[-,]\s*\d+[a-z]?)?)\s*", line)):
            if i % 2:
                n = [int(x) for x in re.findall(r"\d+", part)]
                current = list(range(n[0], n[-1] + 1))
                for v in current:
                    verses.setdefault(v, [])
            else:
                text = re.sub(r"\\\+?[a-z]+\d*\*?", " ", part)
                for v in current:
                    verses[v].append(text)

    def clean(bits):
        text = re.sub(r"\s+", " ", " ".join(bits)).strip()
        # The markers leave spaces behind: "Awurade ." and "“ Mene".
        return re.sub(r"(?<=[“‘(]) | (?=[.,;:!?”’)])", "", text)

    return code, name, {c: {v: clean(t) for v, t in vs.items()} for c, vs in chapters.items()}


def main(folder, english, out):
    books = {}
    for p in pathlib.Path(folder).glob("*.usfm"):
        code, name, chapters = convert(p)
        books[code] = (name, chapters)
    reference = json.loads(pathlib.Path(english).read_text(encoding="utf-8-sig"))
    result = []
    for code, eng in zip(BOOKS, reference, strict=True):
        name, chapters = books[code]
        rows = []
        for c, ref in enumerate(eng["chapters"], 1):
            vs = chapters.get(c, {})
            rows.append([vs.get(v, "") for v in range(1, max([len(ref), *vs]) + 1)])
            missing = [v for v in range(1, len(ref) + 1) if not vs.get(v)]
            extra = [v for v in vs if v > len(ref)]
            if missing or extra:
                print(f"  {eng['name']} {c}: empty {missing} extra {extra}")
        if len(chapters) != len(eng["chapters"]):
            print(f"  {eng['name']}: {len(chapters)} chapters, expected {len(eng['chapters'])}")
        result.append({"name": eng["name"], "local": name.get("toc2") or name["h"], "short": name.get("toc3", ""), "chapters": rows})
    text = json.dumps(result, ensure_ascii=False, separators=(",", ":"))
    for bad in ("\\", "|", "\ufffd", "\u202a"):
        if bad in text.replace('\\"', ""):
            print("  left over:", ascii(bad), text.replace('\\"', "").count(bad))
    pathlib.Path(out).write_text(text, encoding="utf-8")
    print(out, len(result), "books", sum(bool(v) for b in result for c in b["chapters"] for v in c), "verses", len(text.encode()) // 1024, "KB")


main(*sys.argv[1:])
