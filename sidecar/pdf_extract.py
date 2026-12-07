"""Trích bố cục PDF bằng pdfplumber — mã của bản Python cũ (translator.py), chỉ giữ phần đọc PDF.

Giai đoạn 2 sẽ chuyển phần này sang Rust (pdfium-render)."""
import io
import json
import re
from collections import Counter
from statistics import median

import pdfplumber

MARKER = re.compile(r"^(?P<marker>[•●▪–-]|\d+[.)])\s+")
ANCHOR = re.compile(r"https?://[^\s<>]+|\{\{?[\w.-]+\}?\}|\b[A-Z]{1,8}-\d+[\w-]*\b|(?<!\w)[−-]?\d+(?:[.,:/]\d+)*(?!\w)")
NUMBER_OR_CODE = re.compile(
    r"(?:[+−-]?\d+(?:[.,:/]\d+)*(?:\s*(?:%|‰|°[CF]?|℃|℉|mm|cm|km|m|mg|kg|g|mL|ml|L|"
    r"Hz|kHz|MHz|GHz|W|kW|V|mV|A|mA|Pa|kPa|MPa|bar|s|ms|min|h|USD|EUR|VND))?"
    r"|\d{4}-\d{2}-\d{2}|[A-Z]{1,8}-\d+[\w-]*)"
)
IMAGE_REVIEW = "Hình ảnh — giữ nguyên khi xuất."
def split_text(text, limit=1050):
    """Prefer sentence boundaries, then word boundaries for long sentences."""
    chunks, current = [], ""
    for sentence in re.split(r"(?<=[.!?…])\s+", text.strip()):
        parts = [sentence] if len(sentence) <= limit else re.findall(r"\S+", sentence)
        for part in parts:
            for offset in range(0, len(part), limit):
                piece = part[offset:offset + limit]
                if current and len(current) + len(piece) + 1 > limit:
                    chunks.append(current)
                    current = ""
                current = f"{current} {piece}".strip()
    return chunks + ([current] if current else [])


def inside(word, box):
    x, y = (word["x0"] + word["x1"]) / 2, (word["top"] + word["bottom"]) / 2
    return box[0] <= x <= box[2] and box[1] <= y <= box[3]


