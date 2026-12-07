"""Dựng PDF bản dịch giữ nguyên bố cục trang gốc (PyMuPDF).

Cách dùng:
  python -X utf8 layout_pdf.py <gốc.pdf> <ra.pdf> <thư-mục-phông>
Đầu vào (stdin, JSON):
  {"mode": "replace" | "bilingual", "minScale": 0.8,
   "blocks": [{"id", "page", "bbox": [x0, y0, x1, y1] (hệ tọa độ PDF, gốc dưới-trái),
               "runs": [[chữ, đậm, nghiêng], ...] (rỗng: chỉ xóa chữ gốc, không viết gì),
               "font": "serif" | "sans" | "mono" | "", "align": "justify" | "center" | "right" | "",
               "bold", "italic"}]}
  Ký hiệu đầu dòng (•, 1.) nằm ngoài khung khối nên được giữ nguyên từ trang gốc.
Đầu ra (stdout, JSON):
  {"pages": số trang, "placed": số khối đã viết, "shrunk": số khối phải co chữ,
   "overflow": [{"id", "page", "scale"}]  (khối không vừa khung dù đã co tới minScale)}

Chữ gốc trong khung khối bị xóa thật khỏi trang (redaction), giữ nguyên ảnh và nét vẽ;
bản dịch được viết vào đúng khung đó bằng phông nhúng có đủ dấu tiếng Việt.
"""
import html
import json
import os
import sys
from collections import Counter
from statistics import median

try:
    import pymupdf
except ImportError:
    sys.stderr.write("BANDICH_ERROR: Xuất PDF giữ bố cục cần thư viện PyMuPDF. Cài vào cùng Python của app: "
                     "pip install pymupdf (Cài đặt → Python cho biết app đang dùng Python nào).\n")
    sys.exit(3)

FACES = {"serif": "BDSerif", "sans": "BDSans", "mono": "BDSans", "": "BDSerif"}


def font_css(folder):
    rules = []
    for family, prefix in (("BDSerif", "serif"), ("BDSans", "sans")):
        for suffix, weight, style in (("regular", "normal", "normal"), ("bold", "bold", "normal"),
                                      ("italic", "normal", "italic"), ("bolditalic", "bold", "italic")):
            rules.append(f"@font-face {{font-family: {family}; src: url({prefix}-{suffix}.ttf);"
                         f" font-weight: {weight}; font-style: {style};}}")
    return "\n".join(rules)


def to_page(page, bbox):
    """Hộp hệ tọa độ PDF (gốc dưới-trái) → hệ tọa độ PyMuPDF (gốc trên-trái)."""
    rect = pymupdf.Rect(bbox) * page.transformation_matrix
    rect.normalize()
    return rect


def sample_style(page, rect):
    """Cỡ chữ, màu, khoảng cách dòng của chữ gốc trong khung (đọc trước khi xóa)."""
    sizes, colors, lines = [], Counter(), []
    for block in page.get_text("dict", clip=rect)["blocks"]:
        for line in block.get("lines", []):
            spans = [s for s in line["spans"] if s["text"].strip()]
            if not spans:
                continue
            lines.append(pymupdf.Rect(line["bbox"]))
            for span in spans:
                weight = len(span["text"].strip())
                sizes.extend([span["size"]] * weight)
                colors[span["color"]] += weight
    size = median(sizes) if sizes else None
    color = colors.most_common(1)[0][0] if colors else 0
    # Khoảng cách giữa các dòng (từ đáy dòng này tới đáy dòng sau) / cỡ chữ.
    leading = None
    indent = 0.0
    if size and len(lines) >= 2:
        lines.sort(key=lambda r: r.y1)
        # Thụt đầu dòng: dòng đầu bắt đầu lùi vào so với các dòng sau.
        rest = min(r.x0 for r in lines[1:])
        if size * 0.8 < lines[0].x0 - rest < size * 6:
            indent = lines[0].x0 - rest
        steps = [b.y1 - a.y1 for a, b in zip(lines, lines[1:]) if b.y1 - a.y1 > size * 0.6]
        if steps:
            leading = min(max(median(steps) / size, 1.05), 1.8)
    return size, color, leading, indent


