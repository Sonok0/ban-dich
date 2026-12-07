//! Lưu trữ kho thuật ngữ: bộ thuật ngữ, mục thuật ngữ, bộ chọn cho từng tài liệu và bộ mặc định của dự án.

use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::db::{now, Db};
use crate::error::{AppError, Result};
use crate::glossary;
use crate::termbase::{glossary_name, Glossary, Term, PREFERRED, STATUSES};

pub const TERM_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS glossaries (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, grp TEXT NOT NULL DEFAULT '',
    created TEXT NOT NULL, updated TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS terms (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    glossary_id TEXT NOT NULL REFERENCES glossaries(id) ON DELETE CASCADE,
    source TEXT NOT NULL, target TEXT NOT NULL, variants TEXT NOT NULL DEFAULT '[]',
    status TEXT NOT NULL DEFAULT 'preferred', case_sensitive INTEGER NOT NULL DEFAULT 0,
    note TEXT NOT NULL DEFAULT '', review INTEGER NOT NULL DEFAULT 0,
    term_key TEXT NOT NULL, search TEXT NOT NULL DEFAULT '', updated TEXT NOT NULL);
CREATE UNIQUE INDEX IF NOT EXISTS terms_key ON terms(glossary_id, term_key);
CREATE TABLE IF NOT EXISTS job_glossaries (
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    glossary_id TEXT NOT NULL REFERENCES glossaries(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, PRIMARY KEY (job_id, glossary_id));
CREATE TABLE IF NOT EXISTS project_glossaries (
    project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
    glossary_id TEXT NOT NULL REFERENCES glossaries(id) ON DELETE CASCADE,
    position INTEGER NOT NULL, PRIMARY KEY (project_id, glossary_id));
";

const TERM_COLUMNS: &str = "id, glossary_id, source, target, variants, status, case_sensitive, note, review, updated";

/// Chữ để tìm kiếm (viết thường kiểu Unicode: SQLite chỉ không phân biệt hoa thường với chữ ASCII).
fn search_text(term: &Term) -> String {
    format!("{}\n{}\n{}\n{}", term.source, term.target, term.variants.join("\n"), term.note).to_lowercase()
}

/// Khóa chống trùng trong một bộ: thuật ngữ gốc viết thường (hoặc giữ hoa thường nếu phân biệt).
pub fn term_key(term: &Term) -> String {
    if term.case_sensitive {
        format!("={}", term.source)
    } else {
        format!("~{}", term.source.to_lowercase())
    }
}

fn term_from_row(row: &Row) -> rusqlite::Result<Term> {
    let variants: String = row.get(4)?;
    Ok(Term {
        id: row.get(0)?,
        glossary_id: row.get(1)?,
        source: row.get(2)?,
        target: row.get(3)?,
        variants: serde_json::from_str(&variants).unwrap_or_default(),
        status: row.get(5)?,
        case_sensitive: row.get(6)?,
        note: row.get(7)?,
        review: row.get(8)?,
        updated: row.get(9)?,
    })
}

fn missing_glossary() -> AppError {
    AppError::Missing("Không tìm thấy bộ thuật ngữ.".into())
}

fn require_glossary(conn: &Connection, id: &str) -> Result<()> {
    conn.query_row("SELECT 1 FROM glossaries WHERE id = ?1", [id], |_| Ok(()))
        .optional()?
        .ok_or_else(missing_glossary)
}

fn touch(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    conn.execute("UPDATE glossaries SET updated = ?1 WHERE id = ?2", params![now(), id]).map(|_| ())
}

/// Tên chưa dùng: "Nhiếp ảnh", "Nhiếp ảnh (2)", …
fn free_name(conn: &Connection, wanted: &str, except: Option<&str>) -> Result<String> {
    let base = glossary_name(wanted)?;
    let taken = |name: &str| -> rusqlite::Result<bool> {
        conn.query_row(
            "SELECT 1 FROM glossaries WHERE name = ?1 AND id != ?2",
            params![name, except.unwrap_or("")],
            |_| Ok(()),
        )
        .optional()
        .map(|r| r.is_some())
    };
    let mut name = base.clone();
    let mut counter = 2;
    while taken(&name)? {
        name = format!("{base} ({counter})");
        counter += 1;
    }
    Ok(name)
}

fn insert_glossary(conn: &Connection, name: &str, group: &str) -> Result<String> {
    let id = Uuid::new_v4().simple().to_string();
    let name = free_name(conn, name, None)?;
    conn.execute(
        "INSERT INTO glossaries (id, name, grp, created, updated) VALUES (?1, ?2, ?3, ?4, ?4)",
        params![id, name, group.trim(), now()],
    )?;
    Ok(id)
}

/// Thêm hoặc cập nhật một mục theo khóa (gốc + hoa thường). Trả về true nếu là mục mới.
fn upsert_term(tx: &Transaction, glossary_id: &str, term: &Term, overwrite: bool) -> Result<Option<bool>> {
    let key = term_key(term);
    let existing: Option<i64> = tx
        .query_row("SELECT id FROM terms WHERE glossary_id = ?1 AND term_key = ?2", params![glossary_id, key], |r| r.get(0))
        .optional()?;
    match existing {
        Some(_) if !overwrite => Ok(None),
        Some(id) => {
            tx.execute(
                "UPDATE terms SET source = ?1, target = ?2, variants = ?3, status = ?4, case_sensitive = ?5, note = ?6, review = ?7, updated = ?8, search = ?9 WHERE id = ?10",
                params![term.source, term.target, serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into()), term.status, term.case_sensitive, term.note, term.review, now(), search_text(term), id],
            )?;
            Ok(Some(false))
        }
        None => {
            tx.execute(
                "INSERT INTO terms (glossary_id, source, target, variants, status, case_sensitive, note, review, term_key, updated, search) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![glossary_id, term.source, term.target, serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into()), term.status, term.case_sensitive, term.note, term.review, key, now(), search_text(term)],
            )?;
            Ok(Some(true))
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TermQuery {
    pub text: String,
    /// "" = mọi trạng thái.
    pub status: String,
    pub review_only: bool,
    pub offset: i64,
    pub limit: i64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TermPage {
    pub terms: Vec<Term>,
    pub total: i64,
}

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub added: usize,
    pub updated: usize,
    pub skipped: usize,
}

impl Db {
    /// Tạo bảng và chuyển thuật ngữ của bản 0.4 (cột `projects.glossary`) thành bộ thuật ngữ riêng của từng dự án.
    pub(crate) fn migrate_terms(conn: &mut Connection) -> Result<()> {
        conn.execute_batch(TERM_SCHEMA)?;
        let legacy: Vec<(String, String, String)> = conn
            .prepare("SELECT id, name, glossary FROM projects WHERE glossary NOT IN ('', '[]')")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        for (project_id, project_name, json) in legacy {
            let terms: Vec<glossary::Term> = serde_json::from_str(&json).unwrap_or_default();
            let tx = conn.transaction()?;
            if !terms.is_empty() {
                let id = insert_glossary(&tx, &format!("Thuật ngữ – {project_name}").chars().take(80).collect::<String>(), "")?;
                for t in terms {
                    let term = Term { source: t.en, target: t.vi, status: PREFERRED.into(), ..Default::default() };
                    if let Ok(term) = term.normalized() {
                        upsert_term(&tx, &id, &term, true)?;
                    }
                }
                tx.execute("INSERT OR IGNORE INTO project_glossaries (project_id, glossary_id, position) VALUES (?1, ?2, 0)", params![project_id, id])?;
                tx.execute(
                    "INSERT OR IGNORE INTO job_glossaries (job_id, glossary_id, position) SELECT id, ?1, 0 FROM jobs WHERE project_id = ?2",
                    params![id, project_id],
                )?;
            }
            tx.execute("UPDATE projects SET glossary = '[]' WHERE id = ?1", [project_id])?;
            tx.commit()?;
        }
        Ok(())
    }

    pub fn list_glossaries(&self) -> Result<Vec<Glossary>> {
        let conn = self.lock();
        let rows = conn
            .prepare(
                "SELECT g.id, g.name, g.grp, g.updated, \
                 (SELECT COUNT(*) FROM terms t WHERE t.glossary_id = g.id), \
                 (SELECT COUNT(*) FROM terms t WHERE t.glossary_id = g.id AND t.review = 1) \
                 FROM glossaries g ORDER BY g.grp COLLATE NOCASE, g.name COLLATE NOCASE",
            )?
            .query_map([], |r| {
                Ok(Glossary { id: r.get(0)?, name: r.get(1)?, group: r.get(2)?, updated: r.get(3)?, count: r.get(4)?, review: r.get(5)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn create_glossary(&self, name: &str, group: &str) -> Result<String> {
        let conn = self.lock();
        insert_glossary(&conn, name, group)
    }

    pub fn update_glossary(&self, id: &str, name: &str, group: &str) -> Result<()> {
        let conn = self.lock();
        require_glossary(&conn, id)?;
        let name = free_name(&conn, name, Some(id))?;
        conn.execute("UPDATE glossaries SET name = ?1, grp = ?2, updated = ?3 WHERE id = ?4", params![name, group.trim(), now(), id])?;
        Ok(())
    }

    pub fn delete_glossary(&self, id: &str) -> Result<()> {
        let changed = self.lock().execute("DELETE FROM glossaries WHERE id = ?1", [id])?;
        if changed == 0 {
            return Err(missing_glossary());
        }
        Ok(())
    }

    pub fn query_terms(&self, glossary_id: &str, query: &TermQuery) -> Result<TermPage> {
        let conn = self.lock();
        require_glossary(&conn, glossary_id)?;
        let pattern = format!("%{}%", query.text.trim().to_lowercase().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let filter = "glossary_id = ?1 AND (?2 = '%%' OR search LIKE ?2 ESCAPE '\\') AND (?3 = '' OR status = ?3) AND (?4 = 0 OR review = 1)";
        let total: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM terms WHERE {filter}"),
            params![glossary_id, pattern, query.status, query.review_only],
            |r| r.get(0),
        )?;
        let limit = if query.limit <= 0 { 200 } else { query.limit.min(2000) };
        let terms = conn
            .prepare(&format!("SELECT {TERM_COLUMNS} FROM terms WHERE {filter} ORDER BY source COLLATE NOCASE LIMIT ?5 OFFSET ?6"))?
            .query_map(params![glossary_id, pattern, query.status, query.review_only, limit, query.offset.max(0)], term_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(TermPage { terms, total })
    }

    pub fn all_terms(&self, glossary_id: &str) -> Result<Vec<Term>> {
        let conn = self.lock();
        require_glossary(&conn, glossary_id)?;
        let terms = conn
            .prepare(&format!("SELECT {TERM_COLUMNS} FROM terms WHERE glossary_id = ?1 ORDER BY source COLLATE NOCASE"))?
            .query_map([glossary_id], term_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(terms)
    }

    /// Thêm (id = 0) hoặc sửa một mục.
    pub fn save_term(&self, term: Term) -> Result<Term> {
        let term = term.normalized()?;
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        require_glossary(&tx, &term.glossary_id)?;
        let key = term_key(&term);
        let clash: Option<i64> = tx
            .query_row(
                "SELECT id FROM terms WHERE glossary_id = ?1 AND term_key = ?2 AND id != ?3",
                params![term.glossary_id, key, term.id],
                |r| r.get(0),
            )
            .optional()?;
        if clash.is_some() {
            return Err(AppError::Conflict(format!("Bộ này đã có thuật ngữ \"{}\".", term.source)));
        }
        let id = if term.id == 0 {
            tx.execute(
                "INSERT INTO terms (glossary_id, source, target, variants, status, case_sensitive, note, review, term_key, updated, search) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                params![term.glossary_id, term.source, term.target, serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into()), term.status, term.case_sensitive, term.note, term.review, key, now(), search_text(&term)],
            )?;
            tx.last_insert_rowid()
        } else {
            let changed = tx.execute(
                "UPDATE terms SET source = ?1, target = ?2, variants = ?3, status = ?4, case_sensitive = ?5, note = ?6, review = ?7, \
                 term_key = ?8, updated = ?9, search = ?12 WHERE id = ?10 AND glossary_id = ?11",
                params![term.source, term.target, serde_json::to_string(&term.variants).unwrap_or_else(|_| "[]".into()), term.status, term.case_sensitive, term.note, term.review, key, now(), term.id, term.glossary_id, search_text(&term)],
            )?;
            if changed == 0 {
                return Err(AppError::Missing("Không tìm thấy thuật ngữ.".into()));
            }
            term.id
        };
        touch(&tx, &term.glossary_id)?;
        let saved = tx.query_row(&format!("SELECT {TERM_COLUMNS} FROM terms WHERE id = ?1"), [id], term_from_row)?;
        tx.commit()?;
        Ok(saved)
    }

    pub fn delete_terms(&self, glossary_id: &str, ids: &[i64]) -> Result<usize> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut count = 0;
        for id in ids {
            count += tx.execute("DELETE FROM terms WHERE id = ?1 AND glossary_id = ?2", params![id, glossary_id])?;
        }
        touch(&tx, glossary_id)?;
        tx.commit()?;
        Ok(count)
    }

    /// Đổi trạng thái hoặc bỏ cờ "cần xem lại" cho nhiều mục.
    pub fn update_terms(&self, glossary_id: &str, ids: &[i64], status: Option<&str>, reviewed: bool) -> Result<usize> {
        if let Some(status) = status {
            if !STATUSES.contains(&status) {
                return Err(AppError::Invalid(format!("Trạng thái không hợp lệ: {status}")));
            }
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut count = 0;
        for id in ids {
            if let Some(status) = status {
                count += tx.execute("UPDATE terms SET status = ?1, updated = ?2 WHERE id = ?3 AND glossary_id = ?4", params![status, now(), id, glossary_id])?;
            }
            if reviewed {
                count += tx.execute("UPDATE terms SET review = 0, updated = ?1 WHERE id = ?2 AND glossary_id = ?3", params![now(), id, glossary_id])?;
            }
        }
        touch(&tx, glossary_id)?;
        tx.commit()?;
        Ok(count)
    }

    /// Ghi các mục đã nhập. `overwrite`: mục trùng thì thay bằng bản mới; không thì giữ bản cũ.
    pub fn import_terms(&self, glossary_id: &str, terms: &[Term], overwrite: bool) -> Result<ImportResult> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        require_glossary(&tx, glossary_id)?;
        let mut result = ImportResult::default();
        for term in terms {
            let term = term.clone().normalized()?;
            match upsert_term(&tx, glossary_id, &term, overwrite)? {
                Some(true) => result.added += 1,
                Some(false) => result.updated += 1,
                None => result.skipped += 1,
            }
        }
        touch(&tx, glossary_id)?;
        tx.commit()?;
        Ok(result)
    }

    // ---------- Chọn bộ cho tài liệu / dự án ----------

    pub fn job_glossaries(&self, job_id: &str) -> Result<Vec<String>> {
        let conn = self.lock();
        let ids = conn
            .prepare("SELECT glossary_id FROM job_glossaries WHERE job_id = ?1 ORDER BY position")?
            .query_map([job_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    pub fn set_job_glossaries(&self, job_id: &str, ids: &[String]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        tx.query_row("SELECT 1 FROM jobs WHERE id = ?1", [job_id], |_| Ok(()))
            .optional()?
            .ok_or_else(|| AppError::Missing("Không tìm thấy tài liệu.".into()))?;
        tx.execute("DELETE FROM job_glossaries WHERE job_id = ?1", [job_id])?;
        for (position, id) in ids.iter().enumerate() {
            require_glossary(&tx, id)?;
            tx.execute("INSERT OR IGNORE INTO job_glossaries (job_id, glossary_id, position) VALUES (?1, ?2, ?3)", params![job_id, id, position as i64])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn project_glossaries(&self, project_id: &str) -> Result<Vec<String>> {
        let conn = self.lock();
        let ids = conn
            .prepare("SELECT glossary_id FROM project_glossaries WHERE project_id = ?1 ORDER BY position")?
            .query_map([project_id], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    pub(crate) fn set_project_glossaries_tx(tx: &Transaction, project_id: &str, ids: &[String]) -> Result<()> {
        tx.execute("DELETE FROM project_glossaries WHERE project_id = ?1", [project_id])?;
        for (position, id) in ids.iter().enumerate() {
            require_glossary(tx, id)?;
            tx.execute(
                "INSERT OR IGNORE INTO project_glossaries (project_id, glossary_id, position) VALUES (?1, ?2, ?3)",
                params![project_id, id, position as i64],
            )?;
        }
        Ok(())
    }

    /// Tài liệu mới nhận các bộ mặc định của dự án.
    pub(crate) fn apply_project_glossaries_tx(tx: &Transaction, job_id: &str, project_id: &str) -> Result<()> {
        tx.execute(
            "INSERT OR IGNORE INTO job_glossaries (job_id, glossary_id, position) \
             SELECT ?1, glossary_id, position FROM project_glossaries WHERE project_id = ?2",
            params![job_id, project_id],
        )?;
        Ok(())
    }

    /// Mọi mục của các bộ tài liệu đang dùng, theo thứ tự ưu tiên của bộ.
    pub fn terms_for_job(&self, job_id: &str) -> Result<Vec<Term>> {
        let conn = self.lock();
        let terms = conn
            .prepare(&format!(
                "SELECT {} FROM terms t JOIN job_glossaries j ON j.glossary_id = t.glossary_id \
                 WHERE j.job_id = ?1 ORDER BY j.position, t.id",
                TERM_COLUMNS.split(", ").map(|c| format!("t.{c}")).collect::<Vec<_>>().join(", ")
            ))?
            .query_map([job_id], term_from_row)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(terms)
    }

    /// Tạo bộ mới kèm các mục (dùng khi nhập dự án .bandich). Trả về mã bộ.
    pub fn create_glossary_with_terms(&self, name: &str, group: &str, terms: &[Term]) -> Result<String> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let id = insert_glossary(&tx, name, group)?;
        for term in terms {
            if let Ok(term) = term.clone().normalized() {
                upsert_term(&tx, &id, &term, true)?;
            }
        }
        tx.commit()?;
        Ok(id)
    }

    pub fn glossary(&self, id: &str) -> Result<Glossary> {
        self.list_glossaries()?.into_iter().find(|g| g.id == id).ok_or_else(missing_glossary)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DEFAULT_PROJECT;
    use crate::termbase::REFERENCE;

    #[test]
    fn legacy_project_terms_become_a_linked_glossary() {
        let dir = tempfile::tempdir().unwrap();
        {
            let db = Db::open(dir.path()).unwrap();
            db.create_job("a.pdf", "en", "vi", b"%PDF-1.7", DEFAULT_PROJECT).unwrap();
            // Dữ liệu kiểu 0.4: thuật ngữ nằm trong cột projects.glossary.
            db.lock()
                .execute("UPDATE projects SET glossary = ?1 WHERE id = ?2", params![r#"[{"en":"seal","vi":"gioăng"}]"#, DEFAULT_PROJECT])
                .unwrap();
        }
        let db = Db::open(dir.path()).unwrap();
        let glossaries = db.list_glossaries().unwrap();
        assert_eq!((glossaries.len(), glossaries[0].name.as_str(), glossaries[0].count), (1, "Thuật ngữ – Tài liệu chung", 1));
        assert_eq!(db.guide(DEFAULT_PROJECT).unwrap().glossaries, vec![glossaries[0].id.clone()]);
        let job = db.list_jobs(None).unwrap().remove(0);
        assert_eq!(db.terms_for_job(&job.id).unwrap()[0].target, "gioăng");
        // Mở lại lần nữa không tạo bộ trùng.
        drop(db);
        assert_eq!(Db::open(dir.path()).unwrap().list_glossaries().unwrap().len(), 1);
    }

    #[test]
    fn terms_crud_search_import_and_job_order() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path()).unwrap();
        let photo = db.create_glossary("Nhiếp ảnh", "Sách").unwrap();
        assert_ne!(db.create_glossary("Nhiếp ảnh", "").unwrap(), photo);
        assert!(db.list_glossaries().unwrap().iter().any(|g| g.name == "Nhiếp ảnh (2)"));
        let saved = db.save_term(Term { glossary_id: photo.clone(), source: "Aperture".into(), target: "Khẩu độ".into(), ..Default::default() }).unwrap();
        assert!(saved.id > 0);
        assert!(db.save_term(Term { glossary_id: photo.clone(), source: "aperture".into(), target: "x".into(), ..Default::default() }).is_err());
        let import = vec![
            Term { source: "Aperture".into(), target: "Độ mở".into(), ..Default::default() },
            Term { source: "Stop".into(), target: "Nấc sáng".into(), status: REFERENCE.into(), review: true, ..Default::default() },
        ];
        assert_eq!(db.import_terms(&photo, &import, false).unwrap(), ImportResult { added: 1, updated: 0, skipped: 1 });
        assert_eq!(db.import_terms(&photo, &import, true).unwrap(), ImportResult { added: 0, updated: 2, skipped: 0 });
        let page = db.query_terms(&photo, &TermQuery { text: "độ".into(), ..Default::default() }).unwrap();
        assert_eq!((page.total, page.terms[0].target.as_str()), (1, "Độ mở"));
        let review = db.query_terms(&photo, &TermQuery { review_only: true, ..Default::default() }).unwrap();
        assert_eq!(review.total, 1);
        db.update_terms(&photo, &[review.terms[0].id], None, true).unwrap();
        assert_eq!(db.glossary(&photo).unwrap().review, 0);

        let other = db.create_glossary_with_terms("Chung", "", &[Term { source: "aperture".into(), target: "Lỗ mở".into(), ..Default::default() }]).unwrap();
        let job = db.create_job("a.pdf", "en", "vi", b"%PDF-1.7", DEFAULT_PROJECT).unwrap();
        db.set_job_glossaries(&job.id, &[other.clone(), photo.clone()]).unwrap();
        let terms = db.terms_for_job(&job.id).unwrap();
        assert_eq!(terms[0].target, "Lỗ mở", "bộ đứng trước ưu tiên");
        db.delete_glossary(&other).unwrap();
        assert_eq!(db.job_glossaries(&job.id).unwrap(), vec![photo]);
    }
}
