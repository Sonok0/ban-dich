# Cập nhật — công cụ thay bản mới cho thư mục mã nguồn

Kéo thả **tệp .zip bản mới** và **thư mục bản cũ** vào cửa sổ (cùng lúc hay lần lượt, thả vào đâu cũng được), xem trước rồi bấm **Cập nhật**. Trên Windows cũng có thể kéo cả hai thả lên biểu tượng `cap-nhat.exe`.

App làm gì:
1. Đọc phiên bản trong zip (`package.json`, `src-tauri/tauri.conf.json`, `Cargo.toml`, hoặc số trong tên tệp) và trong thư mục cũ; cảnh báo nếu khác dự án, cùng phiên bản hay zip cũ hơn.
2. Giải nén vào thư mục tạm cạnh thư mục cũ (bỏ thư mục gốc chung trong zip).
3. Chuyển sang bản mới những thứ chỉ có trên máy: `.git`, `node_modules`, `target`, `src-tauri/target`, `src-tauri/gen`, `.venv`, `sidecar/.venv`, `.vscode`, `.idea`, `.env` — chuyển (đổi tên), không chép, nên nhanh và không tốn chỗ.
4. Đổi tên thư mục cũ thành `<tên>-<bản cũ>-ban-cu` (hoặc xóa nếu tick ô), đổi tên thư mục mới thành `<tên>-<bản mới>`, ví dụ `ban-dich-rs-0.4.1` → `ban-dich-rs-0.5.0`.

Lỗi ở bất kỳ bước nào (thường do thư mục đang mở trong VS Code, cửa sổ dòng lệnh hay File Explorer trên Windows) thì mọi thứ được trả về như cũ.
Tệp bản mới không còn được liệt kê trước khi cập nhật và vẫn nằm trong thư mục bản cũ đã sao lưu.

Build: GitHub → Actions → **Công cụ cập nhật** → Run workflow; tải `cap-nhat-windows` (gồm `cap-nhat.exe` chạy ngay và bộ cài) hoặc `cap-nhat-macos` (.dmg) ở mục Artifacts.
Chạy thử trên máy: `cd updater && npm install && npx tauri dev`. Test: `cargo test --manifest-path updater/src-tauri/Cargo.toml`.
