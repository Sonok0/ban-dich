//! Lưu trữ SQLite. Khác bản Python: mỗi khối là một dòng trong bảng `blocks`, nên
//! cập nhật một lô dịch không phải ghi lại cả tài liệu.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use uuid::Uuid;

use crate::error::{missing_block, missing_job, missing_project, AppError, Result};
use crate::glossary::{self, Guide};
use crate::model::*;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS projects (
    id TEXT PRIMARY KEY, name TEXT NOT NULL, created TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY, project_id TEXT NOT NULL REFERENCES projects(id),
    name TEXT NOT NULL, source TEXT NOT NULL, target TEXT NOT NULL, created TEXT NOT NULL,
    status TEXT NOT NULL, pages INTEGER NOT NULL DEFAULT 0, error TEXT NOT NULL DEFAULT '',
    legacy_id TEXT UNIQUE);
CREATE INDEX IF NOT EXISTS jobs_project ON jobs(project_id);
CREATE TABLE IF NOT EXISTS blocks (
    job_id TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE, id INTEGER NOT NULL,
    page INTEGER NOT NULL, kind TEXT NOT NULL, source TEXT NOT NULL, fixed INTEGER NOT NULL,
    tbl INTEGER, row INTEGER, col INTEGER, marker TEXT, context TEXT NOT NULL DEFAULT '',
    grp INTEGER NOT NULL, state TEXT NOT NULL, machine TEXT, edited TEXT,
    revision INTEGER NOT NULL DEFAULT 0, warning TEXT NOT NULL DEFAULT '',
    retry_error TEXT NOT NULL DEFAULT '', retrying INTEGER NOT NULL DEFAULT 0,
    candidate TEXT, ignored INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (job_id, id));
";

/// Cột thêm sau bản 0.2.0: thêm vào cơ sở dữ liệu cũ nếu thiếu.
const MIGRATIONS: &[(&str, &str, &str)] = &[
    ("jobs", "tokens_in", "INTEGER NOT NULL DEFAULT 0"),
    ("jobs", "tokens_out", "INTEGER NOT NULL DEFAULT 0"),
    ("jobs", "cost", "REAL NOT NULL DEFAULT 0"),
    ("jobs", "estimate", "REAL NOT NULL DEFAULT 0"),
    ("jobs", "confirmed", "INTEGER NOT NULL DEFAULT 0"),
    ("blocks", "layout", "TEXT NOT NULL DEFAULT '{}'"),
    ("blocks", "spans", "TEXT"),
    ("blocks", "candidate_spans", "TEXT"),
    ("projects", "instructions", "TEXT NOT NULL DEFAULT ''"),
    ("projects", "glossary", "TEXT NOT NULL DEFAULT '[]'"),
    ("jobs", "skip", "TEXT NOT NULL DEFAULT '[]'"),
];

const BLOCK_COLUMNS: &str = "id, page, kind, source, fixed, tbl, row, col, marker, context, grp, state, \
     machine, edited, revision, warning, retry_error, retrying, candidate, ignored, layout, spans, candidate_spans";

/// Điều kiện SQL tương đương `Block::missing()`.
/// Khối thiếu bản dịch; khớp `Block::missing`: khối bỏ qua không tính, khối chỉ chứa phần câu
/// nối từ trang trước (`cont` và tối đa một câu) không cần bản dịch riêng.
const MISSING: &str = "(ignored = 0 AND ((kind = 'unreadable') OR \
     (fixed = 0 AND TRIM(COALESCE(edited, machine, '')) = '' \
      AND NOT (COALESCE(json_extract(layout, '$.cont'), 0) = 1 AND COALESCE(json_array_length(layout, '$.sentences'), 0) <= 1))))";

const JOB_SUMMARY: &str = "SELECT j.id, j.project_id, j.name, j.source, j.target, j.created, j.status, j.pages, j.error, j.cost, j.estimate, \
     (SELECT COUNT(*) FROM blocks b WHERE b.job_id = j.id), \
     (SELECT COUNT(*) FROM blocks b WHERE b.job_id = j.id AND b.state != 'pending'), \
     (SELECT COUNT(*) FROM blocks b WHERE b.job_id = j.id AND (MISSING_CLAUSE OR ((warning != '' OR retry_error != '') AND ignored = 0))) \
     FROM jobs j";

pub const MAX_PDF: usize = 40 * 1024 * 1024;

pub fn now() -> String {
    Utc::now().to_rfc3339()
}

pub struct Db {
    conn: Mutex<Connection>,
    dir: PathBuf,
}

