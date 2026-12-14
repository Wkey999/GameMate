use super::*;
use crate::protocol::PendingReminder;

const DAY: i64 = 86_400_000;

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS scheduled_reminders(
        id TEXT PRIMARY KEY NOT NULL DEFAULT (lower(hex(randomblob(16)))),
        kind TEXT NOT NULL CHECK(kind IN ('user_promise','boss_followup')),
        text TEXT NOT NULL, due_at_ms INTEGER NOT NULL,
        source_conversation_id INTEGER NOT NULL, created_at_ms INTEGER NOT NULL,
        fired_at_ms INTEGER, cancelled_at_ms INTEGER, boss_key TEXT);
        CREATE INDEX IF NOT EXISTS reminder_due ON scheduled_reminders(due_at_ms,id)
          WHERE fired_at_ms IS NULL AND cancelled_at_ms IS NULL;
        CREATE INDEX IF NOT EXISTS reminder_source ON scheduled_reminders(source_conversation_id);
        CREATE INDEX IF NOT EXISTS reminder_boss ON scheduled_reminders(boss_key,created_at_ms);",
    )
    .map_err(|_| DB_ERROR)
}

impl MemoryStore {
    pub(crate) fn schedule_reminder(
        &self,
        source: u64,
        text: &str,
        due: i64,
        now: i64,
        boss: Option<&str>,
    ) -> Result<i64> {
        let source = i64::try_from(source).map_err(|_| DB_ERROR)?;
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let text = clean.trim();
        if !(1..=80).contains(&text.chars().count())
            || !crate::memory_suggestion::safe_for_quote(text)
            || !(30_000..=7 * DAY).contains(&due.saturating_sub(now))
        {
            return Err("invalid_reminder");
        }
        let mut db = self.connect()?;
        let tx = db
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| DB_ERROR)?;
        Self::expire(&tx, now)?;
        if let Some(key) = boss {
            let duplicate: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM scheduled_reminders
                 WHERE boss_key=? AND created_at_ms>?)",
                    params![key, now - 7 * DAY],
                    |r| r.get(0),
                )
                .map_err(|_| DB_ERROR)?;
            if duplicate {
                return Err("boss_duplicate");
            }
        } else if let Some(existing) = tx
            .query_row(
                "SELECT due_at_ms FROM scheduled_reminders
          WHERE source_conversation_id=? AND text=? AND kind='user_promise'
          AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL AND abs(due_at_ms-?)<15000",
                params![source, text, due],
                |r| r.get(0),
            )
            .optional()
            .map_err(|_| DB_ERROR)?
        {
            return Ok(existing);
        }
        let kind = if boss.is_some() {
            "boss_followup"
        } else {
            "user_promise"
        };
        let inserted = tx.execute(
            "INSERT INTO scheduled_reminders(kind,text,due_at_ms,source_conversation_id,created_at_ms,boss_key)
             SELECT ?,?,?,?,?,? WHERE (SELECT count(*) FROM scheduled_reminders
               WHERE fired_at_ms IS NULL AND cancelled_at_ms IS NULL)<30",
            params![kind,text,due,source,now,boss],
        ).map_err(|_|DB_ERROR)?;
        if inserted == 0 {
            return Err("reminders_full");
        }
        tx.commit().map_err(|_| DB_ERROR)?;
        Ok(due)
    }

    fn expire(db: &Connection, now: i64) -> Result<()> {
        db.execute("UPDATE scheduled_reminders SET cancelled_at_ms=?,text='' WHERE fired_at_ms IS NULL AND cancelled_at_ms IS NULL AND due_at_ms<?",
            params![now,now-2*DAY]).map_err(|_|DB_ERROR)?;
        // Retain only the short deduplication window for completed follow-ups.
        db.execute("DELETE FROM scheduled_reminders WHERE created_at_ms<=? AND (fired_at_ms IS NOT NULL OR cancelled_at_ms IS NOT NULL)",[now-7*DAY]).map_err(|_|DB_ERROR)?;
        Ok(())
    }

    pub(crate) fn reminders(&self, now: i64) -> Result<Vec<PendingReminder>> {
        let db = self.connect()?;
        Self::expire(&db, now)?;
        let mut stmt = db
            .prepare(
                "SELECT id,kind,text,due_at_ms FROM scheduled_reminders
          WHERE fired_at_ms IS NULL AND cancelled_at_ms IS NULL ORDER BY due_at_ms,id LIMIT 30",
            )
            .map_err(|_| DB_ERROR)?;
        stmt.query_map([], |r| {
            Ok(PendingReminder {
                id: r.get(0)?,
                kind: r.get(1)?,
                text: r.get(2)?,
                due_at_ms: r.get(3)?,
            })
        })
        .map_err(|_| DB_ERROR)?
        .collect::<rusqlite::Result<_>>()
        .map_err(|_| DB_ERROR)
    }

    pub(crate) fn cancel_reminder(&self, id: &str, now: i64) -> Result<()> {
        self.connect()?.execute("UPDATE scheduled_reminders SET cancelled_at_ms=?,text='' WHERE id=? AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL",params![now,id]).map_err(|_|DB_ERROR)?;
        Ok(())
    }
    pub(crate) fn clear_source(&self, source: u64) -> Result<()> {
        self.connect()?.execute("DELETE FROM scheduled_reminders WHERE source_conversation_id=? AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL",[i64::try_from(source).map_err(|_|DB_ERROR)?]).map_err(|_|DB_ERROR)?;
        Ok(())
    }
    pub(crate) fn boss_won(&self, key: &str, now: i64) -> Result<()> {
        self.connect()?.execute("UPDATE scheduled_reminders SET cancelled_at_ms=?,text='' WHERE boss_key=? AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL",params![now,key]).map_err(|_|DB_ERROR)?;
        Ok(())
    }

    // Keep the transaction open until the runtime has rechecked all speech guards.
    pub(crate) fn claim_reminder(&self, id: &str, now: i64) -> Result<Option<(Connection, u64)>> {
        let db = self.connect()?;
        db.execute_batch("BEGIN IMMEDIATE").map_err(|_| DB_ERROR)?;
        let source=db.query_row(
            "UPDATE scheduled_reminders SET fired_at_ms=?,text=''
             WHERE id=? AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL AND due_at_ms BETWEEN ? AND ?
             RETURNING source_conversation_id",
             params![now,id,now-2*DAY,now],|r|r.get::<_,i64>(0)
        ).optional().map_err(|_|DB_ERROR)?;
        Ok(source.map(|s| (db, s as u64)))
    }
}
