//! Persistent agent state in one SQLite file: memories (FTS5 search), chat cache,
//! session summaries and a task list.

use rusqlite::{params, Connection, OptionalExtension, Row};
use serde_json::{json, Value};
use std::{fmt::Display, path::Path, time::Duration};

type R<T> = Result<T, String>;

fn s<E: Display>(e: E) -> String {
    e.to_string()
}

const NOW: &str = "strftime('%Y-%m-%dT%H:%M:%SZ','now')";
const MAX_TURNS: i64 = 500;
const MAX_CALLS: i64 = 2000;

pub struct Store {
    conn: Connection,
}

fn norm_tags(t: &str) -> String {
    t.split(',')
        .map(|x| x.trim().to_lowercase())
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

fn fts_query(q: &str) -> String {
    q.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .filter(|t| !t.is_empty())
        .map(|t| format!("\"{t}\"*"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn clip(text: String, max: usize) -> String {
    if text.chars().count() <= max {
        return text;
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

fn mem_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "key": r.get::<_, String>(0)?,
        "kind": r.get::<_, String>(1)?,
        "content": r.get::<_, String>(2)?,
        "tags": r.get::<_, String>(3)?,
        "importance": r.get::<_, i64>(4)?,
        "updated_at": r.get::<_, String>(5)?,
    }))
}

fn task_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?,
        "title": r.get::<_, String>(1)?,
        "status": r.get::<_, String>(2)?,
        "notes": r.get::<_, String>(3)?,
        "updated_at": r.get::<_, String>(4)?,
    }))
}

fn turn_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "session": r.get::<_, String>(0)?,
        "role": r.get::<_, String>(1)?,
        "content": r.get::<_, String>(2)?,
        "ts": r.get::<_, String>(3)?,
    }))
}

fn call_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?,
        "ts": r.get::<_, String>(1)?,
        "tool": r.get::<_, String>(2)?,
        "args": r.get::<_, String>(3)?,
        "ok": r.get::<_, i64>(4)? == 1,
        "ms": r.get::<_, i64>(5)?,
        "output": r.get::<_, String>(6)?,
    }))
}

fn job_row(r: &Row) -> rusqlite::Result<Value> {
    Ok(json!({
        "id": r.get::<_, i64>(0)?,
        "name": r.get::<_, String>(1)?,
        "command": r.get::<_, String>(2)?,
        "cwd": r.get::<_, String>(3)?,
        "log": r.get::<_, String>(4)?,
        "started": r.get::<_, i64>(5)?,
        "pid": r.get::<_, Option<i64>>(6)?,
        "state": r.get::<_, String>(7)?,
        "exit": r.get::<_, String>(8)?,
        "finished": r.get::<_, Option<i64>>(9)?,
    }))
}