fn json_column<T: serde::de::DeserializeOwned + Default>(row: &Row, index: usize) -> rusqlite::Result<T> {
    let text: Option<String> = row.get(index)?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
}

fn to_json<T: serde::Serialize>(value: &T) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into())
}

fn block_from_row(row: &Row) -> rusqlite::Result<Block> {
    Ok(Block {
        id: row.get(0)?,
        page: row.get(1)?,
        kind: row.get(2)?,
        source: row.get(3)?,
        fixed: row.get(4)?,
        table: row.get(5)?,
        row: row.get(6)?,
        col: row.get(7)?,
        marker: row.get(8)?,
        context: row.get(9)?,
        group: row.get(10)?,
        state: row.get(11)?,
        machine: row.get(12)?,
        edited: row.get(13)?,
        revision: row.get(14)?,
        warning: row.get(15)?,
        retry_error: row.get(16)?,
        retrying: row.get(17)?,
        candidate: row.get(18)?,
        ignored: row.get(19)?,
        layout: json_column(row, 20)?,
        spans: json_column(row, 21)?,
        candidate_spans: json_column(row, 22)?,
    })
}

fn summary_from_row(row: &Row) -> rusqlite::Result<JobSummary> {
    Ok(JobSummary {
        id: row.get(0)?,
        project_id: row.get(1)?,
        name: row.get(2)?,
        source: row.get(3)?,
        target: row.get(4)?,
        created: row.get(5)?,
        status: row.get(6)?,
        pages: row.get(7)?,
        error: row.get(8)?,
        cost: row.get(9)?,
        estimate: row.get(10)?,
        total: row.get(11)?,
        done: row.get(12)?,
        attention: row.get(13)?,
    })
}

fn write_block(tx: &Transaction, job_id: &str, b: &Block) -> rusqlite::Result<()> {
    tx.execute(
        &format!("INSERT OR REPLACE INTO blocks (job_id, {BLOCK_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24)"),
        params![
            job_id, b.id, b.page, b.kind, b.source, b.fixed, b.table, b.row, b.col, b.marker, b.context,
            b.group, b.state, b.machine, b.edited, b.revision, b.warning, b.retry_error, b.retrying,
            b.candidate, b.ignored, to_json(&b.layout), b.spans.as_ref().map(to_json), b.candidate_spans.as_ref().map(to_json)
        ],
    )?;
    Ok(())
}

fn read_block(tx: &Connection, job_id: &str, block_id: i64) -> Result<Block> {
    tx.query_row(
        &format!("SELECT {BLOCK_COLUMNS} FROM blocks WHERE job_id = ?1 AND id = ?2"),
        params![job_id, block_id],
        block_from_row,
    )
    .optional()?
    .ok_or_else(missing_block)
}

fn job_status(conn: &Connection, job_id: &str) -> Result<String> {
    conn.query_row("SELECT status FROM jobs WHERE id = ?1", [job_id], |r| r.get(0))
        .optional()?
        .ok_or_else(missing_job)
}

fn require_project(conn: &Connection, project_id: &str) -> Result<()> {
    let found: Option<i64> = conn
        .query_row("SELECT 1 FROM projects WHERE id = ?1", [project_id], |r| r.get(0))
        .optional()?;
    found.map(|_| ()).ok_or_else(missing_project)
}

fn project_name(value: &str) -> Result<String> {
    let name = value.trim();
    let count = name.chars().count();
    if !(1..=80).contains(&count) {
        return Err(AppError::Invalid("Tên dự án phải có từ 1 đến 80 ký tự.".into()));
    }
    Ok(name.to_string())
}

