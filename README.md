# Bản Dịch 0.5.0 — Rust + React, dịch qua API DeepSeek

Ứng dụng desktop dịch PDF Anh ↔ Việt, chạy trên **Windows 10/11** và **macOS 13 trở lên trên Mac chip Apple** (M1 trở lên), dùng chung một mã nguồn. Không hỗ trợ Mac chip Intel.

- **Dịch qua DeepSeek** (API chuẩn OpenAI): mỗi câu được gửi kèm một mã riêng, nên câu nguồn và câu dịch khớp 1–1.
- **Giữ cấu trúc khi xuất Word/Markdown:** tiêu đề hai cấp, đoạn, danh sách đánh số (kể cả mục dài nhiều dòng), **chữ đậm/nghiêng giữa câu**, kiểu chữ có chân/không chân/đơn cách, căn đều hai bên, ngắt trang theo PDF gốc; **hình ảnh** được cắt từ PDF và chèn đúng chỗ; **bảng** giữ tỉ lệ độ rộng cột, ô gộp và nền hàng tiêu đề.
- **Xuất PDF giữ bố cục** (và PDF song ngữ): giữ nguyên trang gốc, ảnh, cột, chỉ thay chữ bằng bản dịch; đoạn quá dài so với khung được báo lại và có thể **dịch gọn lại**.
- **Kho thuật ngữ theo bộ:** nhập tệp `.md/.txt/.csv/.tsv/.xlsx` hàng nghìn dòng có xem trước, quản lý theo nhóm, mỗi tài liệu tick chọn bộ dùng; kiểm tra và dịch lại đúng các đoạn sai thuật ngữ.
- **Vùng bỏ qua:** khoanh đầu trang, chân trang, số trang trên PDF (một trang hoặc mọi trang) để không dịch, không xuất.
- **Dự án:** hướng dẫn dịch và bộ thuật ngữ mặc định riêng; xuất/nhập cả dự án qua tệp `.bandich`; app mở lại đúng dự án/tài liệu lần trước.
- **Bôi đen để đối chiếu hai chiều** ở mức câu:
  - Màn hiệu chỉnh: văn bản gốc ↔ bản dịch.
  - Màn xem trước: trang PDF ↔ bản dịch.

Kiến trúc: lõi Rust (Tauri 2), giao diện React (TypeScript, Vite, Tailwind, TanStack Query), pdf.js để hiển thị PDF. Phần đọc PDF tạm dùng Python/pdfplumber (thư mục `sidecar/`).

## Khác nhau giữa hai nền tảng

| | Windows | macOS |
|---|---|---|
| Bộ cài | `.exe` (NSIS, cài cho người dùng hiện tại, không cần quyền admin) và `.msi` | `.dmg` chứa `Ban Dich.app`, chỉ cho chip Apple (`aarch64`) |
| Nền giao diện | WebView2 (Chromium); bộ cài tự tải nếu máy thiếu | WKWebView (WebKit của Safari), có sẵn trong hệ điều hành |
| Nơi lưu API key | Windows Credential Manager | Keychain |
| Thư mục dữ liệu mặc định | `%LOCALAPPDATA%\vn.bandich.app` | `~/Library/Application Support/vn.bandich.app` |
| Mở tệp `.bandich` bằng nháy đúp | Có (đăng ký khi cài) | Có (đăng ký khi cài) |

Tệp và gói cài dùng tên không dấu **Ban Dich** (ví dụ `Ban Dich_0.4.1_x64-setup.exe`, `Ban Dich.app`), vì trình tạo MSI và tên tệp trên GitHub Release không xử lý tốt chữ có dấu. Tiêu đề cửa sổ, và tên hiển thị trên Dock/Finder của macOS, vẫn là **Bản Dịch**.

Cấu hình bộ cài: `src-tauri/tauri.conf.json` là phần chung; `tauri.windows.conf.json` và `tauri.macos.conf.json` là phần riêng, được Tauri tự gộp khi build trên nền tảng tương ứng.

## Cài Python cho bộ đọc PDF (cả hai nền tảng)

App tự tìm Python trong virtualenv `~/.bandich-venv` trước tiên, nên nên cài vào đó.

Windows (PowerShell):

