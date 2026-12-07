//! Giai đoạn 1: phần trích PDF vẫn dùng mã Python (pdfplumber) chạy như tiến trình phụ.
//! App tự tìm Python (Windows và macOS), không ghi cứng đường dẫn; có thể chỉ định trong Cài đặt.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use tokio::process::Command;
use tokio_util::sync::CancellationToken;

use std::collections::HashMap;

use tokio::io::AsyncWriteExt;

use serde::{Deserialize, Serialize};

use crate::model::{Extracted, Rect};

#[derive(Clone, Debug, PartialEq)]
pub struct PythonCmd {
    pub program: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug)]
pub enum SidecarError {
    /// Không tìm thấy Python có pdfplumber.
    NoPython(String),
    /// PDF không đọc được hoặc script lỗi.
    Failed(String),
    Cancelled,
}

fn command(program: &Path, args: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    #[cfg(windows)]
    {
        // Không bật cửa sổ console khi chạy Python.
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

/// Câu cuối của thông báo thiếu Python (bỏ đi khi hiển thị ngay trong Cài đặt).
pub const SETTINGS_HINT: &str = "\nHoặc chỉ định Python trong Cài đặt.";

/// Virtualenv khuyến nghị, dùng chung cho Windows và macOS: ~/.bandich-venv
pub fn recommended_venv() -> Option<PathBuf> {
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
    Some(PathBuf::from(home).join(".bandich-venv"))
}

fn venv_python(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        venv.join("Scripts").join("python.exe")
    } else {
        venv.join("bin").join("python3")
    }
}

/// Danh sách Python có thể dùng, theo thứ tự ưu tiên.
pub fn candidates(configured: &str, sidecar_dir: &Path) -> Vec<PythonCmd> {
    let mut list = Vec::new();
    let mut push = |program: PathBuf, args: &[&str]| {
        list.push(PythonCmd { program, args: args.iter().map(|s| s.to_string()).collect() });
    };
    if !configured.trim().is_empty() {
        push(PathBuf::from(configured.trim()), &[]);
    }
    if let Ok(value) = std::env::var("BANDICH_PYTHON") {
        if !value.trim().is_empty() {
            push(PathBuf::from(value.trim()), &[]);
        }
    }
    if let Some(venv) = recommended_venv() {
        push(venv_python(&venv), &[]);
    }
    push(venv_python(&sidecar_dir.join(".venv")), &[]);
    if cfg!(windows) {
        push(PathBuf::from("py"), &["-3"]);
        push(PathBuf::from("python"), &[]);
    } else {
        // App mở từ Finder/Dock không có PATH của Terminal: thử các nơi hay cài Python.
        if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
            for relative in [".pyenv/shims/python3", "miniforge3/bin/python3", "miniconda3/bin/python3", "anaconda3/bin/python3"] {
                push(home.join(relative), &[]);
            }
        }
        for absolute in [
            "/opt/homebrew/bin/python3",
            "/usr/local/bin/python3",
            "/Library/Frameworks/Python.framework/Versions/Current/bin/python3",
        ] {
            push(PathBuf::from(absolute), &[]);
        }
        push(PathBuf::from("python3"), &[]);
    }
    list
}

fn install_hint() -> &'static str {
    if cfg!(windows) {
        "Cài Python 3.11+ rồi chạy trong PowerShell:\n  py -3 -m venv $HOME\\.bandich-venv\n  $HOME\\.bandich-venv\\Scripts\\pip install pdfplumber pymupdf"
    } else {
        "Cài Python 3.11+ (ví dụ: brew install python) rồi chạy trong Terminal:\n  python3 -m venv ~/.bandich-venv\n  ~/.bandich-venv/bin/pip install pdfplumber pymupdf"
    }
}

/// Python này có import được thư viện `module` không.
pub async fn has_module(python: &PythonCmd, module: &str) -> bool {
    let mut args = python.args.clone();
    args.extend(["-c".to_string(), format!("import {module}")]);
    command(&python.program, &args).output().await.is_ok_and(|o| o.status.success())
}

/// Thử từng ứng viên, chọn Python đầu tiên import được pdfplumber.
pub async fn discover(configured: &str, sidecar_dir: &Path) -> Result<PythonCmd, SidecarError> {
    for candidate in candidates(configured, sidecar_dir) {
        if candidate.program.is_absolute() && !candidate.program.exists() {
            continue;
        }
        let mut args = candidate.args.clone();
        args.extend(["-c".to_string(), "import pdfplumber".to_string()]);
        if let Ok(output) = command(&candidate.program, &args).output().await {
            if output.status.success() {
                return Ok(candidate);
            }
        }
    }
    Err(SidecarError::NoPython(format!(
        "Không tìm thấy Python có thư viện pdfplumber để đọc PDF. {}{SETTINGS_HINT}",
        install_hint()
    )))
}

pub async fn extract(python: &PythonCmd, script: &Path, pdf: &Path, cancel: &CancellationToken) -> Result<Extracted, SidecarError> {
    let mut args = python.args.clone();
    args.extend(["-X".into(), "utf8".into(), "-B".into(), script.to_string_lossy().into_owned(), pdf.to_string_lossy().into_owned()]);
    let child = command(&python.program, &args)
        .spawn()
        .map_err(|e| SidecarError::NoPython(format!("Không chạy được Python ({}): {e}", python.program.display())))?;
    let output = tokio::select! {
        _ = cancel.cancelled() => return Err(SidecarError::Cancelled),  // kill_on_drop dừng tiến trình
        output = child.wait_with_output() => output.map_err(|e| SidecarError::Failed(e.to_string()))?,
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        log::warn!("Sidecar lỗi: {stderr}");
        let message = last.strip_prefix("BANDICH_ERROR:").map(str::trim).unwrap_or("Không đọc được PDF. Hãy kiểm tra tệp.");
        return Err(SidecarError::Failed(message.to_string()));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| SidecarError::Failed(format!("Bộ đọc PDF trả dữ liệu lỗi: {e}")))
}