def runs_html(runs):
    parts = []
    for text, bold, italic in runs:
        chunk = html.escape(text).replace("\n", "<br>")
        if italic:
            chunk = f"<i>{chunk}</i>"
        if bold:
            chunk = f"<b>{chunk}</b>"
        parts.append(chunk)
    return "".join(parts)


def container(rect, obstacles):
    """Ảnh/khối chứa trọn khung (chữ nằm trên ảnh): khung mới không được vượt ra ngoài nó."""
    holders = [o for o in obstacles if o.contains(rect) and o != rect]
    return min(holders, key=lambda o: o.width * o.height) if holders else None


def grow(page, rect, obstacles, content, align, wide):
    """Nới khung để bản dịch dài hơn vẫn đủ chỗ mà không đè lên khối hay ảnh khác.
    `wide`: khung một dòng (tiêu đề, chú thích) được kéo ngang tới mép vùng chữ; khung nhiều dòng giữ bề rộng cột."""
    holder = container(rect, obstacles)
    others = [o for o in obstacles if o != rect and o != holder and not o.contains(rect)]
    if holder is not None:
        inset = max(rect.x0 - holder.x0, 4)
        left, right, bottom = holder.x0 + inset, holder.x1 - inset, holder.y1 - max(holder.y1 - rect.y1, 4)
        bottom = max(bottom, holder.y1 - 4)
    else:
        left, right, bottom = content.x0, content.x1, page.rect.y1 - 18
    x0, x1 = rect.x0, rect.x1
    if wide:
        band = [o for o in others if o.y0 < rect.y1 - 1 and o.y1 > rect.y0 + 1]
        limit_right = min([right] + [o.x0 - 4 for o in band if o.x0 >= rect.x1 - 1])
        limit_left = max([left] + [o.x1 + 4 for o in band if o.x1 <= rect.x0 + 1])
        if align == "center":
            reach = max(min(limit_right - rect.x1, rect.x0 - limit_left), 0)
            x0, x1 = rect.x0 - reach, rect.x1 + reach
        elif align == "right":
            x0 = min(rect.x0, limit_left)
        else:
            x1 = max(rect.x1, limit_right)
    for other in others:
        if other.y0 >= rect.y1 - 1 and other.x0 < x1 - 2 and other.x1 > x0 + 2:
            bottom = min(bottom, other.y0 - 2)
    return pymupdf.Rect(x0, rect.y0, x1, max(bottom, rect.y1))


