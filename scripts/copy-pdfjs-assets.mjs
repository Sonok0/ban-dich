// Sao chép font chuẩn, cmap và wasm của pdf.js vào public/pdfjs để app chạy hoàn toàn offline.
import { cpSync, mkdirSync } from "node:fs";
const source = "node_modules/pdfjs-dist";
mkdirSync("public/pdfjs", { recursive: true });
for (const dir of ["standard_fonts", "cmaps", "wasm", "iccs"]) {
  cpSync(`${source}/${dir}`, `public/pdfjs/${dir}`, { recursive: true });
}
console.log("Đã chép tài nguyên pdf.js vào public/pdfjs");