/// Khối không vừa khung khi xuất PDF giữ bố cục, dù đã co chữ tới mức tối thiểu.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Overflow {
    pub id: i64,
    pub page: i64,
    /// Tỉ lệ cỡ chữ đã phải dùng (1 = cỡ gốc).
    pub scale: f64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct LayoutResult {
    pub pages: usize,
    pub placed: usize,
    pub shrunk: usize,
    pub overflow: Vec<Overflow>,
}

/// Dựng PDF bản dịch giữ bố cục (PyMuPDF): `script_dir` chứa layout_pdf.py và thư mục fonts.
pub async fn layout_pdf(
    python: &PythonCmd,
    script_dir: &Path,
    pdf: &Path,
    out: &Path,
    spec: &serde_json::Value,
    cancel: &CancellationToken,
) -> Result<LayoutResult, SidecarError> {
    let mut args = python.args.clone();
    args.extend([
        "-X".into(), "utf8".into(), "-B".into(),
        script_dir.join("layout_pdf.py").to_string_lossy().into_owned(),
        pdf.to_string_lossy().into_owned(), out.to_string_lossy().into_owned(),
        script_dir.join("fonts").to_string_lossy().into_owned(),
    ]);
    let mut command = command(&python.program, &args);
    command.stdin(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| SidecarError::NoPython(format!("Không chạy được Python ({}): {e}", python.program.display())))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(spec.to_string().as_bytes()).await.map_err(|e| SidecarError::Failed(e.to_string()))?;
    }
    let output = tokio::select! {
        _ = cancel.cancelled() => return Err(SidecarError::Cancelled),
        output = child.wait_with_output() => output.map_err(|e| SidecarError::Failed(e.to_string()))?,
    };
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        log::warn!("Dựng PDF lỗi: {stderr}");
        let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
        let message = match last.strip_prefix("BANDICH_ERROR:") {
            Some(text) => text.trim().to_string(),
            None => "Không dựng được PDF bản dịch.".to_string(),
        };
        return Err(SidecarError::Failed(message));
    }
    serde_json::from_slice(&output.stdout).map_err(|e| SidecarError::Failed(format!("Bộ dựng PDF trả dữ liệu lỗi: {e}")))
}

/// Cắt các vùng (id khối, trang, khung) trên PDF thành tệp PNG trong `outdir`.
pub async fn crop_images(
    python: &PythonCmd,
    script: &Path,
    pdf: &Path,
    regions: &[(i64, i64, Rect)],
    outdir: &Path,
    cancel: &CancellationToken,
) -> Result<HashMap<i64, PathBuf>, SidecarError> {
    let mut args = python.args.clone();
    args.extend([
        "-X".into(), "utf8".into(), "-B".into(), script.to_string_lossy().into_owned(), "--crop".into(),
        pdf.to_string_lossy().into_owned(), outdir.to_string_lossy().into_owned(),
    ]);
    let mut command = command(&python.program, &args);
    command.stdin(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|e| SidecarError::NoPython(format!("Không chạy được Python ({}): {e}", python.program.display())))?;
    let requests: Vec<serde_json::Value> =
        regions.iter().map(|(id, page, bbox)| serde_json::json!({"id": id, "page": page, "bbox": bbox})).collect();
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(serde_json::to_string(&requests).unwrap_or_default().as_bytes()).await.map_err(|e| SidecarError::Failed(e.to_string()))?;
    }
    let output = tokio::select! {
        _ = cancel.cancelled() => return Err(SidecarError::Cancelled),
        output = child.wait_with_output() => output.map_err(|e| SidecarError::Failed(e.to_string()))?,
    };
    if !output.status.success() {
        log::warn!("Cắt ảnh lỗi: {}", String::from_utf8_lossy(&output.stderr));
        return Err(SidecarError::Failed("Không cắt được hình từ PDF.".into()));
    }
    let reply: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| SidecarError::Failed(e.to_string()))?;
    Ok(reply["files"]
        .as_object()
        .map(|files| {
            files
                .iter()
                .filter_map(|(id, path)| Some((id.parse().ok()?, PathBuf::from(path.as_str()?))))
                .collect()
        })
        .unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidates_cover_platform_locations_in_priority_order() {
        let list = candidates("/custom/python", Path::new("/app/sidecar"));
        let programs: Vec<String> = list.iter().map(|c| c.program.display().to_string()).collect();
        assert_eq!(programs[0], "/custom/python", "Python chỉ định trong Cài đặt luôn đứng đầu");
        assert!(programs.iter().any(|p| p.contains(".bandich-venv")));
        if cfg!(windows) {
            assert!(list.iter().any(|c| c.program == Path::new("py") && c.args == ["-3"]));
        } else {
            assert!(programs.contains(&"/opt/homebrew/bin/python3".to_string()));
            assert_eq!(programs.last().unwrap(), "python3", "python3 theo PATH để cuối");
        }
    }
}
