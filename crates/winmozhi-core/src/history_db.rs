use crate::models::{app_data_dir, UserDictionaryEntry};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SqliteHistoryDatabase {
    conn: Mutex<Connection>,
}

impl SqliteHistoryDatabase {
    pub fn open_default() -> rusqlite::Result<Self> {
        let path = app_data_dir().join("history.db");
        Self::open(&path)
    }

    pub fn open_in_memory() -> rusqlite::Result<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn open(path: &Path) -> rusqlite::Result<Self> {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(path)?;
        Self::init_schema(&conn)?;
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn default_db_path() -> PathBuf {
        app_data_dir().join("history.db")
    }

    fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
        conn.execute_batch(
            "
            PRAGMA journal_mode = WAL;
            CREATE TABLE IF NOT EXISTS UserDictionaryEntry (
                Id INTEGER PRIMARY KEY AUTOINCREMENT,
                ManglishWord TEXT NOT NULL,
                MalayalamWord TEXT NOT NULL,
                Frequency INTEGER NOT NULL DEFAULT 1,
                LastUsed INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS IX_UserDictionaryEntry_ManglishWord
                ON UserDictionaryEntry(ManglishWord);
            ",
        )
    }

    pub fn update_word_frequency(&self, manglish: &str, malayalam: &str) -> rusqlite::Result<()> {
        if manglish.trim().is_empty() || malayalam.trim().is_empty() {
            return Ok(());
        }

        let key = manglish.trim().to_ascii_lowercase();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);

        let conn = self.conn.lock().expect("history db mutex poisoned");

        let updated = conn.execute(
            "UPDATE UserDictionaryEntry
             SET Frequency = Frequency + 1, LastUsed = ?1
             WHERE LOWER(ManglishWord) = ?2 AND MalayalamWord = ?3",
            params![now, key, malayalam],
        )?;

        if updated == 0 {
            conn.execute(
                "INSERT INTO UserDictionaryEntry (ManglishWord, MalayalamWord, Frequency, LastUsed)
                 VALUES (?1, ?2, 1, ?3)",
                params![key, malayalam, now],
            )?;
        }

        Ok(())
    }

    pub fn find_suggestions(&self, manglish: &str, limit: usize) -> Vec<String> {
        let key = manglish.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }
        let Some(upper) = next_prefix_bound(&key) else {
            return Vec::new();
        };

        let Ok(conn) = self.conn.lock() else {
            return Vec::new();
        };

        let Ok(mut stmt) = conn.prepare_cached(
            "SELECT MalayalamWord
             FROM UserDictionaryEntry
             WHERE ManglishWord >= ?1 AND ManglishWord < ?2
             ORDER BY (CASE WHEN ManglishWord = ?1 THEN 0 ELSE 1 END),
                      Frequency DESC,
                      LastUsed DESC
             LIMIT ?3",
        ) else {
            return Vec::new();
        };

        let Ok(rows) = stmt.query_map(params![key, upper, limit as i64], |r| {
            r.get::<_, String>(0)
        }) else {
            return Vec::new();
        };

        rows.filter_map(Result::ok).collect()
    }

    pub fn get_all_entries(&self) -> rusqlite::Result<Vec<UserDictionaryEntry>> {
        let conn = self.conn.lock().expect("history db mutex poisoned");
        let mut stmt = conn.prepare(
            "SELECT Id, ManglishWord, MalayalamWord, Frequency, LastUsed
             FROM UserDictionaryEntry
             ORDER BY Frequency DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UserDictionaryEntry {
                id: r.get(0)?,
                manglish_word: r.get(1)?,
                malayalam_word: r.get(2)?,
                frequency: r.get(3)?,
                last_used_unix_secs: r.get(4)?,
            })
        })?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn clear_history(&self) -> rusqlite::Result<()> {
        let conn = self.conn.lock().expect("history db mutex poisoned");
        conn.execute("DELETE FROM UserDictionaryEntry", [])?;
        Ok(())
    }
}

fn next_prefix_bound(prefix: &str) -> Option<String> {
    let mut bytes = prefix.as_bytes().to_vec();
    while let Some(last) = bytes.pop() {
        if last < u8::MAX {
            bytes.push(last + 1);
            return String::from_utf8(bytes).ok();
        }
    }
    None
}