```powershell
py -3 -m venv $HOME\.bandich-venv
$HOME\.bandich-venv\Scripts\pip install pdfplumber pymupdf
```

macOS (Terminal). Python của Homebrew không cho `pip install` cài thẳng vào hệ thống, nên cần virtualenv:

```bash
brew install python            # nếu chưa có Python 3.11+
python3 -m venv ~/.bandich-venv
~/.bandich-venv/bin/pip install pdfplumber pymupdf
```

`pymupdf` chỉ cần cho **xuất PDF giữ bố cục**; thiếu nó các chức năng khác vẫn chạy. Cài đặt → Python cho biết Python đang dùng đã có PyMuPDF chưa và lệnh cài đúng cho Python đó.

Nếu không có virtualenv này, app thử lần lượt:
* Windows: `sidecar\.venv`, `py -3`, `python`.
* macOS: pyenv, conda, Homebrew (`/opt/homebrew`, `/usr/local`), python.org, rồi `python3`.

Cũng có thể chỉ định Python trong **Cài đặt**.

## Build trên máy của mình

Bộ cài của nền tảng nào phải build trên chính nền tảng đó: không build được bản macOS từ Windows và ngược lại. Lệnh build giống nhau trên cả hai:

```bash
npm install
npm run tauri dev       # chạy bản phát triển
npm run tauri build     # tạo bộ cài trong src-tauri/target/release/bundle/
```

Cần cài trước:
* Windows: Rust (rustup), Node.js 20+, Visual Studio Build Tools (Desktop development with C++).
* macOS: `xcode-select --install`, Rust (rustup), Node.js 20+.

Trên Mac chip Apple, lệnh trên tạo bộ cài cho chip Apple (`aarch64`). Lưu ý:
* Mở Terminal ở chế độ native, không bật Rosetta (`uname -m` phải ra `arm64`).
* Cài Rust bằng rustup, không dùng `brew install rust`.
* Đặt dự án trên ổ trong của Mac. Không build trên ổ ngoài định dạng exFAT/NTFS: Rust sẽ báo lỗi kiểu `error[E0463]: can't find crate`. Nếu buộc phải để mã nguồn trên ổ ngoài, hãy đưa thư mục build sang ổ trong bằng `export CARGO_TARGET_DIR="$HOME/dev/cargo-target/ban-dich"`.

Kiểm thử phần lõi (49 test):

```bash
cd src-tauri
cargo test
```

## Build cả hai nền tảng song song bằng GitHub Actions

Đưa dự án lên một repo GitHub. Thư mục `.github/workflows/` đã có sẵn hai quy trình:

* **`ci.yml` — Kiểm thử.** Mỗi lần đẩy mã lên `main`, chạy song song trên máy chủ Windows và macOS: build giao diện, chạy 49 test Rust (gồm test đọc PDF thật bằng Python) và clippy. Đây là cách kiểm chứng bản Mac khi không có máy Mac.
* **`release.yml` — Phát hành.** Khi đẩy một tag phiên bản, build song song 2 bộ cài (Windows và Mac chip Apple) và tạo một bản Release nháp chứa đủ các tệp:

  ```bash
  git tag v0.4.1
  git push origin v0.4.1
  ```

  Cũng có thể chạy tay: tab **Actions → Phát hành → Run workflow**. Số phiên bản lấy từ `src-tauri/tauri.conf.json`.

**Mở bản Mac chưa ký.** Bản Mac được ký ad-hoc (`signingIdentity: "-"`) nên không bị báo "ứng dụng bị hỏng", nhưng chưa được Apple notarize. Lần đầu mở, bấm chuột phải vào app → **Open**, hoặc chạy:

```bash
xattr -dr com.apple.quarantine "/Applications/Ban Dich.app"
```

Muốn phát hành cho người khác mà không có cảnh báo, cần tài khoản Apple Developer: thêm các secret `APPLE_*` vào repo rồi bỏ dấu `#` ở các dòng tương ứng trong `release.yml`. Bản Windows chưa ký sẽ bị SmartScreen cảnh báo; bấm **More info → Run anyway**.

## Dùng app

