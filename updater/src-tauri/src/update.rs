//! Cập nhật một thư mục mã nguồn từ tệp .zip bản mới.
//!
//! Cách làm an toàn (không ghi đè tại chỗ):
//! 1. Giải nén zip vào thư mục tạm cạnh thư mục cũ.
//! 2. Chuyển (đổi tên, không chép) các thư mục chỉ có trên máy — `.git`, `node_modules`, `target`… — sang thư mục mới.
//! 3. Đổi tên thư mục cũ thành bản sao lưu, rồi đổi tên thư mục tạm thành `<tên>-<phiên bản mới>`.
//!
//! Lỗi ở bất kỳ bước nào thì trả mọi thứ về như cũ.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

/// Thư mục/tệp chỉ có trên máy, không nằm trong zip: được chuyển nguyên sang bản mới.
pub const KEEP: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "src-tauri/target",
    "src-tauri/gen",
    ".venv",
    "sidecar/.venv",
    ".vscode",
    ".idea",
    ".env",
    ".env.local",
];

pub type Result<T> = std::result::Result<T, String>;

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    /// Tên dự án (package.json/Cargo.toml) của bản mới.
    pub name: String,
    pub old_version: Option<String>,
    pub new_version: String,
    pub old_dir: PathBuf,
    pub target_dir: PathBuf,
    pub backup_dir: PathBuf,
    pub added: usize,
    pub changed: usize,
    pub unchanged: usize,
    /// Tệp có ở bản cũ mà bản mới không còn (vẫn nằm trong bản sao lưu).
    pub removed: Vec<String>,
    /// Thư mục/tệp chỉ có trên máy, sẽ được chuyển sang bản mới.
    pub kept: Vec<String>,
    /// Điều cần người dùng để ý trước khi bấm cập nhật.
    pub warnings: Vec<String>,
}

#[derive(Serialize, Debug, Clone, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub target_dir: PathBuf,
    /// None khi đã xóa bản cũ.
    pub backup_dir: Option<PathBuf>,
    pub files: usize,
    pub warnings: Vec<String>,
}

/// Nội dung zip: đường dẫn tương đối (đã bỏ thư mục gốc chung) → (nội dung, quyền unix).
struct Archive {
    files: BTreeMap<String, (Vec<u8>, Option<u32>)>,
    dirs: BTreeSet<String>,
}

fn read_zip(path: &Path) -> Result<Archive> {
    let file = fs::File::open(path).map_err(|e| format!("Không mở được {}: {e}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "Tệp không phải .zip hợp lệ.".to_string())?;
    let mut raw: Vec<(String, bool, Vec<u8>, Option<u32>)> = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("Zip hỏng: {e}"))?;
        let Some(name) = entry.enclosed_name() else {
            return Err(format!("Zip chứa đường dẫn không an toàn: {}", entry.name()));
        };
        let name = name.components().filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        });
        let name: Vec<String> = name.collect();
        if name.is_empty() || name.iter().any(|p| p == "__MACOSX") || name.last().is_some_and(|p| p == ".DS_Store") {
            continue;
        }
        let is_dir = entry.is_dir();
        let mut data = Vec::new();
        if !is_dir {
            entry.read_to_end(&mut data).map_err(|e| format!("Không đọc được {}: {e}", name.join("/")))?;
        }
        raw.push((name.join("/"), is_dir, data, entry.unix_mode()));
    }
    if !raw.iter().any(|(_, dir, _, _)| !dir) {
        return Err("Zip không có tệp nào.".into());
    }
    // Zip thường có một thư mục gốc chung (ban-dich-rs/…): bỏ nó đi.
    let first = |p: &str| p.split('/').next().unwrap_or("").to_string();
    let root = first(&raw[0].0);
    let common = raw.iter().all(|(p, dir, _, _)| first(p) == root && (p.contains('/') || *dir));
    let mut archive = Archive { files: BTreeMap::new(), dirs: BTreeSet::new() };
    for (path, is_dir, data, mode) in raw {
        let rel = if common { path.split_once('/').map(|(_, rest)| rest.to_string()).unwrap_or_default() } else { path };
        if rel.is_empty() {
            continue;
        }
        if is_dir {
            archive.dirs.insert(rel.trim_end_matches('/').to_string());
        } else {
            archive.files.insert(rel, (data, mode));
        }
    }
    Ok(archive)
}

