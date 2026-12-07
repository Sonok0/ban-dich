"""Sidecar của Bản Dịch: đọc một tệp PDF, in JSON {pages, records} ra stdout.

Cách gọi:
  python -X utf8 extract.py <đường-dẫn.pdf>
      Đọc PDF, in JSON {pages, records} ra stdout.
  python -X utf8 extract.py --crop <đường-dẫn.pdf> <thư-mục-ra>
      Đọc từ stdin danh sách [{"id", "page", "bbox"}], cắt từng vùng thành <thư-mục-ra>/<id>.png,
      in JSON {"files": {"<id>": "<đường dẫn>"}} ra stdout. Dùng khi xuất Word để chèn hình.
Lỗi: in một dòng "BANDICH_ERROR: <thông báo>" ra stderr và thoát với mã 1.

Tọa độ trả về theo hệ tọa độ PDF chuẩn (gốc dưới-trái, đơn vị point): [x0, y0, x1, y1].
"""
import json
import re
import sys
from statistics import median



def user_space(page):
    """Đổi hộp của pdfplumber (gốc trên-trái, đã chỉnh theo MediaBox) sang hệ tọa độ PDF."""
    height = page.height
    top_offset = page.mediabox[1]
    origin_y = float(page.page_obj.mediabox[1])

    def convert(x0, top, x1, bottom):
        return [round(float(x0), 2), round(origin_y + height - (float(bottom) - top_offset), 2),
                round(float(x1), 2), round(origin_y + height - (float(top) - top_offset), 2)]

    return convert


def pdfplumber_box(page, rect):
    """Đổi khung hệ tọa độ PDF [x0, y0, x1, y1] về hộp của pdfplumber (gốc trên-trái), cắt theo trang."""
    height = page.height
    top_offset = page.mediabox[1]
    origin_y = float(page.page_obj.mediabox[1])
    x0, y0, x1, y1 = rect
    top = top_offset + height - (y1 - origin_y)
    bottom = top_offset + height - (y0 - origin_y)
    px0, ptop, px1, pbottom = page.bbox
    box = (max(x0, px0), max(top, ptop), min(x1, px1), min(bottom, pbottom))
    return box if box[2] - box[0] > 1 and box[3] - box[1] > 1 else None


def crop(path, outdir):
    import os

    import pdfplumber

    requests = json.load(sys.stdin)
    files = {}
    with pdfplumber.open(path) as document:
        for item in requests:
            number = int(item["page"])
            if not 1 <= number <= len(document.pages):
                continue
            page = document.pages[number - 1]
            box = pdfplumber_box(page, item["bbox"])
            if box is None:
                continue
            target = os.path.join(outdir, f"{item['id']}.png")
            page.crop(box).to_image(resolution=150).original.save(target, format="PNG")
            files[str(item["id"])] = target
    json.dump({"files": files}, sys.stdout)


PROSE = {"paragraph", "bullet", "numbered"}
OPEN_END = re.compile(r"[.!?…:;][\"'”’)\]]*$")


def continues(previous, item):
    """Khối đầu trang nối tiếp khối cuối trang trước: câu trước chưa hết và câu sau không bắt đầu đoạn mới."""
    if previous["fixed"] or item["fixed"] or item["kind"] != "paragraph" or item.get("marker"):
        return False
    if OPEN_END.search(previous["source"].strip()):
        return False
    first = item["source"].lstrip()[:1]
    return first.islower() or previous["source"].rstrip().endswith((",", "-", "—", "–"))


def main(path):
    import pdfplumber

    from pdf_extract import BOLD, ITALIC, font_name, layout_page, word_style

    records = []
    last_prose = None
    with pdfplumber.open(path) as document:
        pages = len(document.pages)
        for number, page in enumerate(document.pages, 1):
            convert = user_space(page)
            heading = ""
            page_records = []
            for record in layout_page(page):
                if record["kind"] == "heading":
                    heading = record["source"]
                words = record.get("words")
                box = record.get("bbox")
                item = {
                    "page": number,
                    "kind": record["kind"],
                    "source": record["source"],
                    "fixed": bool(record.get("fixed", False)),
                    "table": record.get("table"),
                    "row": record.get("row"),
                    "col": record.get("col"),
                    "marker": record.get("marker"),
                    "context": record.get("context") or record.get("column_name") or heading,
                    "bbox": convert(*box) if box else None,
                    "words": None,
                    "bold": False,
                    "italic": False,
                    "size": None,
                    "font": record.get("font", ""),
                    "align": record.get("align", ""),
                    "continues": False,
                }
                if words:
                    # [chữ, x0, y0, x1, y1, kiểu "b"/"i"/"bi"/"", khung phần sau của từ bị ngắt dòng hoặc null,
                    #  dính liền từ trước (không có dấu cách)]
                    item["words"] = [
                        [w["text"], *convert(w["x0"], w["top"], w["x1"], w["bottom"]), word_style(w),
                         convert(w["extra"]["x0"], w["extra"]["top"], w["extra"]["x1"], w["extra"]["bottom"]) if w.get("extra") else None,
                         bool(w.get("glue")) and index > 0]
                        for index, w in enumerate(words)
                    ]
                    boxes = [entry[1:5] for entry in item["words"]] + [entry[6] for entry in item["words"] if entry[6]]
                    xs0, ys0, xs1, ys1 = zip(*boxes)
                    item["bbox"] = [min(xs0), min(ys0), max(xs1), max(ys1)]
                    item["bold"] = all(BOLD.search(font_name(w)) for w in words)
                    item["italic"] = all(ITALIC.search(font_name(w)) for w in words)
                    item["size"] = round(median(w["size"] for w in words), 2)
                page_records.append(item)
            # Cấp tiêu đề: 1 nếu chữ to hơn hẳn thân bài, còn lại là 2.
            sizes = [r["size"] for r in page_records if r["size"] and r["kind"] == "paragraph"]
            body = median(sizes) if sizes else None
            for item in page_records:
                size = item.pop("size")
                item["level"] = 1 if item["kind"] == "heading" and size and body and size >= body + 4 else 2
            # Đoạn bị cắt ngang khi sang trang: khối chữ đầu trang này nối tiếp khối chữ cuối trang trước.
            texts = [r for r in page_records if r["kind"] in PROSE]
            if texts and last_prose is not None and continues(last_prose, texts[0]):
                texts[0]["continues"] = True
            if texts:
                last_prose = texts[-1]
            records.extend(page_records)
    json.dump({"pages": pages, "records": records}, sys.stdout, ensure_ascii=False)


if __name__ == "__main__":
    cropping = len(sys.argv) == 4 and sys.argv[1] == "--crop"
    if len(sys.argv) != 2 and not cropping:
        print("BANDICH_ERROR: Thiếu đường dẫn PDF.", file=sys.stderr)
        sys.exit(2)
    try:
        if cropping:
            crop(sys.argv[2], sys.argv[3])
        else:
            main(sys.argv[1])
    except ImportError as exc:
        print(f"BANDICH_ERROR: Python thiếu thư viện ({exc.name}). Chạy: pip install -r requirements.txt", file=sys.stderr)
        sys.exit(1)
    except Exception as exc:  # PDF hỏng, mã hóa, định dạng lạ…
        print(f"{type(exc).__name__}: {exc}", file=sys.stderr)
        print("BANDICH_ERROR: Không đọc được PDF. Hãy kiểm tra tệp (có thể bị hỏng hoặc đặt mật khẩu).", file=sys.stderr)
        sys.exit(1)