1. Mở **Cài đặt**, dán API key rồi bấm **Lưu khóa**. Khóa được lưu trong Windows Credential Manager hoặc Keychain của macOS, không nằm trong tệp cài đặt. Góc trên bên phải sẽ hiện "deepseek-flash sẵn sàng · số dư …".
2. Bấm **Tải PDF** và chọn chiều dịch. App đọc PDF rồi ước tính chi phí. Nếu ước tính vượt ngưỡng (mặc định 0,5 USD), tài liệu chuyển sang **Chờ xác nhận**; bấm **Bắt đầu dịch** để chạy.
3. Ở màn **hiệu chỉnh**, bấm hoặc bôi đen một câu ở văn bản gốc hay bản dịch để thấy câu tương ứng. Khi sửa bản dịch, vị trí từng câu được cập nhật theo nội dung gõ.
4. Bấm **Xem câu này trên PDF** để mở màn xem trước và làm sáng đúng vị trí câu trên trang PDF. Ở màn này có thể bôi đen ngay trên PDF.
5. Bấm **Xuất…** và chọn định dạng:
   * **Word**: dựng lại tiêu đề, danh sách, bảng; hình được cắt từ PDF gốc và chèn đúng chỗ.
   * **PDF giữ bố cục**: xem phần dưới.
   * **PDF song ngữ**: mỗi trang gốc kèm ngay sau là trang dịch giữ bố cục.
   * **Markdown**: lưu hình vào thư mục `<tên tệp>-images` cạnh tệp `.md`.

### Xuất PDF giữ bố cục

* Chữ gốc trong khung từng khối được xóa thật khỏi trang (không phải phủ trắng); ảnh, nền, nét vẽ, số trang và mọi khối không dịch được giữ nguyên.
* Bản dịch viết vào đúng khung đó với cỡ chữ, màu chữ, khoảng dòng, thụt đầu dòng và căn lề đọc từ trang gốc. Phông nhúng sẵn có đủ dấu tiếng Việt: Crimson Text (có chân) và Fira Sans (không chân), giấy phép OFL, nằm trong `sidecar/fonts`.
* Khi bản dịch dài hơn: app thử giữ cỡ chữ và nới khung xuống chỗ trống bên dưới (tiêu đề, chú thích một dòng được nới ngang), sau đó mới co chữ, tối thiểu 80%. Đoạn vẫn không vừa được liệt kê sau khi xuất, kèm nút **Xem** từng đoạn và **Dịch gọn lại**: gửi lại cho mô hình với yêu cầu dịch không dài hơn bản gốc (đoạn đã sửa tay không bị dịch lại). Xong thì xuất lại.
* Đoạn văn bị cắt khi sang trang: bản dịch của câu nối trang nằm trọn ở trang trước.

### Vùng bỏ qua

Ở màn **Xem trước**, bấm **Vùng bỏ qua**, kéo chuột khoanh đầu trang, chân trang, số trang, logo… rồi chọn **Chỉ trang này** hoặc **Mọi trang**. Khối chữ nằm phần lớn (≥ 60%) trong vùng không được dịch, không tính chi phí, không xuất ra Word/PDF/Markdown, và vẫn giữ nguyên khi **Đọc lại định dạng**. Bấm ✕ trên vùng để gỡ; khối trở lại, nếu chưa có bản dịch thì bấm **Tiếp tục dịch**. Sách in hai mặt có đầu trang chẵn/lẻ ở hai vị trí: vẽ hai vùng.

### Định dạng của bản gốc