/// Tên và phiên bản từ package.json, src-tauri/tauri.conf.json hoặc Cargo.toml.
fn identity(read: impl Fn(&str) -> Option<String>) -> (Option<String>, Option<String>) {
    let json_field = |file: &str, field: &str| -> Option<String> {
        let value: serde_json::Value = serde_json::from_str(&read(file)?).ok()?;
        value.get(field)?.as_str().map(str::to_string).filter(|s| !s.is_empty())
    };
    let toml_field = |file: &str, field: &str| -> Option<String> {
        let text = read(file)?;
        let mut in_package = false;
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                in_package = line == "[package]";
            } else if in_package {
                if let Some((key, value)) = line.split_once('=') {
                    if key.trim() == field {
                        return Some(value.trim().trim_matches('"').to_string());
                    }
                }
            }
        }
        None
    };
    let name = json_field("package.json", "name")
        .or_else(|| json_field("src-tauri/tauri.conf.json", "productName"))
        .or_else(|| toml_field("Cargo.toml", "name"))
        .or_else(|| toml_field("src-tauri/Cargo.toml", "name"));
    let version = json_field("package.json", "version")
        .or_else(|| json_field("src-tauri/tauri.conf.json", "version"))
        .or_else(|| toml_field("Cargo.toml", "version"))
        .or_else(|| toml_field("src-tauri/Cargo.toml", "version"));
    (name, version)
}

/// Số phiên bản trong một tên: "ban-dich-rs-0.5.0.zip" → 0.5.0.
fn version_in(name: &str) -> Option<String> {
    let chars: Vec<char> = name.chars().collect();
    let mut best: Option<String> = None;
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == 'v') {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let found: String = chars[start..i].iter().collect::<String>().trim_end_matches('.').to_string();
            if found.contains('.') {
                best = Some(found);
            }
        } else {
            i += 1;
        }
    }
    best
}

/// Bỏ hậu tố phiên bản khỏi tên thư mục: "ban-dich-rs-0.4.1" → "ban-dich-rs".
pub fn base_name(folder: &str) -> String {
    let trimmed = folder.trim();
    let bytes: Vec<char> = trimmed.chars().collect();
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1].is_ascii_digit() || bytes[end - 1] == '.') {
        end -= 1;
    }
    if end == bytes.len() || !bytes[end..].iter().any(|c| c.is_ascii_digit()) || !bytes[end..].contains(&'.') {
        return trimmed.to_string();
    }
    if end > 0 && (bytes[end - 1] == 'v' || bytes[end - 1] == 'V') {
        end -= 1;
    }
    while end > 0 && matches!(bytes[end - 1], '-' | '_' | ' ') {
        end -= 1;
    }
    let base: String = bytes[..end].iter().collect();
    if base.is_empty() {
        trimmed.to_string()
    } else {
        base
    }
}

/// So sánh phiên bản dạng số "0.10.0" > "0.9.3".
fn newer(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |v: &str| -> Vec<u64> { v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().unwrap_or(0)).collect() };
    parts(a).cmp(&parts(b))
}

fn free_name(parent: &Path, name: &str, except: &Path) -> PathBuf {
    let mut candidate = parent.join(name);
    let mut n = 2;
    while candidate.exists() && candidate != except {
        candidate = parent.join(format!("{name} ({n})"));
        n += 1;
    }
    candidate
}

/// Mọi tệp trong thư mục cũ (đường dẫn tương đối dùng '/'), bỏ qua phần được giữ lại.
fn walk(root: &Path, keep: &[String]) -> Vec<String> {
    let mut output = Vec::new();
    let mut stack = vec![PathBuf::new()];
    while let Some(rel) = stack.pop() {
        let Ok(entries) = fs::read_dir(root.join(&rel)) else { continue };
        for entry in entries.flatten() {
            let child = rel.join(entry.file_name());
            let key = child.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
            if keep.contains(&key) || key.ends_with(".DS_Store") {
                continue;
            }
            match entry.file_type() {
                Ok(t) if t.is_dir() => stack.push(child),
                Ok(_) => output.push(key),
                Err(_) => {}
            }
        }
    }
    output.sort();
    output
}