def render(source, target, fonts, spec):
    mode = spec.get("mode", "replace")
    min_scale = float(spec.get("minScale", 0.8))
    doc = pymupdf.open(source)
    archive = pymupdf.Archive(fonts)
    faces = font_css(fonts)
    by_page = {}
    for block in spec["blocks"]:
        by_page.setdefault(int(block["page"]), []).append(block)

    placed = shrunk = 0
    overflow = []
    touched = set()
    for number, blocks in sorted(by_page.items()):
        if not 1 <= number <= doc.page_count:
            continue
        page = doc[number - 1]
        touched.add(number - 1)
        jobs = []
        for block in blocks:
            rect = to_page(page, block["bbox"])
            if rect.is_empty:
                continue
            size, color, leading, indent = sample_style(page, rect)
            jobs.append((block, rect, size, color, leading, indent))
            # Thu khung xóa theo chiều dọc: hộp ký tự của PyMuPDF cao hơn hộp chữ của bộ đọc,
            # xóa đúng khung sẽ ăn cả dòng sát trên/dưới thuộc khối khác.
            inset = min(1.5, rect.height * 0.2)
            page.add_redact_annot(rect + (-0.5, inset, 0.5, -inset), fill=False)
        page.apply_redactions(images=pymupdf.PDF_REDACT_IMAGE_NONE,
                              graphics=getattr(pymupdf, "PDF_REDACT_LINE_ART_NONE", 0),
                              text=getattr(pymupdf, "PDF_REDACT_TEXT_REMOVE", 0))

        # Khung của các khối khác và ảnh trên trang: không kéo dài khung đè lên chúng.
        obstacles = [job[1] for job in jobs]
        for info in page.get_image_info():
            obstacles.append(pymupdf.Rect(info["bbox"]) & page.rect)
        for kept in page.get_text("blocks"):
            obstacles.append(pymupdf.Rect(kept[:4]))
        content = pymupdf.Rect(min(r.x0 for r in obstacles), 0, max(r.x1 for r in obstacles), 0) if obstacles else page.rect

        for block, rect, size, color, leading, indent in jobs:
            runs = block.get("runs") or []
            if not any(text.strip() for text, _, _ in runs):
                continue
            size = size or max(min(rect.height, 11.0), 6.0)
            red, green, blue = (color >> 16) & 255, (color >> 8) & 255, color & 255
            family = FACES.get(block.get("font") or "", "BDSerif")
            align = {"justify": "justify", "center": "center", "right": "right"}.get(block.get("align") or "", "left")
            body = runs_html(runs)
            if block.get("bold"):
                body = f"<b>{body}</b>"
            if block.get("italic"):
                body = f"<i>{body}</i>"
            # MuPDF không cho `*` ghi đè lề mặc định của body/p: phải ghi rõ từng thẻ.
            css = (f"{faces}\nbody, p {{margin: 0; padding: 0; font-family: {family}; font-size: {size:.2f}pt;"
                   f" color: rgb({red},{green},{blue}); line-height: {leading or 1.2:.2f}; text-align: {align};"
                   f" text-indent: {indent:.1f}pt;}}")
            text = f"<p>{body}</p>"
            # Thứ tự ưu tiên: giữ cỡ chữ trong khung gốc → giữ cỡ chữ trong khung nới → co chữ (≥ minScale) → co tùy ý.
            bigger = None
            spare, scale = page.insert_htmlbox(rect, text, css=css, archive=archive, scale_low=1)
            if spare < 0:
                bigger = grow(page, rect, obstacles, content, align, rect.height < size * 2.2)
                spare, scale = page.insert_htmlbox(bigger, text, css=css, archive=archive, scale_low=1)
            if spare < 0:
                spare, scale = page.insert_htmlbox(rect, text, css=css, archive=archive, scale_low=min_scale)
            if spare < 0:
                spare, scale = page.insert_htmlbox(bigger, text, css=css, archive=archive, scale_low=min_scale)
                if spare < 0:
                    spare, scale = page.insert_htmlbox(bigger, text, css=css, archive=archive, scale_low=0)
                    overflow.append({"id": block["id"], "page": number, "scale": round(scale, 2)})
            placed += 1
            if scale < 0.995:
                shrunk += 1

    doc.subset_fonts()
    if mode == "bilingual":
        original = pymupdf.open(source)
        out = pymupdf.open()
        for index in range(doc.page_count):
            out.insert_pdf(original, from_page=index, to_page=index)
            if index in touched:
                out.insert_pdf(doc, from_page=index, to_page=index)
        pages = out.page_count
        out.save(target, garbage=3, deflate=True)
    else:
        pages = doc.page_count
        doc.save(target, garbage=3, deflate=True)
    return {"pages": pages, "placed": placed, "shrunk": shrunk, "overflow": overflow}


def main():
    if len(sys.argv) != 4:
        print(__doc__, file=sys.stderr)
        sys.exit(2)
    source, target, fonts = sys.argv[1:4]
    spec = json.loads(sys.stdin.buffer.read().decode("utf-8"))
    partial = target + ".part"
    result = render(source, partial, fonts, spec)
    os.replace(partial, target)
    sys.stdout.write(json.dumps(result, ensure_ascii=False))


if __name__ == "__main__":
    main()