impl Store {
    pub fn open(path: &Path) -> R<Store> {
        if let Some(p) = path.parent() {
            std::fs::create_dir_all(p).map_err(s)?;
        }
        let conn = Connection::open(path).map_err(s)?;
        conn.busy_timeout(Duration::from_millis(5000)).map_err(s)?;
        conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(())).map_err(s)?;
        conn.execute_batch(&format!(
            "CREATE TABLE IF NOT EXISTS memories(
                id INTEGER PRIMARY KEY,
                key TEXT NOT NULL UNIQUE,
                kind TEXT NOT NULL DEFAULT 'note',
                content TEXT NOT NULL,
                tags TEXT NOT NULL DEFAULT '',
                importance INTEGER NOT NULL DEFAULT 3,
                created_at TEXT NOT NULL DEFAULT ({NOW}),
                updated_at TEXT NOT NULL DEFAULT ({NOW}));
             CREATE VIRTUAL TABLE IF NOT EXISTS mem_fts USING fts5(key, content, tags);
             CREATE TABLE IF NOT EXISTS turns(
                id INTEGER PRIMARY KEY,
                session TEXT NOT NULL,
                role TEXT NOT NULL,
                content TEXT NOT NULL,
                ts TEXT NOT NULL DEFAULT ({NOW}));
             CREATE INDEX IF NOT EXISTS turns_session ON turns(session, id);
             CREATE TABLE IF NOT EXISTS sessions(
                session TEXT PRIMARY KEY,
                summary TEXT NOT NULL,
                updated_at TEXT NOT NULL DEFAULT ({NOW}));
             CREATE TABLE IF NOT EXISTS tasks(
                id INTEGER PRIMARY KEY,
                title TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'todo',
                notes TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL DEFAULT ({NOW}),
                updated_at TEXT NOT NULL DEFAULT ({NOW}));
             CREATE TABLE IF NOT EXISTS tool_calls(
                id INTEGER PRIMARY KEY,
                ts TEXT NOT NULL DEFAULT ({NOW}),
                tool TEXT NOT NULL,
                args TEXT NOT NULL,
                ok INTEGER NOT NULL,
                ms INTEGER NOT NULL,
                output TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS tool_calls_tool ON tool_calls(tool, id);
             CREATE TABLE IF NOT EXISTS jobs(
                id INTEGER PRIMARY KEY,
                name TEXT NOT NULL,
                command TEXT NOT NULL,
                cwd TEXT NOT NULL,
                log TEXT NOT NULL DEFAULT '',
                started INTEGER NOT NULL DEFAULT (CAST(strftime('%s','now') AS INTEGER)),
                pid INTEGER,
                state TEXT NOT NULL DEFAULT 'starting',
                exit TEXT NOT NULL DEFAULT '',
                finished INTEGER);"
        ))
        .map_err(s)?;
        Ok(Store { conn })
    }

    fn mems(&self, sql: &str, p: impl rusqlite::Params) -> R<Vec<Value>> {
        let mut st = self.conn.prepare(sql).map_err(s)?;
        let rows = st.query_map(p, mem_row).map_err(s)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(s)
    }

    // ---------- memories ----------

    pub fn memory_save(&mut self, key: &str, content: &str, kind: &str, tags: &str, importance: i64) -> R<Value> {
        let key = key.trim();
        if key.is_empty() || key.len() > 200 {
            return Err("key must be 1-200 characters".into());
        }
        if content.is_empty() || content.len() > 100_000 {
            return Err("content must be 1-100000 bytes".into());
        }
        let tags = norm_tags(tags);
        let importance = importance.clamp(1, 5);
        let tx = self.conn.transaction().map_err(s)?;
        let existed: bool = tx
            .query_row("SELECT 1 FROM memories WHERE key=?1", [key], |_| Ok(true))
            .optional()
            .map_err(s)?
            .is_some();
        tx.execute(
            &format!(
                "INSERT INTO memories(key,kind,content,tags,importance) VALUES(?1,?2,?3,?4,?5)
                 ON CONFLICT(key) DO UPDATE SET kind=excluded.kind, content=excluded.content,
                 tags=excluded.tags, importance=excluded.importance, updated_at={NOW}"
            ),
            params![key, kind, content, tags, importance],
        )
        .map_err(s)?;
        let id: i64 = tx
            .query_row("SELECT id FROM memories WHERE key=?1", [key], |r| r.get(0))
            .map_err(s)?;
        tx.execute("DELETE FROM mem_fts WHERE rowid=?1", [id]).map_err(s)?;
        tx.execute(
            "INSERT INTO mem_fts(rowid,key,content,tags) VALUES(?1,?2,?3,?4)",
            params![id, key, content, tags],
        )
        .map_err(s)?;
        tx.commit().map_err(s)?;
        Ok(json!({"saved": key, "updated_existing": existed}))
    }

    pub fn memory_get(&self, key: &str) -> R<Value> {
        let rows = self.mems(
            "SELECT key,kind,content,tags,importance,updated_at FROM memories WHERE key=?1",
            [key],
        )?;
        rows.into_iter().next().ok_or_else(|| format!("no memory with key: {key}"))
    }

    pub fn memory_search(&self, query: &str, limit: i64) -> R<Value> {
        let q = fts_query(query);
        if q.is_empty() {
            return self.memory_list("", limit);
        }
        let rows = self.mems(
            "SELECT m.key,m.kind,m.content,m.tags,m.importance,m.updated_at
             FROM mem_fts JOIN memories m ON m.id = mem_fts.rowid
             WHERE mem_fts MATCH ?1
             ORDER BY m.importance DESC, bm25(mem_fts) LIMIT ?2",
            params![q, limit.clamp(1, 50)],
        )?;
        Ok(json!({"count": rows.len(), "results": rows}))
    }

    pub fn memory_list(&self, tag: &str, limit: i64) -> R<Value> {
        let tag = tag.trim().to_lowercase();
        let rows = self.mems(
            "SELECT key,kind,content,tags,importance,updated_at FROM memories
             WHERE ?1='' OR (',' || tags || ',') LIKE '%,' || ?1 || ',%'
             ORDER BY importance DESC, updated_at DESC LIMIT ?2",
            params![tag, limit.clamp(1, 100)],
        )?;
        Ok(json!({"count": rows.len(), "results": rows}))
    }

    pub fn memory_forget(&mut self, key: &str) -> R<Value> {
        let tx = self.conn.transaction().map_err(s)?;
        let id: Option<i64> = tx
            .query_row("SELECT id FROM memories WHERE key=?1", [key], |r| r.get(0))
            .optional()
            .map_err(s)?;
        let id = id.ok_or_else(|| format!("no memory with key: {key}"))?;
        tx.execute("DELETE FROM mem_fts WHERE rowid=?1", [id]).map_err(s)?;
        tx.execute("DELETE FROM memories WHERE id=?1", [id]).map_err(s)?;
        tx.commit().map_err(s)?;
        Ok(json!({"forgot": key}))
    }

    // ---------- chat cache ----------

    pub fn chat_log(&self, session: &str, role: &str, content: &str) -> R<Value> {
        if !matches!(role, "user" | "assistant" | "note" | "system") {
            return Err("role must be one of: user, assistant, note, system".into());
        }
        if content.is_empty() || content.len() > 50_000 {
            return Err("content must be 1-50000 bytes".into());
        }
        self.conn
            .execute(
                "INSERT INTO turns(session,role,content) VALUES(?1,?2,?3)",
                params![session, role, content],
            )
            .map_err(s)?;
        self.conn
            .execute(
                "DELETE FROM turns WHERE id <= (SELECT id FROM turns ORDER BY id DESC LIMIT 1 OFFSET ?1)",
                [MAX_TURNS],
            )
            .map_err(s)?;
        Ok(json!({"logged": role, "session": session}))
    }

    pub fn chat_recent(&self, session: Option<&str>, limit: i64) -> R<Value> {
        let limit = limit.clamp(1, 100);
        let mut st = self
            .conn
            .prepare(
                "SELECT session,role,content,ts FROM turns
                 WHERE ?1 IS NULL OR session=?1 ORDER BY id DESC LIMIT ?2",
            )
            .map_err(s)?;
        let rows = st.query_map(params![session, limit], turn_row).map_err(s)?;
        let mut turns = rows.collect::<Result<Vec<_>, _>>().map_err(s)?;
        turns.reverse();
        Ok(json!({"count": turns.len(), "turns": turns}))
    }

    pub fn session_save(&self, session: &str, summary: &str) -> R<Value> {
        if summary.is_empty() || summary.len() > 50_000 {
            return Err("summary must be 1-50000 bytes".into());
        }
        self.conn
            .execute(
                &format!(
                    "INSERT INTO sessions(session,summary) VALUES(?1,?2)
                     ON CONFLICT(session) DO UPDATE SET summary=excluded.summary, updated_at={NOW}"
                ),
                params![session, summary],
            )
            .map_err(s)?;
        Ok(json!({"session_saved": session}))
    }

    // ---------- tasks ----------

    pub fn task_add(&self, title: &str, notes: &str) -> R<Value> {
        if title.trim().is_empty() {
            return Err("title is required".into());
        }
        self.conn
            .execute("INSERT INTO tasks(title,notes) VALUES(?1,?2)", params![title.trim(), notes])
            .map_err(s)?;
        Ok(json!({"task_id": self.conn.last_insert_rowid()}))
    }

    pub fn task_list(&self, status: &str) -> R<Value> {
        let mut st = self
            .conn
            .prepare(
                "SELECT id,title,status,notes,updated_at FROM tasks
                 WHERE ?1='all' OR (?1='open' AND status!='done') OR status=?1
                 ORDER BY id",
            )
            .map_err(s)?;
        let rows = st.query_map([status], task_row).map_err(s)?;
        let tasks = rows.collect::<Result<Vec<_>, _>>().map_err(s)?;
        Ok(json!({"count": tasks.len(), "tasks": tasks}))
    }

    pub fn task_update(&self, id: i64, title: Option<&str>, status: Option<&str>, notes: Option<&str>) -> R<Value> {
        if let Some(st) = status {
            if !matches!(st, "todo" | "doing" | "blocked" | "done") {
                return Err("status must be one of: todo, doing, blocked, done".into());
            }
        }
        let n = self
            .conn
            .execute(
                &format!(
                    "UPDATE tasks SET title=COALESCE(?1,title), status=COALESCE(?2,status),
                     notes=COALESCE(?3,notes), updated_at={NOW} WHERE id=?4"
                ),
                params![title, status, notes, id],
            )
            .map_err(s)?;
        if n == 0 {
            return Err(format!("no task with id {id}"));
        }
        Ok(json!({"task_updated": id}))
    }

    // ---------- tool-call audit log ----------

    pub fn call_log(&self, tool: &str, args: &str, ok: bool, ms: i64, output: &str) -> R<()> {
        self.conn
            .execute(
                "INSERT INTO tool_calls(tool,args,ok,ms,output) VALUES(?1,?2,?3,?4,?5)",
                params![tool, clip(args.to_string(), 300), ok as i64, ms, clip(output.to_string(), 500)],
            )
            .map_err(s)?;
        self.conn
            .execute(
                "DELETE FROM tool_calls WHERE id <= (SELECT id FROM tool_calls ORDER BY id DESC LIMIT 1 OFFSET ?1)",
                [MAX_CALLS],
            )
            .map_err(s)?;
        Ok(())
    }

    pub fn calls_recent(&self, tool: &str, errors_only: bool, limit: i64) -> R<Value> {
        let mut st = self
            .conn
            .prepare(
                "SELECT id,ts,tool,args,ok,ms,output FROM tool_calls
                 WHERE (?1='' OR tool=?1) AND (?2=0 OR ok=0)
                 ORDER BY id DESC LIMIT ?3",
            )
            .map_err(s)?;
        let rows = st
            .query_map(params![tool, errors_only as i64, limit.clamp(1, 200)], call_row)
            .map_err(s)?;
        let calls = rows.collect::<Result<Vec<_>, _>>().map_err(s)?;

        let mut st = self
            .conn
            .prepare(
                "SELECT tool, COUNT(*), SUM(CASE WHEN ok=0 THEN 1 ELSE 0 END), CAST(AVG(ms) AS INTEGER)
                 FROM tool_calls GROUP BY tool ORDER BY COUNT(*) DESC",
            )
            .map_err(s)?;
        let by_tool = st
            .query_map([], |r| {
                Ok(json!({
                    "tool": r.get::<_, String>(0)?,
                    "calls": r.get::<_, i64>(1)?,
                    "errors": r.get::<_, i64>(2)?,
                    "avg_ms": r.get::<_, i64>(3)?,
                }))
            })
            .map_err(s)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(s)?;
        Ok(json!({"count": calls.len(), "by_tool": by_tool, "calls": calls}))
    }

    // ---------- background jobs (persisted, so they survive restarts) ----------

    pub fn job_insert(&self, name: &str, command: &str, cwd: &str) -> R<i64> {
        self.conn
            .execute("INSERT INTO jobs(name,command,cwd) VALUES(?1,?2,?3)", params![name, command, cwd])
            .map_err(s)?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn job_attach(&self, id: i64, log: &str, pid: i64) -> R<()> {
        self.conn
            .execute(
                "UPDATE jobs SET log=?2, pid=?3, state='running' WHERE id=?1",
                params![id, log, pid],
            )
            .map_err(s)?;
        Ok(())
    }

    pub fn job_finish(&self, id: i64, state: &str, exit: &str) -> R<()> {
        self.conn
            .execute(
                "UPDATE jobs SET state=?2, exit=?3, finished=CAST(strftime('%s','now') AS INTEGER)
                 WHERE id=?1 AND state IN ('starting','running')",
                params![id, state, exit],
            )
            .map_err(s)?;
        Ok(())
    }

    pub fn job_get(&self, id: i64) -> R<Value> {
        self.conn
            .query_row(
                "SELECT id,name,command,cwd,log,started,pid,state,exit,finished FROM jobs WHERE id=?1",
                [id],
                job_row,
            )
            .optional()
            .map_err(s)?
            .ok_or_else(|| format!("No job #{id}"))
    }

    pub fn jobs_list(&self, include_finished: bool, limit: i64) -> R<Vec<Value>> {
        let mut st = self
            .conn
            .prepare(
                "SELECT id,name,command,cwd,log,started,pid,state,exit,finished FROM jobs
                 WHERE ?1=1 OR state IN ('starting','running') ORDER BY id DESC LIMIT ?2",
            )
            .map_err(s)?;
        let rows = st
            .query_map(params![include_finished as i64, limit.clamp(1, 200)], job_row)
            .map_err(s)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(s)
    }

    // ---------- live dashboard ----------

    pub fn dashboard(&self) -> R<Value> {
        let calls = self.calls_recent("", false, 50)?;
        let jobs = self.jobs_list(true, 50)?;
        let count = |t: &str| -> R<i64> {
            self.conn
                .query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0))
                .map_err(s)
        };
        Ok(json!({
            "calls": calls,
            "jobs": jobs,
            "totals": {
                "tool_calls": count("tool_calls")?,
                "memories": count("memories")?,
                "tasks": count("tasks")?,
                "turns": count("turns")?,
            },
        }))
    }

    // ---------- bootstrap ----------

    pub fn context(&self) -> R<Value> {
        let last_session = self
            .conn
            .query_row(
                "SELECT session,summary,updated_at FROM sessions ORDER BY updated_at DESC, rowid DESC LIMIT 1",
                [],
                |r| {
                    Ok(json!({
                        "session": r.get::<_, String>(0)?,
                        "summary": r.get::<_, String>(1)?,
                        "updated_at": r.get::<_, String>(2)?,
                    }))
                },
            )
            .optional()
            .map_err(s)?;

        let mut turns = match self.chat_recent(None, 8)?["turns"].clone() {
            Value::Array(a) => a,
            _ => vec![],
        };
        for t in turns.iter_mut() {
            let c = t["content"].as_str().unwrap_or("").to_string();
            t["content"] = Value::String(clip(c, 400));
        }

        let open_tasks = self.task_list("open")?["tasks"].clone();

        let mut mems = self.mems(
            "SELECT key,kind,content,tags,importance,updated_at FROM memories
             ORDER BY importance DESC, updated_at DESC LIMIT 12",
            [],
        )?;
        for m in mems.iter_mut() {
            let c = m["content"].as_str().unwrap_or("").to_string();
            m["content"] = Value::String(clip(c, 500));
        }

        let count = |table: &str| -> R<i64> {
            self.conn
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
                .map_err(s)
        };
        let now: String = self
            .conn
            .query_row(&format!("SELECT {NOW}"), [], |r| r.get(0))
            .map_err(s)?;

        Ok(json!({
            "now_utc": now,
            "last_session": last_session,
            "recent_turns": turns,
            "open_tasks": open_tasks,
            "top_memories": mems,
            "totals": {"memories": count("memories")?, "turns": count("turns")?, "tasks": count("tasks")?},
        }))
    }
}