fn locate(zip_path: &Path, folder: &Path) -> Result<(Archive, Plan)> {
    if !folder.is_dir() {
        return Err("Hãy thả vào một thư mục (thư mục chứa bản cũ).".into());
    }
    let folder = fs::canonicalize(folder).map_err(|e| format!("Không mở được thư mục: {e}"))?;
    let parent = folder.parent().ok_or("Không cập nhật được thư mục gốc của ổ đĩa.")?.to_path_buf();
    let archive = read_zip(zip_path)?;
    let (new_name, new_version) = identity(|f| archive.files.get(f).map(|(d, _)| String::from_utf8_lossy(d).into_owned()));
    let (old_name, old_version) = identity(|f| fs::read_to_string(folder.join(f)).ok());
    let zip_name = zip_path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let folder_name = folder.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let new_version = new_version
        .or_else(|| version_in(&zip_name))
        .ok_or("Không tìm thấy số phiên bản trong zip (package.json, tauri.conf.json, Cargo.toml) hay trong tên tệp.")?;
    let old_version = old_version.or_else(|| version_in(&folder_name));

    let mut warnings = Vec::new();
    if old_name.is_none() && old_version.is_none() {
        warnings.push("Thư mục cũ không có package.json/Cargo.toml: có thể đã thả nhầm thư mục.".into());
    }
    if let (Some(a), Some(b)) = (&old_name, &new_name) {
        if a != b {
            warnings.push(format!("Tên dự án khác nhau: thư mục cũ là \"{a}\", zip là \"{b}\"."));
        }
    }
    if let Some(old) = &old_version {
        match newer(&new_version, old) {
            std::cmp::Ordering::Equal => warnings.push(format!("Zip cùng phiên bản {old} với thư mục cũ.")),
            std::cmp::Ordering::Less => warnings.push(format!("Zip ({new_version}) cũ hơn thư mục hiện tại ({old}).")),
            _ => {}
        }
    }

    let keep: Vec<String> = KEEP
        .iter()
        .filter(|k| folder.join(k).exists() && !archive.files.contains_key(**k) && !archive.dirs.contains(**k))
        .map(|k| k.to_string())
        .collect();
    let old_files = walk(&folder, &keep);
    let (mut added, mut changed, mut unchanged) = (0, 0, 0);
    for (rel, (data, _)) in &archive.files {
        match fs::read(folder.join(rel)) {
            Ok(current) if current == *data => unchanged += 1,
            Ok(_) => changed += 1,
            Err(_) => added += 1,
        }
    }
    let removed: Vec<String> = old_files.into_iter().filter(|f| !archive.files.contains_key(f)).collect();

    let base = base_name(&folder_name);
    let target_dir = free_name(&parent, &format!("{base}-{new_version}"), &folder);
    let backup_label = match &old_version {
        Some(v) => format!("{base}-{v}-ban-cu"),
        None => format!("{folder_name}-ban-cu"),
    };
    let backup_dir = free_name(&parent, &backup_label, Path::new(""));
    let plan = Plan {
        name: new_name.unwrap_or(base),
        old_version,
        new_version,
        old_dir: folder,
        target_dir,
        backup_dir,
        added,
        changed,
        unchanged,
        removed,
        kept: keep,
        warnings,
    };
    Ok((archive, plan))
}

/// Xem trước: phiên bản, tên thư mục mới, số tệp thêm/đổi/bỏ, phần giữ lại.
pub fn plan(zip_path: &Path, folder: &Path) -> Result<Plan> {
    locate(zip_path, folder).map(|(_, plan)| plan)
}