* **Đậm/nghiêng giữa câu** được gửi cho DeepSeek bằng thẻ `<b>`/`<i>`; mô hình đặt lại thẻ quanh cụm từ tương ứng trong bản dịch. App kiểm tra thẻ có đủ và đúng cặp không; nếu sai, app bỏ định dạng của câu đó và đánh dấu cần rà soát.
* Trong ô sửa bản dịch, định dạng hiện dạng `**đậm**` và `*nghiêng*` (gõ thêm hoặc xóa được). Màn xem trước, tệp Word và Markdown hiển thị thành chữ đậm/nghiêng thật.
* Bộ đọc PDF còn nhận: dòng nối tiếp của mục danh sách, tiêu đề (theo cỡ chữ hoặc chữ đậm đứng riêng), từ bị ngắt bằng gạch nối cuối dòng (en- chanted → enchanted), trang hai cột có khe hẹp, đường dẫn web/email (giữ nguyên, không dịch), chữ nằm trên hình (thành chú thích ngay dưới hình), kiểu chữ có chân/không chân/đơn cách và đoạn căn đều.
* Với sách: đoạn thụt đầu dòng không bị tách thành nhiều đoạn; **câu bị cắt khi sang trang** được dịch nguyên câu ở khối cuối trang trước (khối đầu trang sau ghi "nối tiếp trang trước") và nối lại thành một đoạn khi xuất Word; dòng **thông số chụp/chú thích ảnh** (f/8, 1/250 sec., ISO 100…) nhận thành chú thích; vùng ảnh mặc định giữ nguyên khi xuất, không bắt rà soát.
* **Đọc lại định dạng** (màn hiệu chỉnh): dùng cho tài liệu đã dịch bằng bản cũ. App đọc lại PDF, báo trước số đoạn giữ nguyên bản dịch, số đoạn phải dịch lại và chi phí, rồi mới áp dụng. Chỉnh sửa tay của đoạn có văn bản gốc không đổi luôn được giữ; đoạn đã sửa tay mà văn bản gốc thay đổi (ví dụ trước bị tách sai) sẽ được báo trước khi áp dụng.

### Kho thuật ngữ

**Kho thuật ngữ** (thanh bên) chứa các *bộ* thuật ngữ, xếp theo nhóm. Mỗi bộ là một bảng sửa trực tiếp: tiếng Anh, tiếng Việt, cách viết khác (viết tắt…), trạng thái, phân biệt hoa thường, ghi chú; có tìm kiếm (cả tiếng Việt có dấu), lọc, thao tác hàng loạt và xuất ra CSV (mở bằng Excel) hoặc Markdown.

Trạng thái của từng thuật ngữ:

| Trạng thái | Gửi cho mô hình | Cảnh báo khi |
|---|---|---|
| Bắt buộc | phải dùng đúng bản dịch | bản dịch không có cách dịch này |
| Tham khảo | gợi ý, dùng khi hợp nghĩa | không cảnh báo (dùng cho từ phổ biến nhiều nghĩa: time, stop, program…) |
| Giữ nguyên | giữ đúng chữ gốc (tên riêng, nhãn hiệu) | bản dịch làm mất chữ gốc |
| Cấm | không được dùng cách dịch này | bản dịch có cách dịch bị cấm |

**Nhập tệp…** đọc `.md` (bảng hoặc danh sách `- a: b`), `.txt` (tự đoán dấu tách Tab, `|`, `;`, `=`, `→`), `.csv`, `.tsv`, `.xlsx`, rồi hiện bản xem trước trước khi ghi:
* Dòng nhiều vế `Ambient / Available light | Ánh sáng môi trường / sẵn có` được tách thành từng thuật ngữ, vế rút gọn được dựng lại đủ; mục app tự dựng được tô vàng "cần xem lại".
* Viết tắt trong ngoặc `Autofocus (AF)` thành thuật ngữ riêng, phân biệt hoa thường.
* Từ đơn phổ biến được đặt "Tham khảo" để tránh cảnh báo sai.
* Chọn nhập vào bộ mới hay bộ có sẵn; mục trùng thì giữ bản cũ hoặc thay bằng bản trong tệp.

**Dùng cho tài liệu:** ở màn hiệu chỉnh bấm **Thuật ngữ**, tick các bộ dùng cho tài liệu đó (bộ ở trên được ưu tiên khi trùng). App kiểm tra ngay bản dịch hiện có (không tốn API) và cho **dịch lại N đoạn** sai thuật ngữ kèm ước tính chi phí; đoạn đã sửa tay không bị dịch lại. Mỗi lô dịch chỉ gửi những thuật ngữ thật sự xuất hiện trong lô (có xét số nhiều, sở hữu cách), nên bộ lớn không làm tăng chi phí.

**Dự án:** ở màn dự án bấm **Hướng dẫn & thuật ngữ** để đặt hướng dẫn dịch (lĩnh vực, văn phong, cách xưng hô…) và các bộ mặc định — tài liệu mới tải vào dự án được chọn sẵn các bộ này. Bảng thuật ngữ của bản 0.4 được tự chuyển thành một bộ riêng của dự án.

