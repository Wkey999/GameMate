use super::*;
use crate::protocol::GameNote;

impl MemoryStore {
    pub(crate) fn note(
        &self,
        key: &str,
        mut note: GameNote,
        action: &str,
        progress: Option<String>,
        goal: Option<String>,
        ms: i64,
    ) -> Result<GameNote> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(|_| DB_ERROR)?;
        let saved: Option<String> = tx
            .query_row("SELECT note FROM game_notes WHERE game=?", [key], |row| {
                row.get(0)
            })
            .optional()
            .map_err(|_| DB_ERROR)?;
        if let Some(raw) = saved {
            let id = note.game_id;
            note = serde_json::from_str(&raw).map_err(|_| DB_ERROR)?;
            note.game_id = id;
        }
        match action {
            "load" => return Ok(note),
            "save" => {
                if progress.is_none() && goal.is_none() {
                    return Err("memory_filtered");
                }
                if let Some(v) = progress {
                    note.progress = v.trim().into()
                }
                if let Some(v) = goal {
                    note.goal = v.trim().into();
                    note.completed = false
                }
                if note.progress.is_empty() && note.goal.is_empty() {
                    return Err("memory_filtered");
                }
                for value in [&note.progress, &note.goal] {
                    let lower = value.to_lowercase();
                    if value.chars().count() > 240
                        || !crate::memory_suggestion::safe_for_quote(value)
                        || [
                            "secret",
                            "apikey",
                            "api-key",
                            "bearer",
                            "sk-",
                            "cookie",
                            "授权码",
                            "账号",
                            "密碼",
                            "密鑰",
                            "://",
                            "ghp_",
                            "=",
                            "\\",
                            "助记词",
                        ]
                        .iter()
                        .any(|w| lower.contains(w))
                        || value
                            .split(|c: char| !c.is_ascii_alphanumeric())
                            .any(|s| s.len() >= 20)
                    {
                        return Err("memory_filtered");
                    }
                }
                note.source = "玩家确认".into();
                note.updated_ms = ms;
            }
            "mute" | "unmute" => note.muted = action == "mute",
            "complete" => {
                if note.goal.is_empty() {
                    return Err("no_goal");
                }
                note.goal.clear();
                note.completed = true;
                note.updated_ms = ms;
                note.source = "玩家确认 · 目标已完成".into();
            }
            "forget" => {
                note.progress.clear();
                note.goal.clear();
                note.source.clear();
                note.updated_ms = 0;
                note.completed = false;
            }
            _ => return Err("invalid_action"),
        }
        if key == "elden_ring" && matches!(action, "forget" | "complete" | "mute") {
            tx.execute("UPDATE scheduled_reminders SET cancelled_at_ms=?,text='' WHERE kind='boss_followup' AND fired_at_ms IS NULL AND cancelled_at_ms IS NULL",[ms]).map_err(|_|DB_ERROR)?;
        }
        if action == "forget" && !note.muted {
            tx.execute("DELETE FROM game_notes WHERE game=?", [key])
                .map_err(|_| DB_ERROR)?;
        } else {
            let raw = serde_json::to_string(&note).map_err(|_| DB_ERROR)?;
            tx.execute(
                "INSERT OR REPLACE INTO game_notes(game,note) VALUES(?,?)",
                params![key, raw],
            )
            .map_err(|_| DB_ERROR)?;
        }
        tx.commit().map_err(|_| DB_ERROR)?;
        Ok(note)
    }
}