fn extract(archive: &Archive, dest: &Path) -> Result<usize> {
    for dir in &archive.dirs {
        fs::create_dir_all(dest.join(dir)).map_err(|e| format!("Không tạo được {dir}: {e}"))?;
    }
    for (rel, (data, _mode)) in &archive.files {
        let path = dest.join(rel);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Không tạo được thư mục cho {rel}: {e}"))?;
        }
        fs::write(&path, data).map_err(|e| format!("Không ghi được {rel}: {e}"))?;
        #[cfg(unix)]
        if let Some(mode) = _mode {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&path, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(archive.files.len())
}

#[cfg(test)]
thread_local! {
    /// Test: làm lần đổi tên thứ n thất bại để kiểm tra hoàn tác.
    static FAIL_AT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static RENAMES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    #[cfg(test)]
    {
        let n = RENAMES.with(|r| {
            if FAIL_AT.with(|f| f.get()) == 0 {
                r.set(0);
            }
            r.set(r.get() + 1);
            r.get()
        });
        // Bước 1: chuyển thư mục giữ lại đầu tiên; 2: đổi tên bản cũ (sau 3 thư mục giữ lại = lần 4); 3: đổi tên bản mới (lần 5).
        let fail = FAIL_AT.with(|f| f.get());
        if fail > 0 && n == [0, 1, 4, 5][fail] {
            RENAMES.with(|r| r.set(0));
            return Err(format!("lỗi giả lập ở bước {fail}"));
        }
    }
    if let Some(parent) = to.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    fs::rename(from, to).map_err(|e| {
        let hint = if cfg!(windows) {
            " Hãy đóng VS Code, cửa sổ dòng lệnh, File Explorer hay app đang mở thư mục này rồi thử lại."
        } else {
            " Hãy đóng các chương trình đang mở thư mục này rồi thử lại."
        };
        format!("Không đổi tên được {} → {}: {e}.{hint}", from.display(), to.display())
    })
}

/// Thực hiện cập nhật. `delete_old`: xóa bản sao lưu sau khi xong.
pub fn apply(zip_path: &Path, folder: &Path, delete_old: bool) -> Result<Outcome> {
    let (archive, plan) = locate(zip_path, folder)?;
    let parent = plan.old_dir.parent().unwrap().to_path_buf();
    let target_name = plan.target_dir.file_name().unwrap().to_string_lossy().into_owned();
    let staging = parent.join(format!(".{target_name}.dang-cap-nhat"));
    if staging.exists() {
        fs::remove_dir_all(&staging).map_err(|e| format!("Không dọn được thư mục tạm của lần trước: {e}"))?;
    }
    let files = match extract(&archive, &staging) {
        Ok(n) => n,
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
    };

    // Từ đây mỗi bước đều ghi lại để hoàn tác nếu bước sau lỗi.
    let mut moved: Vec<String> = Vec::new();
    let undo_keep = |moved: &[String]| {
        for rel in moved.iter().rev() {
            let _ = fs::rename(staging.join(rel), plan.old_dir.join(rel));
        }
    };
    for rel in &plan.kept {
        if let Err(e) = rename(&plan.old_dir.join(rel), &staging.join(rel)) {
            undo_keep(&moved);
            let _ = fs::remove_dir_all(&staging);
            return Err(e);
        }
        moved.push(rel.clone());
    }
    if let Err(e) = rename(&plan.old_dir, &plan.backup_dir) {
        undo_keep(&moved);
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }
    if let Err(e) = rename(&staging, &plan.target_dir) {
        let _ = fs::rename(&plan.backup_dir, &plan.old_dir);
        undo_keep(&moved);
        let _ = fs::remove_dir_all(&staging);
        return Err(e);
    }

    let mut warnings = Vec::new();
    let mut backup_dir = Some(plan.backup_dir.clone());
    if delete_old {
        match fs::remove_dir_all(&plan.backup_dir) {
            Ok(()) => backup_dir = None,
            Err(e) => warnings.push(format!("Đã cập nhật nhưng chưa xóa được bản cũ ({e}); có thể tự xóa {}.", plan.backup_dir.display())),
        }
    }
    Ok(Outcome { target_dir: plan.target_dir, backup_dir, files, warnings })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn make_zip(path: &Path, root: &str, files: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in files {
            zip.start_file(format!("{root}{name}"), options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    fn write(path: &Path, body: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body).unwrap();
    }

    fn old_project(dir: &Path) -> PathBuf {
        let old = dir.join("ban-dich-rs-0.4.1");
        write(&old.join("package.json"), r#"{"name":"ban-dich","version":"0.4.1"}"#);
        write(&old.join("src/a.ts"), "old a");
        write(&old.join("src/same.ts"), "same");
        write(&old.join("src/gone.ts"), "removed in new");
        write(&old.join(".git/HEAD"), "ref: refs/heads/main");
        write(&old.join("node_modules/x/index.js"), "dep");
        write(&old.join("src-tauri/target/debug/app"), "binary");
        old
    }

    #[test]
    fn names_and_versions() {
        assert_eq!(base_name("ban-dich-rs-0.4.1"), "ban-dich-rs");
        assert_eq!(base_name("ban-dich-rs v0.4.1"), "ban-dich-rs");
        assert_eq!(base_name("ban-dich-rs_1.2"), "ban-dich-rs");
        assert_eq!(base_name("ban-dich-rs"), "ban-dich-rs");
        assert_eq!(base_name("app2"), "app2");
        assert_eq!(version_in("ban-dich-rs-0.5.0"), Some("0.5.0".into()));
        assert_eq!(version_in("ban-dich-v1.2.3-final"), Some("1.2.3".into()));
        assert_eq!(version_in("ban-dich-rs"), None);
        assert_eq!(newer("0.10.0", "0.9.3"), std::cmp::Ordering::Greater);
    }

    #[test]
    fn plan_then_apply_keeps_local_folders_and_renames() {
        let dir = tempfile::tempdir().unwrap();
        let old = old_project(dir.path());
        let zip = dir.path().join("ban-dich-rs-0.5.0.zip");
        make_zip(&zip, "ban-dich-rs/", &[
            ("package.json", r#"{"name":"ban-dich","version":"0.5.0"}"#),
            ("src/a.ts", "new a"),
            ("src/same.ts", "same"),
            ("src/b.ts", "added"),
        ]);
        let plan = plan(&zip, &old).unwrap();
        assert_eq!((plan.old_version.as_deref(), plan.new_version.as_str()), (Some("0.4.1"), "0.5.0"));
        assert_eq!((plan.added, plan.changed, plan.unchanged), (1, 2, 1), "{plan:?}");
        assert_eq!(plan.removed, vec!["src/gone.ts"]);
        assert_eq!(plan.kept, vec![".git", "node_modules", "src-tauri/target"]);
        assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
        assert!(plan.target_dir.ends_with("ban-dich-rs-0.5.0"));

        let outcome = apply(&zip, &old, false).unwrap();
        let new = &outcome.target_dir;
        assert_eq!(fs::read_to_string(new.join("src/a.ts")).unwrap(), "new a");
        assert_eq!(fs::read_to_string(new.join("src/b.ts")).unwrap(), "added");
        assert!(!new.join("src/gone.ts").exists());
        assert_eq!(fs::read_to_string(new.join(".git/HEAD")).unwrap(), "ref: refs/heads/main");
        assert!(new.join("node_modules/x/index.js").exists() && new.join("src-tauri/target/debug/app").exists());
        assert!(!old.exists());
        let backup = outcome.backup_dir.unwrap();
        assert!(backup.ends_with("ban-dich-rs-0.4.1-ban-cu"));
        assert_eq!(fs::read_to_string(backup.join("src/gone.ts")).unwrap(), "removed in new");
        assert!(!backup.join(".git").exists(), ".git đã chuyển sang bản mới, không chép đôi");
        assert!(!dir.path().join(".ban-dich-rs-0.5.0.dang-cap-nhat").exists());
    }

    #[test]
    fn delete_old_and_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let old = old_project(dir.path());
        let zip = dir.path().join("other.zip");
        make_zip(&zip, "", &[("package.json", r#"{"name":"khac","version":"0.3.0"}"#), ("x.txt", "x")]);
        let plan = plan(&zip, &old).unwrap();
        assert_eq!(plan.warnings.len(), 2, "{:?}", plan.warnings);
        let outcome = apply(&zip, &old, true).unwrap();
        assert!(outcome.backup_dir.is_none());
        assert!(outcome.target_dir.ends_with("ban-dich-rs-0.3.0"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "chỉ còn zip và thư mục mới");
    }

    #[test]
    fn version_from_zip_name_and_unsafe_or_empty_zip() {
        let dir = tempfile::tempdir().unwrap();
        let old = dir.path().join("du-an");
        write(&old.join("readme.txt"), "a");
        let zip = dir.path().join("du-an-2.1.zip");
        make_zip(&zip, "du-an/", &[("readme.txt", "b")]);
        let plan = plan(&zip, &old).unwrap();
        assert_eq!(plan.new_version, "2.1");
        assert!(plan.target_dir.ends_with("du-an-2.1"));
        assert!(plan.warnings[0].contains("nhầm thư mục"));
        let bad = dir.path().join("bad.zip");
        fs::write(&bad, "not a zip").unwrap();
        assert!(super::plan(&bad, &old).is_err());
        assert!(super::plan(&zip, &old.join("readme.txt")).is_err(), "phải là thư mục");
    }

    #[test]
    fn failure_at_any_step_restores_old_folder() {
        for step in 1..=3 {
            let dir = tempfile::tempdir().unwrap();
            let old = old_project(dir.path());
            let zip = dir.path().join("ban-dich-rs-0.5.0.zip");
            make_zip(&zip, "ban-dich-rs/", &[("package.json", r#"{"name":"ban-dich","version":"0.5.0"}"#), ("src/a.ts", "new")]);
            FAIL_AT.with(|f| f.set(step));
            let result = apply(&zip, &old, false);
            FAIL_AT.with(|f| f.set(0));
            assert!(result.is_err(), "bước {step}");
            assert_eq!(fs::read_to_string(old.join("src/a.ts")).unwrap(), "old a", "bước {step}");
            assert!(old.join(".git/HEAD").exists() && old.join("node_modules/x/index.js").exists() && old.join("src-tauri/target/debug/app").exists());
            let names: Vec<String> = fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
            assert_eq!(names.len(), 2, "không sót thư mục tạm/sao lưu ở bước {step}: {names:?}");
        }
    }
}