### Dự án và nơi lưu dữ liệu

* Mọi dự án, PDF gốc, bản dịch và chỉnh sửa nằm trong **thư mục dữ liệu** (bảng trên). App nhớ dự án/tài liệu đang mở và mở lại đúng chỗ ở lần sau.
* **Xuất dự án** (màn dự án) tạo một tệp `.bandich` chứa PDF gốc, bản dịch, chỉnh sửa, hướng dẫn và các bộ thuật ngữ đang dùng (nhập vào máy khác: bộ trùng hệt được dùng lại, không tạo bản sao). Dùng để sao lưu hoặc mang sang máy khác. API key và cài đặt không nằm trong tệp.
* **Nhập dự án…** (thanh bên), hoặc nháy đúp tệp `.bandich`, sẽ thêm thành một dự án mới, không ghi đè dữ liệu đang có. Trùng tên thì thêm hậu tố "(nhập)".
* **Đổi thư mục dữ liệu** trong Cài đặt:
  * *Chuyển dữ liệu sang thư mục khác…*: chép toàn bộ sang một thư mục trống, kiểm tra đủ số tài liệu rồi dùng thư mục mới. Thư mục cũ được giữ nguyên để xóa sau.
  * *Dùng thư mục có sẵn…*: trỏ sang một thư mục đã có dữ liệu Bản Dịch (ví dụ khôi phục từ bản sao lưu). Thư mục chưa có dữ liệu sẽ bị từ chối.
  * App cần khởi động lại để áp dụng. Không đặt thư mục dữ liệu trong OneDrive/iCloud Drive hay ổ ngoài exFAT/NTFS vì SQLite dễ hỏng; muốn đồng bộ giữa các máy, dùng **Xuất dự án**.
  * Khi chạy với `--data <thư mục>` hoặc biến môi trường `BANDICH_DATA`, thư mục đó được ưu tiên và không đổi được trong Cài đặt.

## Chi phí

- Dùng model `deepseek-flash`, **tắt chế độ suy luận** (thinking), vì token suy luận cũng bị tính tiền như đầu ra.
- Phần hướng dẫn cố định (gồm hướng dẫn dịch của dự án) nằm ở đầu mỗi yêu cầu để DeepSeek tính giá input cache. Thuật ngữ đi cùng nội dung lô, chỉ những mục liên quan.
- Chi phí và số token của từng tài liệu được cộng dồn và hiển thị.
- **Hạn mức mỗi tài liệu** (mặc định 3 USD): chạm mức thì app dừng, phần đã dịch vẫn giữ nguyên.
- Giá mặc định là giá giờ cao điểm. Ngoài giờ cao điểm DeepSeek tính một nửa, nên chi phí thực thường thấp hơn số app hiển thị. Sửa giá trong Cài đặt nếu bảng giá thay đổi.

## Xử lý lỗi API

| Tình huống | App xử lý |
|---|---|
| 429, 500, 502, 503, 504, mất mạng | Tự thử lại tối đa 4 lần, giãn cách 2–4–8 giây (theo `Retry-After` nếu có) |
| 401 (sai API key), 402 (hết số dư), 404 (sai model) | Dừng tài liệu ngay và báo rõ lý do; bấm **Tiếp tục dịch** sau khi sửa |
| Hết thời gian chờ, bị cắt, nội dung trả về rỗng hoặc sai JSON | Chia đôi lô rồi dịch lại |
| Mô hình gộp hai câu thành một | Dịch lại cả khối thành một đoạn; khối đó chỉ đối chiếu được ở mức cả khối |
| Đóng app khi đang dịch | Hủy lệnh gọi ngay; lần mở sau tự dịch tiếp phần còn lại |

## Cấu trúc mã

