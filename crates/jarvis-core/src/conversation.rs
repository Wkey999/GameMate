use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::brain::ChatTurn;
use crate::protocol::{GameAttachStatus, NewsReference, PersonaTone, QaEvidenceRecord};
use crate::secrets::replace_file;

const CONTEXT_TURNS: usize = 4;
const STORED_TURNS: usize = 120;
const STORED_TEXT_CHARS: usize = 3_000;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ConversationScope {
    tone: PersonaTone,
    game_id: Option<String>,
}

impl ConversationScope {
    pub(crate) fn new(tone: &PersonaTone, game: &GameAttachStatus) -> Self {
        let game_id = match game {
            GameAttachStatus::Attached { game_id, .. } => Some(game_id.clone()),
            _ => None,
        };
        Self {
            tone: tone.clone(),
            game_id,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct SavedTurn {
    scope: ConversationScope,
    id: String,
    timestamp_ms: u64,
    question: String,
    answer: String,
    refused: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    news_references: Vec<NewsReference>,
    #[serde(default)]
    requires_live_context: bool,
    #[serde(skip)]
    live_context_available: bool,
}

#[derive(Default)]
pub(crate) struct ConversationMemory {
    turns: Vec<SavedTurn>,
    path: Option<PathBuf>,
    pending: Vec<SavedTurn>,
    load_error: Option<String>,
    revision: u64,
}

impl ConversationMemory {
    #[cfg(not(test))]
    pub(crate) fn load_local() -> Self {
        let Some(dir) = dirs::data_local_dir() else {
            return Self {
                load_error: Some("无法定位本地应用数据目录".to_string()),
                ..Self::default()
            };
        };
        let path = dir.join("GameJarvis").join("conversation.json");
        Self::load(path.clone()).unwrap_or_else(|err| {
            tracing::warn!("conversation memory could not be loaded: {err}");
            Self {
                path: Some(path),
                ..Self::default()
            }
        })
    }

    fn load(path: PathBuf) -> io::Result<Self> {
        Ok(Self {
            turns: read_turns(&path)?,
            path: Some(path),
            ..Self::default()
        })
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn history(&self, scope: &ConversationScope) -> Vec<ChatTurn> {
        let mut context: Vec<_> = self
            .turns
            .iter()
            .rev()
            .filter(|turn| turn.is_usable_in(scope))
            .take(CONTEXT_TURNS)
            .map(|turn| ChatTurn {
                user: turn.question.clone(),
                assistant: turn.answer.clone(),
            })
            .collect();
        context.reverse();
        context
    }

    pub(crate) fn turn_count(&self, scope: &ConversationScope) -> usize {
        self.turns
            .iter()
            .filter(|turn| turn.is_usable_in(scope))
            .take(CONTEXT_TURNS)
            .count()
    }

    pub(crate) fn restored_records(&self) -> Vec<QaEvidenceRecord> {
        self.turns
            .iter()
            .rev()
            .take(20)
            .map(|turn| QaEvidenceRecord {
                id: turn.id.clone(),
                timestamp_ms: turn.timestamp_ms,
                question: turn.question.clone(),
                answer: turn.answer.clone(),
                screenshot_thumb_path: None,
                evidence_sources: vec!["本地对话记录".to_string()],
                first_token_ms: 0,
                refused: turn.refused,
                failure: None,
                news_references: turn.news_references.clone(),
                persona_tone: Some(turn.scope.tone.clone()),
                latency: None,
            })
            .collect()
    }

    pub(crate) fn record(
        &mut self,
        scope: ConversationScope,
        record: &QaEvidenceRecord,
        requires_live_context: bool,
    ) -> io::Result<bool> {
        if record.answer.trim().is_empty() {
            return Ok(false);
        }
        let turn = SavedTurn {
            scope,
            id: record.id.clone(),
            timestamp_ms: record.timestamp_ms,
            question: record.question.chars().take(STORED_TEXT_CHARS).collect(),
            answer: record.answer.chars().take(STORED_TEXT_CHARS).collect(),
            refused: record.refused,
            news_references: record.news_references.clone(),
            requires_live_context,
            live_context_available: true,
        };
        self.turns.push(turn.clone());
        trim_turns(&mut self.turns);
        let recovered = !self.pending.is_empty();
        if self.path.is_some() || self.load_error.is_some() {
            self.pending.push(turn);
            trim_turns(&mut self.pending);
        }
        self.commit(None)?;
        Ok(recovered)
    }

    pub(crate) fn clear(&mut self, scope: &ConversationScope) -> io::Result<Vec<String>> {
        let removed = self
            .turns
            .iter()
            .filter(|turn| &turn.scope == scope)
            .map(|turn| turn.id.clone())
            .collect();
        self.commit(Some(scope))?;
        self.revision = self.revision.wrapping_add(1);
        Ok(removed)
    }

    pub(crate) fn invalidate_live_context(&mut self) {
        for turn in self.turns.iter_mut().chain(self.pending.iter_mut()) {
            turn.live_context_available = false;
        }
    }

    fn commit(&mut self, cleared_scope: Option<&ConversationScope>) -> io::Result<()> {
        if let Some(error) = &self.load_error {
            return Err(io::Error::other(error.clone()));
        }
        let Some(path) = &self.path else {
            if let Some(scope) = cleared_scope {
                self.turns.retain(|turn| &turn.scope != scope);
            }
            return Ok(());
        };
        let _lock = write_lock(path)?;
        let mut turns = read_turns(path)?;
        let live_ids: std::collections::HashSet<_> = self
            .turns
            .iter()
            .filter(|turn| turn.live_context_available)
            .map(|turn| turn.id.as_str())
            .collect();
        for turn in &mut turns {
            turn.live_context_available = live_ids.contains(turn.id.as_str());
        }
        let ids: std::collections::HashSet<_> = turns.iter().map(|turn| turn.id.clone()).collect();
        turns.extend(
            self.pending
                .iter()
                .filter(|turn| !ids.contains(&turn.id))
                .cloned(),
        );
        if let Some(scope) = cleared_scope {
            turns.retain(|turn| &turn.scope != scope);
        }
        turns.sort_by_key(|turn| turn.timestamp_ms);
        trim_turns(&mut turns);
        let bytes = serde_json::to_vec(&turns).map_err(io::Error::other)?;
        replace_file(path, &bytes)?;
        self.turns = turns;
        self.pending.clear();
        Ok(())
    }
}

fn write_lock(path: &Path) -> io::Result<fs::File> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.try_lock().map_err(io::Error::from)?;
    Ok(lock)
}

fn read_turns(path: &Path) -> io::Result<Vec<SavedTurn>> {
    let mut turns = match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err),
    };
    trim_turns(&mut turns);
    Ok(turns)
}

fn trim_turns(turns: &mut Vec<SavedTurn>) {
    turns.drain(..turns.len().saturating_sub(STORED_TURNS));
}

impl SavedTurn {
    fn is_usable_in(&self, scope: &ConversationScope) -> bool {
        &self.scope == scope && (!self.requires_live_context || self.live_context_available)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumes_recent_turns_and_keeps_cleared_topics_cleared_after_restart() {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "gamemate-conversation-{}-{timestamp}.json",
            std::process::id()
        ));
        let tone = PersonaTone::TsundereTease;
        let idle = ConversationScope::new(&tone, &GameAttachStatus::NoGame);
        let other_persona =
            ConversationScope::new(&PersonaTone::ThanosBro, &GameAttachStatus::NoGame);
        let attached = ConversationScope::new(
            &tone,
            &GameAttachStatus::Attached {
                game_id: "elden_ring".to_string(),
                display_name: "法环".to_string(),
                save_tier: "T0".to_string(),
            },
        );
        let mut memory = ConversationMemory::load(path.clone()).unwrap();
        let record = |n: u64| QaEvidenceRecord {
            id: format!("qa-{n}"),
            timestamp_ms: n,
            question: format!("问题 {n}"),
            answer: format!("回答 {n}"),
            screenshot_thumb_path: None,
            evidence_sources: Vec::new(),
            first_token_ms: 0,
            refused: false,
            failure: None,
            news_references: Vec::new(),
            persona_tone: Some(tone.clone()),
            latency: None,
        };
        let legacy_lock = write_lock(&path).unwrap();
        assert!(memory.record(idle.clone(), &record(1), false).is_err());
        drop(legacy_lock);
        let mut another_window = ConversationMemory::load(path.clone()).unwrap();
        assert!(memory.record(idle.clone(), &record(2), false).unwrap());
        another_window
            .record(idle.clone(), &record(3), false)
            .unwrap();
        for n in 4..=5 {
            memory.record(idle.clone(), &record(n), false).unwrap();
        }
        memory.record(attached.clone(), &record(6), false).unwrap();
        memory
            .record(other_persona.clone(), &record(7), false)
            .unwrap();
        memory.record(idle.clone(), &record(8), true).unwrap();
        assert_eq!(memory.history(&idle).last().unwrap().assistant, "回答 8");
        drop(memory);

        let mut reopened = ConversationMemory::load(path.clone()).unwrap();
        let history = reopened.history(&idle);
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].user, "问题 2");
        assert_eq!(history[3].assistant, "回答 5");
        assert_eq!(reopened.restored_records()[0].id, "qa-8");
        assert_eq!(reopened.history(&attached)[0].user, "问题 6");
        assert_eq!(reopened.clear(&idle).unwrap().len(), 6);
        drop(reopened);

        let reopened = ConversationMemory::load(path.clone()).unwrap();
        assert!(reopened.history(&idle).is_empty());
        assert_eq!(reopened.history(&other_persona)[0].user, "问题 7");
        assert_eq!(reopened.history(&attached)[0].user, "问题 6");
        drop(reopened);
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_extension("lock")).unwrap();
    }
}