def projection_gutter(rows, width):
    """Dò khe giữa hai cột khi dòng hai bên không thẳng hàng: một đường dọc mà gần như không từ nào cắt qua,
    hai bên đều có ít nhất 3 dòng chữ. Dòng cắt qua (tiêu đề, đoạn rộng cả trang) được phép nhưng phải ít."""
    best = None
    for i in range(35, 66):
        x = width * i / 100
        crossing = left = right = 0
        widths_left, widths_right = [], []
        for row in rows:
            if any(w["x0"] < x - 4 and w["x1"] > x + 4 for w in row):
                crossing += 1
                continue
            a = [w for w in row if w["x1"] <= x - 4]
            b = [w for w in row if w["x0"] >= x + 4]
            if a:
                left += 1
                widths_left.append(a[-1]["x1"] - a[0]["x0"])
            if b:
                right += 1
                widths_right.append(b[-1]["x1"] - b[0]["x0"])
        # Cột chữ thật: dòng đủ dài ở cả hai bên (biểu mẫu "nhãn: giá trị" có nhãn ngắn thì không tính).
        prose = left >= 3 and right >= 3 and median(widths_left) >= width * 0.25 and median(widths_right) >= width * 0.25
        if prose and crossing <= max(2, len(rows) // 4):
            # Mép trái của cột phải phải thẳng hàng: chọn đường khe ngay trước mép đó, không cắt giữa dòng chữ.
            starts = sorted(min(w["x0"] for w in row if w["x0"] >= x + 4) for row in rows if any(w["x0"] >= x + 4 for w in row))
            aligned = sum(1 for v in starts if v - starts[0] <= 3)
            if aligned < 3:
                continue
            score = (-crossing, aligned, min(left, right), -abs(x - width / 2))
            if best is None or score > best[0]:
                best = (score, x)
    return None if best is None else best[1]


def ordered_lines(words, width):
    rows = []
    for word in sorted(words, key=lambda w: (w["top"], w["x0"])):
        if not rows or word["top"] - rows[-1][0]["top"] > 3:
            rows.append([])
        rows[-1].append(word)
    for row in rows:
        row.sort(key=lambda w: w["x0"])

    def gutter_rows(x):
        matches = []
        for row in rows:
            for index, (a, b) in enumerate(zip(row, row[1:]), 1):
                if a["x1"] < x - 8 and b["x0"] > x + 8:
                    matches.append((row[:index], row[index:]))
                    break
        return matches

    projected = projection_gutter(rows, width)
    if projected is not None:
        gutter, matches = projected, gutter_rows(projected)
        return split_columns(rows, gutter)
    candidates = [(width * i / 100, gutter_rows(width * i / 100)) for i in range(37, 65, 3)]
    gutter, matches = max(candidates, key=lambda item: (len(item[1]), -abs(item[0] - width / 2)))
    short_columns = False
    if len(matches) == 2:
        # Short forms can also have a center gap. Require aligned prose on both sides.
        (first_left, first_right), (next_left, next_right) = matches
        short_columns = (
            all(len(side) >= 3 for side in (first_left, first_right, next_left, next_right))
            and abs(first_left[0]["x0"] - next_left[0]["x0"]) <= 16
            and abs(first_right[0]["x0"] - next_right[0]["x0"]) <= 16
            and all(right[0]["x0"] - left[-1]["x1"] >= width * 0.08 for left, right in matches)
        )
    if len(matches) < 3 and not short_columns:
        return [(0, row) for row in rows]
    return split_columns(rows, gutter)


def split_columns(rows, gutter):
    output, left, right = [], [], []
    side = lambda row, first: [w for w in row if ((w["x0"] + w["x1"]) / 2 < gutter) == first]
    tops_left = [row[0]["top"] for row in rows if side(row, True)]
    tops_right = [row[0]["top"] for row in rows if side(row, False)]
    for row in rows:
        a = side(row, True)
        b = side(row, False)
        crossing = any(w["x0"] < gutter - 4 and w["x1"] > gutter + 4 for w in row)
        height = max(w["bottom"] - w["top"] for w in row)
        # Dòng một bên nằm hẳn phía trên lúc cột kia bắt đầu (tên bài, tiêu đề trang) đọc trước cả hai cột.
        above = (not a and tops_left and row[0]["top"] < tops_left[0] - 2 * height) or (
            not b and tops_right and row[0]["top"] < tops_right[0] - 2 * height)
        if crossing or above or (a and b and b[0]["x0"] - a[-1]["x1"] < 14):
            output.extend(left + right + [(0, row)])
            left, right = [], []
        else:
            if a:
                left.append((1, a))
            if b:
                right.append((2, b))
    return output + left + right


BOLD = re.compile(r"bold|black|heavy|semibold|demi", re.I)
ITALIC = re.compile(r"italic|oblique", re.I)
MONO = re.compile(r"courier|mono|consol|menlo|typewriter|lucidaconsole|code", re.I)
SANS = re.compile(
    r"sans|arial|helvet|gill|futura|verdana|tahoma|calibri|segoe|frutiger|myriad|univers|\bdin|roboto|lato|"
    r"avenir|franklin|trebuchet|gothic|optima|grotesk|grotesque|fira|inter-|interstate|corbel|candara", re.I)
SERIF = re.compile(
    r"serif|times|roman|garamond|georgia|minion|palatino|book|caslon|baskerv|bodoni|cambria|goudy|janson|sabon|"
    r"bembo|didot|charter|century|plantin|utopia|berling|perpetua|cochin|hoefler|crimson|caladea|gelasio|cardo|"
    r"literata|lora|merriweather|constantia|sylfaen|stone|meridien|electra|scala|dante|mrs eaves|warnock", re.I)
SENTENCE_END = re.compile(r"[.!?…:;][\"'”’)\]]*$")
HYPHENATED = re.compile(r"[A-Za-zÀ-ỹ]-$")
# Thông số chụp trong chú thích ảnh (sách nhiếp ảnh): ISO 200, f/11, 1/400 sec., 24–120mm, tripod.
SETTINGS = re.compile(r"\bISO\s?\d+|\b\d+\s?ISO\b|\bf\s?/\s?\d+(?:\.\d+)?|\b\d+(?:/\d+)?\s?(?:sec\.?|seconds?)\b|\b\d+(?:\s?[–-]\s?\d+)?\s?mm\b|\btripod\b", re.I)
LINK = re.compile(r"(?:https?://|www\.)\S+|[\w.+-]+@[\w-]+(?:\.[\w-]+)+|[\w-]+(?:\.[\w-]+)*\.(?:com|org|net|edu|gov|io|vn)(?:/\S*)?", re.I)


def font_name(word):
    """Bỏ tiền tố tập con (ABCDEF+) của tên phông."""
    return word.get("fontname", "").split("+", 1)[-1]


def word_style(word):
    name = font_name(word)
    return ("b" if BOLD.search(name) else "") + ("i" if ITALIC.search(name) else "")


def font_class(words):
    """Kiểu chữ chiếm đa số (tính theo số ký tự): mono, sans, serif, hoặc "" nếu không nhận ra."""
    votes = Counter()
    for word in words:
        name = font_name(word)
        kind = "mono" if MONO.search(name) else "sans" if SANS.search(name) else "serif" if SERIF.search(name) else ""
        votes[kind] += len(word["text"])
    if not votes:
        return ""
    kind, count = votes.most_common(1)[0]
    return kind if count * 2 > sum(votes.values()) else ""


def alignment(lines):
    """Căn lề của khối từ mép các dòng: justify, center, right, hoặc "" (trái/không rõ)."""
    if len(lines) < 2:
        return ""
    lefts = [line[0] for line in lines]
    rights = [line[1] for line in lines]
    widest = max(rights) - min(lefts)
    full = [r for r in rights[:-1]]
    if len(lines) >= 3 and max(full) - min(full) <= 2.5 and max(lefts[1:]) - min(lefts[1:]) <= 2.5 and widest > 120:
        return "justify"
    centers = [(a + b) / 2 for a, b in lines]
    if max(centers) - min(centers) <= 3 and max(lefts) - min(lefts) > 6:
        return "center"
    if max(rights) - min(rights) <= 2.5 and max(lefts) - min(lefts) > 6:
        return "right"
    return ""


def is_link(text):
    return bool(LINK.fullmatch(text.strip()))


def finish(block):
    block["font"] = font_class(block["all_words"])
    block["align"] = "" if block["kind"] == "heading" else alignment(block["lines"])
    block["fontsize"] = block.pop("size", None)
    for key in ("column", "x", "text_x", "lines", "all_words"):
        block.pop(key, None)
    if block["kind"] in {"paragraph", "heading", "caption"} and (is_link(block["source"]) or NUMBER_OR_CODE.fullmatch(block["source"])):
        block["fixed"] = True
    return block


def join_line(previous, text, row_words):
    """Nối một dòng vào khối; ghép lại từ bị ngắt bằng gạch nối cuối dòng (en- chanted → enchanted)."""
    words = previous["words"]
    if HYPHENATED.search(previous["source"]) and text[:1].islower():
        previous["source"] = previous["source"][:-1] + text
        if words is not None and row_words:
            last, first = words[-1], row_words[0]
            merged = dict(last, text=last["text"][:-1] + first["text"], glue=last.get("glue", False),
                          extra={"x0": first["x0"], "top": first["top"], "x1": first["x1"], "bottom": first["bottom"]})
            words[-1] = merged
            row_words = row_words[1:]
        elif words is not None:
            previous["words"] = None
    else:
        previous["source"] += " " + text
    if previous["words"] is not None and row_words is not None:
        previous["words"].extend(row_words)
    else:
        previous["words"] = None


def glue_row(row):
    """Đánh dấu từ dính liền từ trước (khác phông nên pdfplumber tách ra, ví dụ chữ nghiêng + dấu ngoặc)."""
    for a, b in zip(row, row[1:]):
        b["glue"] = b["x0"] - a["x1"] < min(a["size"], b["size"]) * 0.08
    if row:
        row[0]["glue"] = False
    return "".join(("" if w["glue"] else " ") + w["text"] for w in row).lstrip()


def text_blocks(words, width, body_size, kind_override=None):
    previous = None
    for column, row in ordered_lines(words, width):
        text = glue_row(row)
        top = min(word["top"] for word in row)
        bottom = max(word["bottom"] for word in row)
        size = median(word["size"] for word in row)
        x = min(word["x0"] for word in row)
        x1 = max(word["x1"] for word in row)
        marker = MARKER.match(text)
        row_words = list(row)
        bold_line = all(BOLD.search(font_name(w)) for w in row)
        big = size >= body_size + 2
        mono = font_class(row) == "mono"
        if previous and not marker and kind_override is None:
            same_place = previous["column"] == column and 0 <= top - previous["bottom"] <= size * 0.7
            lines = previous["lines"]
            indent = x - previous["x"]
            # Đoạn thụt dòng đầu: dòng 2 lùi về lề trái so với dòng 1 → vẫn cùng đoạn.
            first_line_indent = len(lines) == 1 and previous["kind"] == "paragraph" and -size * 3.5 <= indent <= -4
            # Dòng thụt vào so với lề của khối đã có ≥ 2 dòng → đoạn mới (kiểu sách thụt dòng đầu).
            new_indent = len(lines) >= 2 and previous["kind"] == "paragraph" and 4 <= indent <= size * 3.5
            aligned = not new_indent and (abs(indent) < 15 or abs(x - previous["text_x"]) < 6 or first_line_indent)
            ended = SENTENCE_END.search(previous["source"]) is not None
            # Dòng trước ngắn hẳn và đã hết câu → đoạn mới (chỉ xét khi khối đã có ≥ 2 dòng để so độ rộng).
            short = len(lines) >= 2 and ended and lines[-1][1] < max(r for _, r in lines) - 0.2 * (max(r for _, r in lines) - min(l for l, _ in lines))
            same_font = (font_class(previous["all_words"]) == "mono") == mono
            if previous["kind"] == "heading":
                joins = same_place and aligned and (big or bold_line) and not ended and abs(size - previous["size"]) < 0.5
            else:
                continues = not ended or text[:1].islower()
                joins = (same_place and aligned and same_font and not short and not big
                         and previous["kind"] in {"paragraph", "bullet", "numbered", "caption"}
                         and (not bold_line or continues))
            if joins:
                if first_line_indent:
                    previous["x"] = x  # lề trái thật của đoạn là từ dòng 2
                join_line(previous, text, row_words)
                previous["bottom"] = bottom
                previous["lines"].append((x, x1))
                previous["all_words"].extend(row)
                continue
        if marker:
            kind = "numbered" if marker["marker"][0].isdigit() else "bullet"
            text = text[marker.end():]
            # Ký hiệu đầu dòng là một từ riêng; nếu dính liền chữ thì bỏ tọa độ từng từ.
            row_words = row_words[1:] if row_words and row_words[0]["text"] == marker["marker"] and len(row) > 1 and not row[1]["glue"] else None
            if row_words:
                row_words[0] = dict(row_words[0], glue=False)
        elif kind_override:
            kind = kind_override
        elif big or (len(text) < 90 and bold_line and not text[:1].islower()):
            kind = "heading"
        else:
            kind = "paragraph"
        text_x = row_words[0]["x0"] if row_words else x
        if previous:
            yield finish(previous)
        previous = {"kind": kind, "source": text, "column": column, "bottom": bottom, "x": x, "text_x": text_x, "top": top,
                    "words": row_words, "lines": [(x, x1)], "all_words": list(row), "size": size}
        if marker:
            previous["marker"] = marker["marker"]
    if previous:
        yield finish(previous)


def image_regions(page, words):
    """Recognize raster regions that need review without claiming to detect their text."""
    flagged = set()
    for image in page.images:
        box = (max(image["x0"], page.bbox[0]), max(image["top"], page.bbox[1]),
               min(image["x1"], page.bbox[2]), min(image["bottom"], page.bbox[3]))
        width, height = box[2] - box[0], box[3] - box[1]
        area = width * height
        if width < 100 or height < 12 or area < 1460 or image.get("imagemask"):
            continue
        covered = sum((word["x1"] - word["x0"]) * (word["bottom"] - word["top"])
                      for word in words if inside(word, box))
        if covered < min(area * 0.015, 4000):
            flagged.add(box)
    return sorted(flagged, key=lambda box: (box[1], box[0]))


def cell_box(table, row, col):
    try:
        return table.rows[row].cells[col]
    except (IndexError, AttributeError):
        return None


def layout_page(page):
    clean = page.dedupe_chars()
    words = clean.extract_words(extra_attrs=["size", "fontname"])
    if not words:
        yield {"kind": "unreadable", "source": "", "fixed": True, "bbox": tuple(page.bbox)}
        return

    size = median(word["size"] for word in words)
    tables = []
    for table in sorted(clean.find_tables(), key=lambda t: (t.bbox[1], t.bbox[0])):
        rows = table.extract()
        if len(rows) >= 2 and len(rows[0]) >= 2:
            tables.append((table, rows))
    prose = [w for w in words if not any(inside(w, table.bbox) for table, _ in tables)]
    images = image_regions(clean, words)
    # Chữ nằm trên hình (nhãn, chú thích) đi theo hình, không thành đoạn riêng giữa văn bản.
    labels = {box: [w for w in prose if inside(w, box)] for box in images}
    remaining = [w for w in prose if not any(inside(w, box) for box in images)]
    events = [(table.bbox[1], index, rows, table) for index, (table, rows) in enumerate(tables, 1)]
    events.extend((box[1], 0, None, box) for box in images)
    image_bottom = None

    def captioned(blocks):
        """Chữ nhỏ hơn thân bài nằm ngay dưới ảnh là chú thích ảnh."""
        nonlocal image_bottom
        for block in blocks:
            small = block.get("fontsize") and block["fontsize"] <= size - 1
            near = image_bottom is not None and 0 <= block.get("top", 0) - image_bottom <= 4 * (block.get("fontsize") or size)
            # Chú thích thông số chụp (sách nhiếp ảnh): ngắn và dày đặc thông số, nằm ở đâu trên trang cũng được.
            words = len(block["source"].split())
            hits = len(SETTINGS.findall(block["source"]))
            settings = hits >= 2 and words <= 60 and hits / max(words, 1) >= 0.15
            if ((small and near) or settings) and block["kind"] in {"paragraph", "heading"}:
                block["kind"] = "caption"
                block["context"] = "Thông số chụp" if settings else "Chú thích ảnh"
                image_bottom = block.get("bottom", image_bottom)
            else:
                image_bottom = None
            yield block

    for top, index, rows, source in sorted(events, key=lambda event: event[:2]):
        before = [w for w in remaining if w["top"] < top]
        remaining = [w for w in remaining if w["top"] >= top]
        yield from captioned(text_blocks(before, page.width, size))
        if rows is None:
            yield {"kind": "unreadable", "source": IMAGE_REVIEW, "fixed": True, "bbox": source}
            if labels[source]:
                caption = [w for w in labels[source]]
                parts = list(text_blocks(caption, page.width, size, kind_override="caption"))
                if parts:
                    merged = parts[0]
                    for part in parts[1:]:
                        merged["source"] += " " + part["source"]
                        merged["words"] = merged["words"] + part["words"] if merged["words"] is not None and part["words"] is not None else None
                    merged["context"] = "Chữ trên hình"
                    yield merged
            image_bottom = source[3]
            continue
        image_bottom = None
        for row_number, row in enumerate(rows):
            for col, cell in enumerate(row):
                value = (cell or "").strip()
                yield {
                    "kind": "cell", "source": value, "table": index, "row": row_number, "col": col,
                    "column_name": (rows[0][col] or "").strip() if row_number else "",
                    "fixed": not value or bool(row_number and NUMBER_OR_CODE.fullmatch(value)),
                    "bbox": cell_box(source, row_number, col),
                }
    yield from captioned(text_blocks(remaining, page.width, size))


def extract_pdf(data):
    blocks = []
    with pdfplumber.open(io.BytesIO(data)) as document:
        page_count = len(document.pages)
        for page_number, page in enumerate(document.pages, 1):
            heading = ""
            for record in layout_page(page):
                if record["kind"] == "heading":
                    heading = record["source"]
                texts = split_text(record["source"]) if record["kind"] == "paragraph" else [record["source"]]
                for value in texts:
                    blocks.append({
                        "id": len(blocks) + 1, "page": page_number, "kind": record["kind"], "source": value,
                        "fixed": record.get("fixed", False), "table": record.get("table"), "row": record.get("row"),
                        "col": record.get("col"), "marker": record.get("marker"), "context": record.get("column_name") or heading,
                    })
    return blocks, page_count