impl Db {
    pub fn open(dir: &Path) -> Result<Db> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("ban-dich.sqlite3"))?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(SCHEMA)?;
        for (table, column, declaration) in MIGRATIONS {
            let exists = conn
                .prepare(&format!("PRAGMA table_info({table})"))?
                .query_map([], |r| r.get::<_, String>(1))?
                .flatten()
                .any(|c| c == *column);
            if !exists {
                conn.execute(&format!("ALTER TABLE {table} ADD COLUMN {column} {declaration}"), [])?;
            }
        }
        conn.execute(
            "INSERT OR IGNORE INTO projects (id, name, created) VALUES (?1, ?2, ?3)",
            params![DEFAULT_PROJECT, "Tài liệu chung", now()],
        )?;
        let mut conn = conn;
        Db::migrate_terms(&mut conn)?;
        Ok(Db { conn: Mutex::new(conn), dir: dir.to_path_buf() })
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        // Mutex chỉ bị "poison" khi một luồng panic giữa chừng; giao dịch SQLite đã tự rollback.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn source_path(&self, job_id: &str) -> PathBuf {
        self.dir.join(format!("{job_id}.pdf"))
    }

    // ---------- Dự án ----------

    pub fn projects(&self) -> Result<Vec<Project>> {
        let conn = self.lock();
        let mut stmt = conn.prepare(
            "SELECT p.id, p.name, p.created, COUNT(j.id) FROM projects p LEFT JOIN jobs j ON j.project_id = p.id \
             GROUP BY p.id ORDER BY p.id != ?1, p.created DESC",
        )?;
        let rows = stmt.query_map([DEFAULT_PROJECT], |r| {
            Ok(Project { id: r.get(0)?, name: r.get(1)?, created: r.get(2)?, document_count: r.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn project(&self, project_id: &str) -> Result<Project> {
        self.projects()?.into_iter().find(|p| p.id == project_id).ok_or_else(missing_project)
    }

    pub fn create_project(&self, name: &str) -> Result<Project> {
        let id = Uuid::new_v4().simple().to_string();
        self.lock().execute("INSERT INTO projects (id, name, created) VALUES (?1, ?2, ?3)", params![id, project_name(name)?, now()])?;
        self.project(&id)
    }

    pub fn rename_project(&self, project_id: &str, name: &str) -> Result<Project> {
        let changed = self
            .lock()
            .execute("UPDATE projects SET name = ?1 WHERE id = ?2", params![project_name(name)?, project_id])?;
        if changed == 0 {
            return Err(missing_project());
        }
        self.project(project_id)
    }

    pub fn delete_project(&self, project_id: &str) -> Result<()> {
        if project_id == DEFAULT_PROJECT {
            return Err(AppError::Conflict("Không thể xóa dự án mặc định.".into()));
        }
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        require_project(&tx, project_id)?;
        let used: Option<i64> =
            tx.query_row("SELECT 1 FROM jobs WHERE project_id = ?1 LIMIT 1", [project_id], |r| r.get(0)).optional()?;
        if used.is_some() {
            return Err(AppError::Conflict("Chuyển tài liệu sang dự án khác trước khi xóa.".into()));
        }
        tx.execute("DELETE FROM projects WHERE id = ?1", [project_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Hướng dẫn dịch và các bộ thuật ngữ mặc định của dự án.
    pub fn guide(&self, project_id: &str) -> Result<Guide> {
        let instructions: String = {
            let conn = self.lock();
            conn.query_row("SELECT instructions FROM projects WHERE id = ?1", [project_id], |r| r.get(0))
                .optional()?
                .ok_or_else(missing_project)?
        };
        Ok(Guide { instructions, glossaries: self.project_glossaries(project_id)?, terms: Vec::new() })
    }

    pub fn save_guide(&self, project_id: &str, guide: Guide) -> Result<Guide> {
        let guide = glossary::normalize(guide)?;
        {
            let mut conn = self.lock();
            let tx = conn.transaction()?;
            let changed = tx.execute("UPDATE projects SET instructions = ?1 WHERE id = ?2", params![guide.instructions, project_id])?;
            if changed == 0 {
                return Err(missing_project());
            }
            Db::set_project_glossaries_tx(&tx, project_id, &guide.glossaries)?;
            tx.commit()?;
        }
        self.guide(project_id)
    }

    pub fn guide_for_job(&self, job_id: &str) -> Result<Guide> {
        let project: String = self
            .lock()
            .query_row("SELECT project_id FROM jobs WHERE id = ?1", [job_id], |r| r.get(0))
            .optional()?
            .ok_or_else(missing_job)?;
        self.guide(&project)
    }

    // ---------- Tài liệu ----------

    pub fn list_jobs(&self, project_id: Option<&str>) -> Result<Vec<JobSummary>> {
        let conn = self.lock();
        let base = JOB_SUMMARY.replace("MISSING_CLAUSE", MISSING);
        let rows = match project_id {
            Some(pid) => {
                require_project(&conn, pid)?;
                let mut stmt = conn.prepare(&format!("{base} WHERE j.project_id = ?1 ORDER BY j.created DESC"))?;
                let rows = stmt.query_map([pid], summary_from_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
            None => {
                let mut stmt = conn.prepare(&format!("{base} ORDER BY j.created DESC"))?;
                let rows = stmt.query_map([], summary_from_row)?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            }
        };
        Ok(rows)
    }

    pub fn summary(&self, job_id: &str) -> Result<JobSummary> {
        let conn = self.lock();
        let base = JOB_SUMMARY.replace("MISSING_CLAUSE", MISSING);
        conn.query_row(&format!("{base} WHERE j.id = ?1"), [job_id], summary_from_row)
            .optional()?
            .ok_or_else(missing_job)
    }

    pub fn get_job(&self, job_id: &str) -> Result<Job> {
        let conn = self.lock();
        let mut job = conn
            .query_row(
                "SELECT id, project_id, name, source, target, created, status, pages, error, tokens_in, tokens_out, cost, estimate \
                 FROM jobs WHERE id = ?1",
                [job_id],
                |r| {
                    Ok(Job {
                        id: r.get(0)?,
                        project_id: r.get(1)?,
                        name: r.get(2)?,
                        source: r.get(3)?,
                        target: r.get(4)?,
                        created: r.get(5)?,
                        status: r.get(6)?,
                        pages: r.get(7)?,
                        error: r.get(8)?,
                        tokens_in: r.get(9)?,
                        tokens_out: r.get(10)?,
                        cost: r.get(11)?,
                        estimate: r.get(12)?,
                        blocks: Vec::new(),
                    })
                },
            )
            .optional()?
            .ok_or_else(missing_job)?;
        let mut stmt = conn.prepare(&format!("SELECT {BLOCK_COLUMNS} FROM blocks WHERE job_id = ?1 ORDER BY id"))?;
        job.blocks = stmt.query_map([job_id], block_from_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(job)
    }

    pub fn create_job(&self, name: &str, source: &str, target: &str, data: &[u8], project_id: &str) -> Result<JobSummary> {
        let id = Uuid::new_v4().simple().to_string();
        let path = self.source_path(&id);
        std::fs::write(&path, data)?;
        let result = (|| -> Result<()> {
            let mut conn = self.lock();
            let tx = conn.transaction()?;
            require_project(&tx, project_id)?;
            tx.execute(
                "INSERT INTO jobs (id, project_id, name, source, target, created, status) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![id, project_id, name, source, target, now(), QUEUED],
            )?;
            Db::apply_project_glossaries_tx(&tx, &id, project_id)?;
            tx.commit()?;
            Ok(())
        })();
        if let Err(error) = result {
            let _ = std::fs::remove_file(&path);
            return Err(error);
        }
        self.summary(&id)
    }

    pub fn skip_regions(&self, job_id: &str) -> Result<Vec<crate::model::SkipRegion>> {
        let json: String = self
            .lock()
            .query_row("SELECT skip FROM jobs WHERE id = ?1", [job_id], |r| r.get(0))
            .optional()?
            .ok_or_else(missing_job)?;
        Ok(serde_json::from_str(&json).unwrap_or_default())
    }

    pub fn set_skip_regions(&self, job_id: &str, regions: &[crate::model::SkipRegion]) -> Result<()> {
        let json = serde_json::to_string(regions).map_err(|e| AppError::Other(e.to_string()))?;
        if self.lock().execute("UPDATE jobs SET skip = ?1 WHERE id = ?2", params![json, job_id])? == 0 {
            return Err(missing_job());
        }
        Ok(())
    }

    pub fn set_status(&self, job_id: &str, status: &str, error: &str) -> Result<()> {
        let changed = self
            .lock()
            .execute("UPDATE jobs SET status = ?1, error = ?2 WHERE id = ?3", params![status, error, job_id])?;
        if changed == 0 {
            return Err(missing_job());
        }
        Ok(())
    }

    /// Chuyển trạng thái chỉ khi trạng thái hiện tại thỏa `allowed`. Trả về trạng thái cũ.
    pub fn transition(&self, job_id: &str, allowed: impl Fn(&str) -> Result<()>, status: &str) -> Result<String> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let current = job_status(&tx, job_id)?;
        allowed(&current)?;
        tx.execute("UPDATE jobs SET status = ?1, error = '' WHERE id = ?2", params![status, job_id])?;
        tx.commit()?;
        Ok(current)
    }

    pub fn set_extracted(&self, job_id: &str, pages: i64, blocks: &[Block]) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        job_status(&tx, job_id)?;
        tx.execute("DELETE FROM blocks WHERE job_id = ?1", [job_id])?;
        for block in blocks {
            write_block(&tx, job_id, block)?;
        }
        tx.execute("UPDATE jobs SET pages = ?1 WHERE id = ?2", params![pages, job_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Đọc – sửa – ghi một khối trong cùng giao dịch.
    pub fn update_block(&self, job_id: &str, block_id: i64, change: impl FnOnce(&mut Block) -> Result<()>) -> Result<Block> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let mut block = read_block(&tx, job_id, block_id)?;
        change(&mut block)?;
        write_block(&tx, job_id, &block)?;
        tx.commit()?;
        Ok(block)
    }

    /// Cập nhật nhiều khối cùng lúc (kết quả một lô dịch). Khối đã bị xóa thì bỏ qua.
    pub fn update_blocks(&self, job_id: &str, ids: &[i64], mut change: impl FnMut(&mut Block)) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for &id in ids {
            match read_block(&tx, job_id, id) {
                Ok(mut block) => {
                    change(&mut block);
                    write_block(&tx, job_id, &block)?;
                }
                Err(AppError::Missing(_)) => {}
                Err(e) => return Err(e),
            }
        }
        tx.commit()?;
        Ok(())
    }


    /// Kết thúc lượt dịch: ready nếu đủ, partial nếu còn thiếu. Không đè trạng thái lỗi.
    pub fn finish(&self, job_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let status = job_status(&tx, job_id)?;
        if status != ERROR {
            let missing: i64 = tx.query_row(
                &format!("SELECT COUNT(*) FROM blocks WHERE job_id = ?1 AND {MISSING}"),
                [job_id],
                |r| r.get(0),
            )?;
            let next = if missing > 0 { PARTIAL } else { READY };
            tx.execute("UPDATE jobs SET status = ?1 WHERE id = ?2", params![next, job_id])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Cộng token và chi phí của một lượt gọi API; trả về tổng chi phí mới.
    pub fn add_usage(&self, job_id: &str, usage: &Usage, cost: f64) -> Result<f64> {
        let conn = self.lock();
        conn.execute(
            "UPDATE jobs SET tokens_in = tokens_in + ?1, tokens_out = tokens_out + ?2, cost = cost + ?3 WHERE id = ?4",
            params![usage.cached + usage.uncached, usage.output, cost, job_id],
        )?;
        conn.query_row("SELECT cost FROM jobs WHERE id = ?1", [job_id], |r| r.get(0)).optional()?.ok_or_else(missing_job)
    }

    pub fn set_estimate(&self, job_id: &str, estimate: f64) -> Result<()> {
        self.lock().execute("UPDATE jobs SET estimate = ?1 WHERE id = ?2", params![estimate, job_id])?;
        Ok(())
    }

    pub fn confirmed(&self, job_id: &str) -> Result<bool> {
        self.lock().query_row("SELECT confirmed FROM jobs WHERE id = ?1", [job_id], |r| r.get(0)).optional()?.ok_or_else(missing_job)
    }

    pub fn confirm(&self, job_id: &str) -> Result<()> {
        self.lock().execute("UPDATE jobs SET confirmed = 1 WHERE id = ?1", [job_id])?;
        Ok(())
    }

    pub fn move_job(&self, job_id: &str, project_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        require_project(&tx, project_id)?;
        if tx.execute("UPDATE jobs SET project_id = ?1 WHERE id = ?2", params![project_id, job_id])? == 0 {
            return Err(missing_job());
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_job(&self, job_id: &str) -> Result<()> {
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        let status = job_status(&tx, job_id)?;
        let retrying: i64 =
            tx.query_row("SELECT COUNT(*) FROM blocks WHERE job_id = ?1 AND retrying = 1", [job_id], |r| r.get(0))?;
        if is_active(&status) || retrying > 0 {
            return Err(AppError::Conflict("Hãy đợi tác vụ hiện tại kết thúc trước khi xóa.".into()));
        }
        tx.execute("DELETE FROM blocks WHERE job_id = ?1", [job_id])?;
        tx.execute("DELETE FROM jobs WHERE id = ?1", [job_id])?;
        tx.commit()?;
        drop(conn);
        // Xóa tệp sau khi đã xóa bản ghi: nếu tệp đang bị khóa, dữ liệu vẫn nhất quán.
        if let Err(e) = std::fs::remove_file(self.source_path(job_id)) {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("Không xóa được PDF {job_id}: {e}");
            }
        }
        Ok(())
    }

    /// Khi khởi động: khối đang "dịch lại" dở dang được đánh dấu để người dùng thử lại.
    /// Trả về danh sách tài liệu cần xử lý tiếp.
    pub fn recover(&self) -> Result<Vec<String>> {
        let conn = self.lock();
        conn.execute(
            "UPDATE blocks SET retrying = 0, retry_error = 'Lượt dịch lại bị gián đoạn. Bạn có thể thử lại.' WHERE retrying = 1",
            [],
        )?;
        let mut stmt = conn.prepare("SELECT id FROM jobs WHERE status IN ('queued', 'reading', 'translating') ORDER BY created")?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(ids)
    }

    // ---------- Xuất/nhập dự án ----------

    /// Toàn bộ tài liệu (kèm khối) của một dự án, cũ trước mới sau.
    pub fn project_jobs(&self, project_id: &str) -> Result<Vec<Job>> {
        let ids: Vec<String> = {
            let conn = self.lock();
            require_project(&conn, project_id)?;
            let mut stmt = conn.prepare("SELECT id FROM jobs WHERE project_id = ?1 ORDER BY created")?;
            let rows = stmt.query_map([project_id], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        ids.iter().map(|id| self.get_job(id)).collect()
    }

    /// Tạo dự án mới từ dữ liệu nhập: mã mới cho dự án và tài liệu, không đụng dữ liệu đang có.
    /// Tên trùng thì thêm hậu tố "(nhập)", "(nhập 2)"…
    /// `jobs`: (tài liệu, PDF gốc, các bộ thuật ngữ đã chọn).
    pub fn insert_imported(&self, name: &str, guide: Guide, jobs: Vec<(Job, Vec<u8>, Vec<String>)>) -> Result<Project> {
        let guide = glossary::normalize(guide)?;
        let base = project_name(name).unwrap_or_else(|_| "Dự án nhập".into());
        let project_id = Uuid::new_v4().simple().to_string();
        let mut written: Vec<PathBuf> = Vec::new();
        let result = (|| -> Result<()> {
            let mut conn = self.lock();
            let tx = conn.transaction()?;
            let taken = |candidate: &str| -> rusqlite::Result<bool> {
                tx.query_row("SELECT 1 FROM projects WHERE name = ?1", [candidate], |_| Ok(())).optional().map(|r| r.is_some())
            };
            let mut final_name = base.clone();
            let mut counter = 1;
            while taken(&final_name)? {
                final_name = if counter == 1 { format!("{base} (nhập)") } else { format!("{base} (nhập {counter})") };
                counter += 1;
            }
            // Thuật ngữ kiểu cũ (tệp .bandich của bản 0.4) được chuyển thành bộ thuật ngữ khi mở lại cơ sở dữ liệu.
            tx.execute(
                "INSERT INTO projects (id, name, created, instructions, glossary) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![project_id, final_name.chars().take(80).collect::<String>(), now(), guide.instructions, to_json(&guide.terms)],
            )?;
            Db::set_project_glossaries_tx(&tx, &project_id, &guide.glossaries)?;
            for (job, pdf, glossaries) in &jobs {
                let id = Uuid::new_v4().simple().to_string();
                let path = self.source_path(&id);
                std::fs::write(&path, pdf)?;
                written.push(path);
                // Tài liệu đang dịch dở lúc xuất: chuyển sang "Gián đoạn" để người dùng bấm Tiếp tục dịch.
                let (status, error) = if is_active(&job.status) || job.status.is_empty() {
                    (ERROR.to_string(), "Tài liệu được nhập khi chưa dịch xong. Bấm Tiếp tục dịch.".to_string())
                } else {
                    (job.status.clone(), job.error.clone())
                };
                tx.execute(
                    "INSERT INTO jobs (id, project_id, name, source, target, created, status, pages, error, \
                     tokens_in, tokens_out, cost, estimate, confirmed) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                    params![
                        id, project_id, job.name, job.source, job.target, job.created, status, job.pages, error,
                        job.tokens_in, job.tokens_out, job.cost, job.estimate, status != AWAITING
                    ],
                )?;
                for block in &job.blocks {
                    let mut block = block.clone();
                    block.retrying = false;
                    write_block(&tx, &id, &block)?;
                }
                for (position, glossary) in glossaries.iter().enumerate() {
                    tx.execute(
                        "INSERT OR IGNORE INTO job_glossaries (job_id, glossary_id, position) VALUES (?1, ?2, ?3)",
                        params![id, glossary, position as i64],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })();
        if let Err(error) = result {
            for path in written {
                let _ = std::fs::remove_file(path);
            }
            return Err(error);
        }
        // Tệp .bandich bản 0.4: thuật ngữ nằm trong dự án → chuyển thành bộ thuật ngữ ngay.
        Db::migrate_terms(&mut self.lock())?;
        self.project(&project_id)
    }

    /// Ghi toàn bộ WAL vào tệp chính (trước khi chép cơ sở dữ liệu sang chỗ khác).
    pub fn checkpoint(&self) -> Result<()> {
        self.lock().execute_batch("PRAGMA wal_checkpoint(TRUNCATE);")?;
        Ok(())
    }

    // ---------- Nhập dữ liệu bản Python ----------

    /// Nhập `jobs.sqlite3` của bản Python (mỗi tài liệu là một JSON) cùng các tệp PDF.
    /// Tài liệu đã nhập trước đó được bỏ qua. Trả về số tài liệu nhập mới.
    pub fn import_legacy(&self, folder: &Path) -> Result<usize> {
        let path = folder.join("jobs.sqlite3");
        if !path.is_file() {
            return Err(AppError::Missing("Thư mục này không có jobs.sqlite3 của Bản Dịch bản cũ.".into()));
        }
        let old = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let has_projects: i64 =
            old.query_row("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='projects'", [], |r| r.get(0))?;
        let mut projects: Vec<(String, String, String)> = Vec::new();
        if has_projects > 0 {
            let mut stmt = old.prepare("SELECT id, name, created FROM projects")?;
            projects = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?;
        }
        let has_project_column: bool = old
            .prepare("PRAGMA table_info(jobs)")?
            .query_map([], |r| r.get::<_, String>(1))?
            .flatten()
            .any(|c| c == "project_id");
        let sql = if has_project_column { "SELECT document, project_id FROM jobs" } else { "SELECT document, 'default' FROM jobs" };
        let mut stmt = old.prepare(sql)?;
        let rows: Vec<(String, String)> = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;

        let mut imported = 0;
        let mut conn = self.lock();
        let tx = conn.transaction()?;
        for (id, name, created) in &projects {
            tx.execute("INSERT OR IGNORE INTO projects (id, name, created) VALUES (?1, ?2, ?3)", params![id, name, created])?;
        }
        for (document, project_id) in rows {
            let value: serde_json::Value = match serde_json::from_str(&document) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let legacy_id = value["id"].as_str().unwrap_or_default().to_string();
            if legacy_id.is_empty() {
                continue;
            }
            let exists: Option<i64> =
                tx.query_row("SELECT 1 FROM jobs WHERE legacy_id = ?1", [&legacy_id], |r| r.get(0)).optional()?;
            let pdf = folder.join(format!("{legacy_id}.pdf"));
            if exists.is_some() || !pdf.is_file() {
                continue;
            }
            let id = Uuid::new_v4().simple().to_string();
            std::fs::copy(&pdf, self.source_path(&id))?;
            let text = |key: &str| value[key].as_str().unwrap_or_default().to_string();
            let mut status = text("status");
            if status.is_empty() {
                status = QUEUED.into();
            }
            let project = if project_id.is_empty() { DEFAULT_PROJECT.to_string() } else { project_id };
            tx.execute("INSERT OR IGNORE INTO projects (id, name, created) VALUES (?1, ?2, ?3)", params![project, "Dự án nhập từ bản cũ", now()])?;
            tx.execute(
                "INSERT INTO jobs (id, project_id, name, source, target, created, status, pages, error, legacy_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    id, project, text("name"), text("source"), text("target"), text("created"), status,
                    value["pages"].as_i64().unwrap_or(0), text("error"), legacy_id
                ],
            )?;
            for item in value["blocks"].as_array().cloned().unwrap_or_default() {
                let s = |key: &str| item[key].as_str().map(str::to_string);
                let block = Block {
                    id: item["id"].as_i64().unwrap_or(0),
                    page: item["page"].as_i64().unwrap_or(1),
                    kind: s("kind").unwrap_or_else(|| "paragraph".into()),
                    source: s("source").unwrap_or_default(),
                    fixed: item["fixed"].as_bool().unwrap_or(false),
                    table: item["table"].as_i64(),
                    row: item["row"].as_i64(),
                    col: item["col"].as_i64(),
                    marker: s("marker"),
                    context: s("context").unwrap_or_default(),
                    group: item["id"].as_i64().unwrap_or(0),
                    state: s("state").unwrap_or_else(|| "pending".into()),
                    machine: s("machine"),
                    edited: s("edited"),
                    revision: item["revision"].as_i64().unwrap_or(0),
                    warning: s("warning").unwrap_or_default(),
                    retry_error: s("retry_error").unwrap_or_default(),
                    retrying: false,
                    candidate: s("candidate"),
                    ignored: false,
                    ..Default::default()
                };
                write_block(&tx, &id, &block)?;
            }
            imported += 1;
        }
        tx.commit()?;
        Ok(imported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: i64, state: &str) -> Block {
        Block { id, page: 1, kind: "paragraph".into(), source: format!("Line {id}."), group: id, state: state.into(), ..Default::default() }
    }

    #[test]
    fn projects_isolate_and_moves_keep_documents() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path()).unwrap();
        let first = db.create_project("Sổ tay").unwrap();
        let second = db.create_project("Hồ sơ").unwrap();
        let job = db.create_job("a.pdf", "en", "vi", b"%PDF-test", &first.id).unwrap();
        assert_eq!(db.list_jobs(Some(&first.id)).unwrap().len(), 1);
        assert!(db.list_jobs(Some(&second.id)).unwrap().is_empty());
        assert!(matches!(db.delete_project(&first.id), Err(AppError::Conflict(_))));
        assert!(matches!(db.delete_project(DEFAULT_PROJECT), Err(AppError::Conflict(_))));
        assert!(matches!(db.move_job(&job.id, "nope"), Err(AppError::Missing(_))));
        db.move_job(&job.id, &second.id).unwrap();
        db.delete_project(&first.id).unwrap();
        assert_eq!(db.project(&second.id).unwrap().document_count, 1);
        assert_eq!(std::fs::read(db.source_path(&job.id)).unwrap(), b"%PDF-test");
    }

    #[test]
    fn finish_counts_missing_and_ignored_regions() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path()).unwrap();
        let job = db.create_job("a.pdf", "en", "vi", b"%PDF-", DEFAULT_PROJECT).unwrap();
        let mut done = block(1, "translated");
        done.machine = Some("Dòng 1.".into());
        let image = Block { id: 2, page: 1, kind: "unreadable".into(), fixed: true, group: 2, state: "unreadable".into(), ..Default::default() };
        db.set_extracted(&job.id, 1, &[done, image]).unwrap();
        db.set_status(&job.id, TRANSLATING, "").unwrap();
        db.finish(&job.id).unwrap();
        assert_eq!(db.get_job(&job.id).unwrap().status, PARTIAL);
        assert_eq!(db.summary(&job.id).unwrap().attention, 1);
        db.update_block(&job.id, 2, |b| { b.ignored = true; Ok(()) }).unwrap();
        db.finish(&job.id).unwrap();
        assert_eq!(db.get_job(&job.id).unwrap().status, READY);
        assert_eq!(db.summary(&job.id).unwrap().attention, 0, "vùng đã bỏ qua không cần rà soát");
    }

    #[test]
    fn delete_refuses_active_jobs_and_recover_requeues() {
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path()).unwrap();
        let job = db.create_job("a.pdf", "en", "vi", b"%PDF-", DEFAULT_PROJECT).unwrap();
        let mut b = block(1, "translated");
        b.retrying = true;
        db.set_extracted(&job.id, 1, &[b]).unwrap();
        assert!(matches!(db.delete_job(&job.id), Err(AppError::Conflict(_))));
        assert_eq!(db.recover().unwrap(), vec![job.id.clone()]);
        let recovered = db.get_job(&job.id).unwrap();
        assert!(!recovered.blocks[0].retrying);
        assert!(!recovered.blocks[0].retry_error.is_empty());
        db.set_status(&job.id, READY, "").unwrap();
        db.delete_job(&job.id).unwrap();
        assert!(!db.source_path(&job.id).exists());
    }

    #[test]
    fn imports_python_store() {
        let old = tempfile::tempdir().unwrap();
        {
            let conn = Connection::open(old.path().join("jobs.sqlite3")).unwrap();
            conn.execute_batch(
                "CREATE TABLE jobs (id TEXT PRIMARY KEY, document TEXT NOT NULL, project_id TEXT NOT NULL DEFAULT 'default');
                 CREATE TABLE projects (id TEXT PRIMARY KEY, name TEXT NOT NULL, created TEXT NOT NULL);
                 INSERT INTO projects (id, name, created) VALUES ('default', 'Tài liệu chung', '2026'), ('p1', 'Hồ sơ', '2026');",
            ).unwrap();
            let document = serde_json::json!({
                "id": "a1", "name": "cu.pdf", "source": "en", "target": "vi", "created": "2026-01-01",
                "status": "ready", "pages": 1, "error": "",
                "blocks": [{"id": 1, "page": 1, "kind": "paragraph", "source": "Hi.", "fixed": false,
                            "state": "translated", "machine": "Chào.", "edited": "Xin chào.", "revision": 2}]
            });
            conn.execute("INSERT INTO jobs VALUES ('a1', ?1, 'p1')", [document.to_string()]).unwrap();
        }
        std::fs::write(old.path().join("a1.pdf"), b"%PDF-old").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let db = Db::open(dir.path()).unwrap();
        assert_eq!(db.import_legacy(old.path()).unwrap(), 1);
        assert_eq!(db.import_legacy(old.path()).unwrap(), 0, "nhập lại không tạo bản trùng");
        let jobs = db.list_jobs(Some("p1")).unwrap();
        let job = db.get_job(&jobs[0].id).unwrap();
        assert_eq!(job.blocks[0].current_text(), "Xin chào.");
        assert_eq!(job.blocks[0].revision, 2);
        assert_eq!(std::fs::read(db.source_path(&job.id)).unwrap(), b"%PDF-old");
    }
}
