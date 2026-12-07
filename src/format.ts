/** Tách văn bản dùng **đậm**, *nghiêng*, ***cả hai*** thành các đoạn — cùng quy tắc với format.rs phía Rust.
 *  Dấu * không thành cặp hợp lệ được giữ nguyên là chữ. */
export interface Run {
  text: string;
  bold: boolean;
  italic: boolean;
}

function closing(chars: string[], from: number, size: number): number | null {
  for (let i = from; i + size <= chars.length; i++) {
    const delim = chars.slice(i, i + size).every((c) => c === "*");
    const before = chars[i - 1];
    if (!delim || /\s/.test(before)) continue;
    const afterStar = chars[i + size] === "*";
    const ok = size === 1 ? !afterStar && before !== "*" : !afterStar;
    if (ok) return i;
  }
  return null;
}

function parse(chars: string[], bold: boolean, italic: boolean, out: Run[]) {
  let text = "";
  let i = 0;
  while (i < chars.length) {
    if (chars[i] === "*") {
      let matched = false;
      for (const size of [3, 2, 1]) {
        const open =
          i + size < chars.length && chars.slice(i, i + size).every((c) => c === "*") && !/\s/.test(chars[i + size]) && chars[i + size] !== "*";
        if (!open) continue;
        const end = closing(chars, i + size + 1, size);
        if (end === null) continue;
        if (text) out.push({ text, bold, italic });
        text = "";
        const [b, it] = size === 3 ? [true, true] : size === 2 ? [true, italic] : [bold, true];
        parse(chars.slice(i + size, end), bold || b, it, out);
        i = end + size;
        matched = true;
        break;
      }
      if (matched) continue;
    }
    text += chars[i];
    i++;
  }
  if (text) out.push({ text, bold, italic });
}

export function runs(text: string): Run[] {
  if (!text.includes("*")) return [{ text, bold: false, italic: false }];
  const out: Run[] = [];
  parse([...text], false, false, out);
  const merged: Run[] = [];
  for (const run of out) {
    const last = merged[merged.length - 1];
    if (last && last.bold === run.bold && last.italic === run.italic) last.text += run.text;
    else if (run.text) merged.push({ ...run });
  }
  return merged;
}

/** Văn bản không còn dấu định dạng. */
export const plain = (text: string) => runs(text).map((r) => r.text).join("");