```
src/
  components/EditorView.tsx   Hiệu chỉnh: đối chiếu câu gốc ↔ câu dịch, lớp nền làm sáng phía dưới ô nhập
  components/PreviewView.tsx  Xem trước: canvas pdf.js + lớp chữ để bôi đen + khung sáng
  spans.ts                    Giữ vị trí câu khi người dùng sửa văn bản
  pageContents.ts             Dựng bản dịch theo trang; khóa đối chiếu "<khối>:<câu>"
src-tauri/src/
  llm.rs        Client DeepSeek/OpenAI: tắt thinking, json_object, thử lại, tính token
  format.rs     Đậm/nghiêng giữa câu: chèn thẻ khi gửi, kiểm tra và đổi sang **/* khi nhận, tách run khi xuất
  termbase.rs   Bộ dò thuật ngữ (Aho-Corasick, xét số nhiều/sở hữu cách), trạng thái, cảnh báo
  termimport.rs Đọc tệp thuật ngữ md/txt/csv/tsv/xlsx, tách dòng nhiều vế, viết tắt, từ phổ biến
  db_terms.rs   Bảng bộ thuật ngữ, thuật ngữ, liên kết tài liệu/dự án; nâng cấp từ 0.4
  glossary.rs   Hướng dẫn dịch của dự án
  bundle.rs     Xuất/nhập dự án dạng tệp .bandich (zip: project.json + PDF gốc)
  location.rs   Chọn thư mục dữ liệu (--data > BANDICH_DATA > lựa chọn trong Cài đặt > mặc định), chuyển dữ liệu
  segment.rs    Tách câu (không ngắt ở e.g., No., 1.25…), gom khối ≤1050 ký tự, khung từng câu trên trang
  engine.rs     Hàng đợi, dịch song song nhiều lô, ước tính/xác nhận chi phí, hạn mức
  export.rs     Word (ngắt trang, tiêu đề 2 cấp, đậm/nghiêng, đánh số, hình, bảng có độ rộng cột/ô gộp) và Markdown
  secrets.rs    API key trong Windows Credential Manager / macOS Keychain
  db.rs         SQLite; tự nâng cấp dữ liệu của bản 0.2/0.3
sidecar/        Bộ đọc PDF (pdfplumber): chữ, tọa độ và kiểu chữ từng từ, cột, danh sách, bảng, vùng ảnh, chú thích, câu nối trang; --crop cắt hình khi xuất
sidecar/layout_pdf.py  Dựng PDF giữ bố cục (PyMuPDF): xóa chữ gốc, viết bản dịch vào khung, nới/co khung
sidecar/fonts/  Phông nhúng có dấu tiếng Việt (Crimson Text, Fira Sans; OFL)
sidecar/tests/  PDF mẫu cho test (danh sách nhiều dòng, trang hai cột có ảnh)
```

## Giới hạn hiện tại

- **PDF scan (ảnh chụp)** không có lớp chữ: app đánh dấu "cần OCR". Có thể bỏ qua các vùng ảnh là logo hoặc hình trang trí.
- **Trang xoay** (/Rotate khác 0) hoặc có CropBox khác MediaBox: khung sáng trên PDF có thể lệch.
- **Ô bảng** chỉ đối chiếu được ở mức cả ô.
- **Hình trong Word** là ảnh cắt từ trang PDF (150 dpi), nên chữ nằm trong hình vẫn là tiếng gốc; bản dịch của nhãn trên hình nằm ở chú thích bên dưới.
- **Đoạn chữ đơn cách** (trích đoạn kịch bản, mã) giữ phông nhưng được ngắt dòng lại theo bản dịch.
- **Ghép từ ngắt gạch nối** luôn bỏ dấu gạch; từ ghép có gạch nối đúng lúc rơi vào cuối dòng (well-/known) sẽ thành một từ liền.
- **Mở tệp `.bandich` bằng nháy đúp** và mở lại đúng chỗ trên macOS mới được kiểm qua CI.
- **Bản macOS mới được kiểm qua CI**, chưa được thử bằng tay trên máy Mac. Phần dễ khác biệt nhất là khung sáng trên trang PDF (WebKit so với Chromium).
- **PDF giữ bố cục:** chữ nằm trong ảnh (ảnh chụp, ảnh quét) không dịch được vì không có lớp chữ. Đoạn dài hơn nhiều so với khung sẽ có chữ nhỏ dưới 80% cho tới khi dịch gọn lại hoặc rút gọn tay. Phông thay bằng Crimson Text/Fira Sans, không dùng phông gốc của sách.
- **Mục danh sách liền nhau** có thể được co chữ khác nhau khi chỉ một số mục dài hơn khung.
