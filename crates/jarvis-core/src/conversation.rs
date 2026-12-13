use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::brain::ChatTurn;
use crate::protocol::{
    ConversationArchive, GameAttachStatus, NewsReference, PersonaTone, QaEvidenceRecord,
};
use crate::secrets::replace_file;

mod dialogue;
mod focus;
mod recall;
mod summary;

const DIALOGUE_AGE_MS: u64 = 10 * 60_000;
const CONTEXT_TURNS: usize = 4;
const CASUAL_CONTEXT_TURNS: usize = 8;
const CASUAL_CONTEXT_CHARS: usize = 6_000;
pub(crate) const WEB_CONTEXT_TTL_MS: u64 = 10 * 60 * 1_000;
const STORED_TURNS: usize = 120;
const STORED_TEXT_CHARS: usize = 3_000;
const ARCHIVE_LIMIT: usize = 3;
const TOPICS_FILE: &str = "conversation-topics.json";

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
    #[serde(default)]
    topic: u64,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    casual: Option<bool>,
    #[serde(skip)]
    live_context_available: bool,
}

#[derive(Default)]
pub(crate) struct ConversationMemory {
    turns: Vec<SavedTurn>,
    active_topic: u64,
    path: Option<PathBuf>,
    pending: Vec<SavedTurn>,
    load_error: Option<String>,
    revision: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct TopicStore {
    active_topic: u64,
    turns: Vec<SavedTurn>,
}

#[derive(Clone, Copy)]
enum TopicChange {
    Delete(u64),
    Keep,
    New,
    Open(u64),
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
        let path = dir.join("GameJarvis").join(TOPICS_FILE);
        Self::load(path.clone()).unwrap_or_else(|err| {
            tracing::warn!("conversation memory could not be loaded: {err}");
            Self {
                path: Some(path),
                ..Self::default()
            }
        })
    }

    pub(crate) fn load(path: PathBuf) -> io::Result<Self> {
        let store = read_topics(&path)?;
        Ok(Self {
            turns: store.turns,
            active_topic: store.active_topic,
            path: Some(path),
            ..Self::default()
        })
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub(crate) fn history(&self, scope: &ConversationScope) -> Vec<ChatTurn> {
        self.history_since(scope, 0)
    }

    pub(crate) fn casual_history(&self, scope: &ConversationScope) -> Vec<ChatTurn> {
        self.casual_history_at(scope, epoch_ms())
    }
    pub(crate) fn active_topic_id(&self) -> u64 { self.active_topic }

    fn casual_history_at(&self, scope: &ConversationScope, now_ms: u64) -> Vec<ChatTurn> {
        let mut context: Vec<_> = self.casual_turns(scope, now_ms)
            .map(|turn| ChatTurn { user: turn.question.clone(), assistant: contextual_answer(turn) })
            .collect();
        context.reverse();
        context
    }

    fn casual_turns<'a>(&'a self, scope: &'a ConversationScope, now_ms: u64) -> impl Iterator<Item = &'a SavedTurn> {
        let mut remaining = CASUAL_CONTEXT_CHARS;
        let mut web_turns = 0;
        self.turns.iter().rev()
            .take_while(move |turn| turn.topic != self.active_topic || !reset_requested(&turn.question))
            .filter(move |turn| turn.topic == self.active_topic && turn.scope.tone == scope.tone
                && !turn.requires_live_context && !turn.refused
                // Only plain social chat can follow the player between games.
                && ((turn.casual == Some(true) && turn.news_references.is_empty())
                    || (&turn.scope == scope && (turn.casual != Some(false) || turn.recent_at(now_ms)))))
            .filter(move |turn| admit_references(turn, now_ms, &mut web_turns))
            .take(CASUAL_CONTEXT_TURNS)
            .take_while(move |turn| {
                let size = turn.question.chars().count() + contextual_answer(turn).chars().count();
                if size > remaining {
                    return false;
                }
                remaining -= size;
                true
            })
    }

    // A loading screen invalidates previous directions, but the player may
    // still refer to the event that just happened. Newest question first.
    pub(crate) fn recent_player_questions(&self, scope: &ConversationScope, now: u64) -> Vec<String> {
        self.turns.iter().rev()
            .filter(|turn| turn.topic == self.active_topic)
            .take_while(|turn| &turn.scope == scope
                && turn.timestamp_ms <= now && now - turn.timestamp_ms <= 90_000
                && !turn.refused && turn.news_references.is_empty()
                && !reset_requested(&turn.question))
            .take(3)
            .map(|turn| turn.question.clone())
            .collect()
    }

    pub(crate) fn history_since(&self, scope: &ConversationScope, since_ms: u64) -> Vec<ChatTurn> {
        let now_ms = epoch_ms();
        let mut web_turns = 0;
        let mut context: Vec<_> = self
            .turns
            .iter()
            .rev()
            .take_while(|turn| turn.topic != self.active_topic || !reset_requested(&turn.question))
            .filter(|turn| turn.topic == self.active_topic && turn.is_usable_in(scope) && turn.timestamp_ms >= since_ms)
            .filter(|turn| !turn.requires_live_context || turn.recent_at(now_ms))
            .filter(|turn| admit_references(turn, now_ms, &mut web_turns))
            .take(CONTEXT_TURNS)
            .map(|turn| ChatTurn {
                user: turn.question.clone(),
                assistant: contextual_answer(turn),
            })
            .collect();
        context.reverse();
        context
    }

    pub(crate) fn turn_count(&self, scope: &ConversationScope) -> usize {
        self.turns
            .iter()
            .filter(|turn| turn.topic == self.active_topic && turn.is_usable_in(scope))
            .take(CONTEXT_TURNS)
            .count()
            .max(self.casual_turns(scope, epoch_ms()).count())
    }

    /// Follow-up resolution may inspect only the last two turns, in this topic and scope.
    pub(crate) fn recent_web_context(&self, scope: &ConversationScope, now_ms: u64)
        -> Vec<(ChatTurn, Vec<NewsReference>)> {
        let mut turns: Vec<_> = self.turns.iter().rev()
            .take_while(|turn| turn.topic != self.active_topic || !reset_requested(&turn.question))
            .filter(|turn| turn.topic == self.active_topic && &turn.scope == scope)
            .take(2)
            .filter(|turn| !turn.requires_live_context && !turn.refused && fresh_web_turn(turn, now_ms))
            .map(|turn| (ChatTurn { user: turn.question.clone(), assistant: contextual_answer(turn) }, turn.news_references.clone()))
            .collect();
        turns.reverse();
        turns
    }

    /// Only scoped, recent turns with attached citations can supply reusable factual evidence.
    pub(crate) fn sourced_history_since(&self, scope: &ConversationScope, since_ms: u64) -> Vec<(ChatTurn, Vec<NewsReference>)> {
        let mut turns: Vec<_> = self.turns.iter().rev()
            .take_while(|turn| turn.topic != self.active_topic || !reset_requested(&turn.question))
            .filter(|turn| turn.topic == self.active_topic && turn.is_usable_in(scope) && turn.timestamp_ms >= since_ms)
            .take(CONTEXT_TURNS)
            .map(|turn| (ChatTurn { user: turn.question.clone(), assistant: turn.answer.clone() }, turn.news_references.clone()))
            .collect();
        turns.reverse();
        turns
    }

    pub(crate) fn restored_records(&self) -> Vec<QaEvidenceRecord> {
        self.turns
            .iter()
            .rev()
            .filter(|turn| turn.topic == self.active_topic)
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

    pub(crate) fn archives(&self) -> Vec<ConversationArchive> {
        let mut seen = HashSet::new();
        self.turns
            .iter()
            .rev()
            .filter(|turn| turn.topic != self.active_topic && seen.insert(turn.topic))
            .take(ARCHIVE_LIMIT)
            .map(|turn| ConversationArchive {
                id: turn.topic,
                title: turn.question.chars().take(48).collect(),
                updated_at_ms: turn.timestamp_ms,
            })
            .collect()
    }

    pub(crate) fn record(
        &mut self,
        scope: ConversationScope,
        record: &QaEvidenceRecord,
        requires_live_context: bool,
    ) -> io::Result<bool> {
        self.record_with_context(scope, record, requires_live_context, false)
    }

    pub(crate) fn record_with_context(
        &mut self,
        scope: ConversationScope,
        record: &QaEvidenceRecord,
        requires_live_context: bool,
        casual: bool,
    ) -> io::Result<bool> {
        if record.answer.trim().is_empty() {
            return Ok(false);
        }
        let turn = SavedTurn {
            topic: self.active_topic,
            scope,
            id: record.id.clone(),
            timestamp_ms: record.timestamp_ms,
            question: record.question.chars().take(STORED_TEXT_CHARS).collect(),
            // Keep an archive anchor without turning private reminder text into agent context.
            answer: if record.id.starts_with("reminder-") { "本地提醒请求已处理。".into() }
                else { record.answer.chars().take(STORED_TEXT_CHARS).collect() },
            refused: record.refused,
            news_references: record.news_references.clone(),
            requires_live_context,
            casual: Some(casual),
            live_context_available: true,
        };
        self.turns.push(turn.clone());
        trim_topic(&mut self.turns, self.active_topic);
        let recovered = !self.pending.is_empty();
        if self.path.is_some() || self.load_error.is_some() {
            self.pending.push(turn);
            trim_topic(&mut self.pending, self.active_topic);
        }
        self.commit(TopicChange::Keep)?;
        Ok(recovered)
    }

    pub(crate) fn delete_conversation_archive(&mut self, id: u64) -> io::Result<()> {
        self.commit(TopicChange::Delete(id))
    }

    pub(crate) fn switch_topic(&mut self, archive: Option<u64>) -> io::Result<()> {
        self.commit(archive.map_or(TopicChange::New, TopicChange::Open))?;
        self.revision = self.revision.wrapping_add(1);
        self.invalidate_live_context();
        Ok(())
    }

    pub(crate) fn invalidate_live_context(&mut self) {
        for turn in self.turns.iter_mut().chain(self.pending.iter_mut()) {
            turn.live_context_available = false;
        }
    }

    fn destination_topic(&self, turns: &[SavedTurn], change: TopicChange) -> io::Result<u64> {
        match change {
            TopicChange::Delete(id) if id == self.active_topic =>
                Err(io::Error::other("cannot delete the active topic")),
            TopicChange::Delete(_) | TopicChange::Keep => Ok(self.active_topic),
            TopicChange::Open(id) if self.archives().iter().any(|archive| archive.id == id) => {
                Ok(id)
            }
            TopicChange::Open(_) => Err(io::Error::new(
                io::ErrorKind::NotFound,
                "conversation archive unavailable",
            )),
            TopicChange::New => Ok(turns
                .iter()
                .map(|turn| turn.topic)
                .max()
                .unwrap_or_default()
                .max(self.active_topic)
                .saturating_add(1)),
        }
    }

    fn commit(&mut self, change: TopicChange) -> io::Result<()> {
        if let Some(error) = &self.load_error {
            return Err(io::Error::other(error.clone()));
        }
        let Some(path) = &self.path else {
            self.active_topic = self.destination_topic(&self.turns, change)?;
            if let TopicChange::Delete(id) = change {
                self.turns.retain(|t| t.topic != id);
                self.pending.retain(|t| t.topic != id);
            }
            return Ok(());
        };
        let _lock = write_lock(path)?;
        let TopicStore {
            active_topic,
            mut turns,
        } = read_topics(path)?;
        if active_topic != self.active_topic {
            return Err(io::Error::other("conversation changed in another window"));
        }
        let live_ids: HashSet<_> = self
            .turns
            .iter()
            .filter(|turn| turn.live_context_available)
            .map(|turn| turn.id.as_str())
            .collect();
        for turn in &mut turns {
            turn.live_context_available = live_ids.contains(turn.id.as_str());
        }
        let ids: HashSet<_> = turns.iter().map(|turn| turn.id.clone()).collect();
        turns.extend(
            self.pending
                .iter()
                .filter(|turn| !ids.contains(&turn.id))
                .cloned(),
        );
        if let TopicChange::Delete(id) = change {
            turns.retain(|t| t.topic != id);
        }
        turns.sort_by_key(|turn| turn.timestamp_ms);
        trim_topic(&mut turns, active_topic);
        let active_topic = self.destination_topic(&turns, change)?;
        let store = TopicStore {
            active_topic,
            turns,
        };
        let bytes = serde_json::to_vec(&store).map_err(io::Error::other)?;
        replace_file(path, &bytes)?;
        self.turns = store.turns;
        self.active_topic = store.active_topic;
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

fn read_topics(path: &Path) -> io::Result<TopicStore> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OnDisk {
        Topics(TopicStore),
        Legacy(Vec<SavedTurn>),
    }
    let contents = fs::read(path).or_else(|err| {
        if err.kind() == io::ErrorKind::NotFound
            && path.file_name().is_some_and(|name| name == TOPICS_FILE)
        {
            return fs::read(path.with_file_name("conversation.json"));
        }
        Err(err)
    });
    match contents {
        Ok(bytes) => match serde_json::from_slice(&bytes).map_err(io::Error::other)? {
            OnDisk::Topics(store) => Ok(store),
            OnDisk::Legacy(turns) => Ok(TopicStore {
                active_topic: 0,
                turns,
            }),
        },
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(TopicStore::default()),
        Err(err) => Err(err),
    }
}

fn trim_topic(turns: &mut Vec<SavedTurn>, topic: u64) {
    let mut remaining = turns
        .iter()
        .filter(|turn| turn.topic == topic)
        .count()
        .saturating_sub(STORED_TURNS);
    if remaining == 0 {
        return;
    }
    turns.retain(|turn| {
        if turn.topic != topic || remaining == 0 {
            return true;
        }
        remaining -= 1;
        false
    });
}

impl SavedTurn {
    fn recent_at(&self, now_ms: u64) -> bool {
        self.timestamp_ms <= now_ms && now_ms - self.timestamp_ms <= DIALOGUE_AGE_MS
    }

    fn is_usable_in(&self, scope: &ConversationScope) -> bool {
        &self.scope == scope && (!self.requires_live_context || self.live_context_available)
    }
}

fn epoch_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default().as_millis() as u64
}

pub(crate) fn reset_requested(question: &str) -> bool {
    ["忘记前面说的话", "忘掉前面的对话", "忘掉刚才的对话", "忘记刚才说的话"]
        .iter().any(|phrase| question.contains(phrase))
        && !["不要忘", "别忘", "不能忘"].iter().any(|phrase| question.contains(phrase))
}

fn local_references(turn: &SavedTurn) -> bool {
    !turn.news_references.is_empty()
        && turn.news_references.iter().all(|source| source.cached && source.fetched_at == 0)
}

// Count only usable web answers. A mixed list still needs every web source to be fresh.
fn admit_references(turn: &SavedTurn, now_ms: u64, web_turns: &mut usize) -> bool {
    if turn.news_references.is_empty() || local_references(turn) {
        return true;
    }
    if *web_turns >= 2 || !fresh_web_turn(turn, now_ms) {
        return false;
    }
    *web_turns += 1;
    true
}

fn fresh_web_turn(turn: &SavedTurn, now_ms: u64) -> bool {
    !turn.news_references.is_empty()
        && turn.news_references.iter().any(|source| source.fetched_at != 0)
        && turn.timestamp_ms <= now_ms
        && now_ms - turn.timestamp_ms < WEB_CONTEXT_TTL_MS
        && turn.news_references.iter().all(|source| {
            if source.fetched_at == 0 { return source.cached; }
            let fetched_ms = source.fetched_at.saturating_mul(1_000);
            source.fetched_at != 0 && fetched_ms <= now_ms && now_ms - fetched_ms < WEB_CONTEXT_TTL_MS
        })
}

fn contextual_answer(turn: &SavedTurn) -> String {
    if turn.news_references.is_empty() { return turn.answer.clone(); }
    let sources: Vec<_> = turn.news_references.iter().map(|source| format!(
        "{} | {} | {} | 发布={} | 抓取时间={}秒 | {} | {}", source.source, source.title, source.url,
        source.published_date, source.fetched_at, if source.cached { "缓存" } else { "当轮查证" },
        if source.official { "官方" } else { "公开资料" })).collect();
    format!("{}\n[带来源历史，仅供追问；联网资料限十分钟，本地引用未标抓取时间，不代表游戏实时或存档事实]\n{}",
        turn.answer, sources.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web_turn(scope: &ConversationScope, n: u64, at: u64) -> SavedTurn {
        SavedTurn {
            topic: 0, scope: scope.clone(), id: format!("web-{n}"), timestamp_ms: at,
            question: format!("大学 {n}"), answer: format!("公开资料 {n}"), refused: false,
            news_references: vec![NewsReference {
                title: "学校官网".into(), source: "离线来源".into(), url: "https://example.org/university".into(),
                published_date: "2026-12-06".into(), official: true, cached: true, fetched_at: at / 1_000,
            }], requires_live_context: false, casual: Some(false), live_context_available: true,
        }
    }

    #[test]
    fn local_lore_survives_chat_and_live_corrections_in_model_messages() {
        let scope = ConversationScope { tone: PersonaTone::PureTool, game_id: Some("pbz".into()) };
        let mut memory = ConversationMemory::default();
        let mut chat = web_turn(&scope, 24, 999_000);
        chat.question = "哪里都叫的图。".into();
        chat.answer = "先跳再冲".into();
        chat.casual = Some(true);
        chat.news_references.clear();
        memory.turns.push(chat);

        let question = "离别悲歌可用于别离残钩助魂。别离残沟是什么？";
        let answer = "别离残钩。主武器·双持。带架势的双钩，以守为攻；破盾。";
        let mut local = web_turn(&scope, 25, 1_000_000);
        local.question = question.into();
        local.answer = answer.into();
        local.news_references[0].fetched_at = 0;
        memory.turns.push(local);

        for (n, now, q, a) in [
            (26, 1_011_000, "好用吗？", "看你喜欢什么打法。"),
            (27, 1_018_000, "我说的是别地残沟好用吗？", "双钩适合防守反击。"),
            (28, 1_021_000, "我说的就是别离缠沟啊。", ""),
        ] {
            let history = memory.dialogue(&scope, now, q).unwrap();
            let casual = memory.casual_history_at(&scope, now);
            assert_eq!(casual[1].user, question);
            assert!(casual[1].assistant.starts_with(answer));
            assert!(casual.iter().all(|t| !t.assistant.contains("防守反击")));
            let messages = crate::brain::build_chat_messages("test", &history, serde_json::json!(q));
            assert_eq!(messages[2]["content"], "先跳再冲");
            assert_eq!(messages[3]["content"], question);
            assert_eq!(messages[4], serde_json::json!({"role":"assistant","content":answer}));
            assert_eq!(messages.last().unwrap()["content"], q);
            if n == 26 {
                assert_eq!(messages.len(), 6);
            }
            if n == 28 {
                assert_eq!(messages[7]["content"], "我说的是别地残沟好用吗？");
                assert!(messages[8]["content"].as_str().unwrap().contains("非当前实况"));
                break;
            }
            let mut next = web_turn(&scope, n, now);
            next.question = q.into();
            next.answer = a.into();
            next.news_references.clear();
            next.casual = Some(n == 26);
            next.requires_live_context = n == 27;
            memory.turns.push(next);
        }
    }

    #[test]
    fn ordinary_game_reply_is_scoped_recent_and_stops_at_refusal() {
        let scope = ConversationScope { tone: PersonaTone::PureTool, game_id: Some("a".into()) };
        let mut memory = ConversationMemory::default();
        let mut plain = web_turn(&scope, 1, 1_000);
        plain.news_references.clear();
        memory.turns.push(plain);
        assert_eq!(memory.casual_history_at(&scope, 601_000).len(), 1);
        assert!(memory.casual_history_at(&scope, 601_001).is_empty());
        let mut other = scope.clone();
        other.game_id = Some("b".into());
        assert!(memory.casual_history_at(&other, 2_000).is_empty());
        assert!(memory.dialogue(&other, 2_000, "靠谱吗").is_none());
        assert_eq!(memory.dialogue(&scope, 2_000, "靠谱吗").unwrap().len(), 1);
        memory.turns[0].requires_live_context = true;
        assert!(memory.history(&scope).is_empty());
        assert!(memory.dialogue(&scope, 601_001, "靠谱吗").unwrap().is_empty());
        memory.turns[0].refused = true;
        assert!(memory.dialogue(&scope, 2_000, "靠谱吗").unwrap().is_empty());
    }

    #[test]
    fn stale_mixed_and_excess_web_turns_do_not_cut_off_earlier_answers() {
        let scope = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::NoGame);
        let now = epoch_ms();
        let mut memory = ConversationMemory::default();
        let mut local = web_turn(&scope, 0, now - 5_000);
        local.news_references[0].fetched_at = 0;
        memory.turns.push(local.clone());
        for n in 1..=4 {
            let mut t = web_turn(&scope, n, now - (5 - n) * 1_000);
            if n == 3 {
                t.news_references[0].fetched_at = (now - WEB_CONTEXT_TTL_MS) / 1_000;
                t.news_references.extend(local.news_references.clone());
            }
            memory.turns.push(t);
        }
        for turns in [
            memory.dialogue(&scope, now, "靠谱吗？").unwrap(),
            memory.casual_history_at(&scope, now),
            memory.history_since(&scope, 0),
        ] {
            assert_eq!(turns.iter().map(|t| t.user.as_str()).collect::<Vec<_>>(),
                ["大学 0", "大学 2", "大学 4"]);
            for t in &turns[1..] {
                assert!(t.assistant.contains("发布=2026-12-06"));
                assert!(t.assistant.contains("抓取时间="));
            }
        }
    }

    #[test]
    fn reset_and_warp_bound_player_events_without_erasing_the_archive() {
        let scope = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::NoGame);
        let now = 1_000_000;
        let mut memory = ConversationMemory::default();
        for (n, q) in ["盖尔要塞怎么走", "呃，你忘记前面说的话吧", "我怎么被传送了？"].iter().enumerate() {
            let mut t = web_turn(&scope, n as u64, now);
            t.news_references.clear();
            t.question = q.to_string();
            t.casual = Some(true);
            t.requires_live_context = n == 2;
            memory.turns.push(t);
        }
        memory.invalidate_live_context();
        assert!(memory.history(&scope).is_empty());
        assert!(memory.casual_history(&scope).is_empty());
        assert_eq!(memory.recent_player_questions(&scope, now), ["我怎么被传送了？"]);
        assert!(memory.recent_player_questions(&scope, now + 90_001).is_empty());
        assert_eq!(memory.restored_records().len(), 3);
        assert!(!reset_requested("不要忘记前面说的话"));
    }

    #[test]
    fn casual_web_context_keeps_two_cited_turns_with_source_times_and_local_chat() {
        let scope = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::NoGame);
        let now = 1_000_000;
        let mut memory = ConversationMemory::default();
        memory.turns = (0..3).map(|n| web_turn(&scope, n, now - 1_000)).collect();
        let mut chat = web_turn(&scope, 9, now);
        chat.news_references.clear(); chat.casual = Some(true); chat.answer = "今天累了".into();
        memory.turns.push(chat);
        let history = memory.casual_history_at(&scope, now);
        assert_eq!(history.len(), 3);
        assert_eq!(history[0].user, "大学 1");
        assert_eq!(history[2].assistant, "今天累了");
        for turn in &history[..2] {
            for text in ["学校官网", "离线来源", "https://example.org/university", "2026-12-06",
                "抓取时间=999秒", "缓存", "不代表游戏实时或存档事实"] {
                assert!(turn.assistant.contains(text), "{text}");
            }
        }
    }

    #[test]
    fn web_context_expires_by_original_fetch_time_without_renewing_on_cached_answer() {
        let scope = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::NoGame);
        let at = 1_000_000;
        let mut memory = ConversationMemory::default();
        memory.turns.push(web_turn(&scope, 1, at));
        assert_eq!(memory.recent_web_context(&scope, at + WEB_CONTEXT_TTL_MS - 1).len(), 1);
        assert!(memory.casual_history_at(&scope, at + WEB_CONTEXT_TTL_MS).is_empty());
        memory.turns[0].timestamp_ms = at + WEB_CONTEXT_TTL_MS;
        assert!(memory.recent_web_context(&scope, at + WEB_CONTEXT_TTL_MS).is_empty());
        memory.turns[0].news_references[0].fetched_at = 0;
        assert!(memory.recent_web_context(&scope, at + WEB_CONTEXT_TTL_MS).is_empty());
        assert_eq!(memory.casual_history_at(&scope, at + WEB_CONTEXT_TTL_MS).len(), 1);
        memory.turns[0].news_references[0].cached = false;
        assert!(memory.casual_history_at(&scope, at + WEB_CONTEXT_TTL_MS).is_empty());
    }

    #[test]
    fn web_context_respects_topics_personas_game_scope_and_live_fact_boundary() {
        let scope = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::NoGame);
        let game = ConversationScope::new(&PersonaTone::PureTool, &GameAttachStatus::Attached {
            game_id: "elden_ring".into(), display_name: "法环".into(), save_tier: "T0".into(),
        });
        let other = ConversationScope::new(&PersonaTone::GentleBuddy, &GameAttachStatus::NoGame);
        let at = 1_000_000;
        let mut memory = ConversationMemory::default();
        memory.turns.push(web_turn(&scope, 1, at));
        assert!(memory.casual_history_at(&game, at).is_empty());
        assert!(memory.casual_history_at(&other, at).is_empty());
        memory.turns[0].requires_live_context = true;
        assert!(memory.casual_history_at(&scope, at).is_empty());
        assert!(memory.recent_web_context(&scope, at).is_empty());
        memory.turns[0].requires_live_context = false;
        memory.switch_topic(None).unwrap();
        assert!(memory.casual_history_at(&scope, at).is_empty());
        assert!(memory.recent_web_context(&scope, at).is_empty());
    }

    #[test]
    fn casual_history_keeps_six_turns_across_games_and_respects_context_limits() {
        let tone = PersonaTone::TsundereTease;
        let idle = ConversationScope::new(&tone, &GameAttachStatus::NoGame);
        let game = ConversationScope::new(&tone, &GameAttachStatus::Attached {
            game_id: "elden_ring".to_owned(),
            display_name: "法环".to_owned(),
            save_tier: "T0".to_owned(),
        });
        let other = ConversationScope::new(&PersonaTone::ThanosBro, &GameAttachStatus::NoGame);
        let mut memory = ConversationMemory::default();
        let record = |n: u64| QaEvidenceRecord {
            id: format!("chat-{n}"),
            timestamp_ms: n,
            question: format!("闲聊 {n}"),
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
        for n in 1..=6 {
            let scope = if n <= 3 { &idle } else { &game };
            memory.record_with_context(scope.clone(), &record(n), false, true).unwrap();
        }
        memory.record(game.clone(), &record(7), false).unwrap();
        let live = QaEvidenceRecord { timestamp_ms: epoch_ms(), ..record(8) };
        memory.record_with_context(game.clone(), &live, true, true).unwrap();
        memory.record_with_context(other.clone(), &record(9), false, true).unwrap();

        let context = memory.casual_history(&game);
        assert_eq!(context.len(), 6);
        assert_eq!(context[0].user, "闲聊 1");
        assert_eq!(context[5].user, "闲聊 6");
        assert_eq!(memory.casual_history(&other).len(), 1);
        assert_eq!(memory.history(&game).len(), 4);
        assert!(memory.history(&game).iter().all(|turn| turn.user != "闲聊 1"));

        for n in 10..=14 {
            memory.record_with_context(game.clone(), &record(n), false, true).unwrap();
        }
        assert_eq!(memory.casual_history(&game).len(), 8);
        assert_eq!(memory.turn_count(&game), 8);
        assert_eq!(memory.history(&game).len(), 4);
        let mut long = record(15);
        long.question = "甲".repeat(3_000);
        long.answer = "乙".repeat(3_000);
        memory.record_with_context(game.clone(), &long, false, true).unwrap();
        assert_eq!(memory.casual_history(&game).len(), 1);
        memory.switch_topic(None).unwrap();
        assert!(memory.casual_history(&game).is_empty());
    }

    #[test]
    fn resumes_recent_turns_and_keeps_cleared_topics_cleared_after_restart() {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "gamemate-conversation-{}-{timestamp}",
            std::process::id()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join(TOPICS_FILE);
        let legacy_path = dir.join("conversation.json");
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
        let mut memory = ConversationMemory::default();
        let base = epoch_ms() - 100;
        let record = |n: u64| QaEvidenceRecord {
            id: format!("qa-{n}"),
            timestamp_ms: base + n,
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
        memory.record(idle.clone(), &record(0), false).unwrap();
        let mut legacy_turns = serde_json::to_value(&memory.turns).unwrap();
        let legacy_turn = legacy_turns[0].as_object_mut().unwrap();
        legacy_turn.remove("topic");
        legacy_turn.remove("casual");
        let legacy_bytes = serde_json::to_vec(&legacy_turns).unwrap();
        fs::write(&legacy_path, &legacy_bytes).unwrap();
        let mut memory = ConversationMemory::load(path.clone()).unwrap();
        assert_eq!(memory.restored_records()[0].id, "qa-0");
        assert_eq!(memory.casual_history(&idle)[0].user, "问题 0");
        assert!(memory.casual_history(&attached).is_empty());
        let write_guard = write_lock(&path).unwrap();
        assert!(memory.record(idle.clone(), &record(1), false).is_err());
        drop(write_guard);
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
        reopened.switch_topic(None).unwrap();
        assert!(reopened.restored_records().is_empty());
        assert_eq!(reopened.archives()[0].id, 0);
        assert!(
            another_window
                .record(idle.clone(), &record(9), false)
                .is_err()
        );
        drop(reopened);

        let mut reopened = ConversationMemory::load(path.clone()).unwrap();
        assert!(reopened.history(&idle).is_empty());
        assert!(reopened.history(&other_persona).is_empty());
        assert!(reopened.history(&attached).is_empty());
        let archive = reopened.archives()[0].id;
        for n in 10..=13 {
            reopened.record(idle.clone(), &record(n), false).unwrap();
            reopened.switch_topic(None).unwrap();
        }
        reopened.switch_topic(None).unwrap();
        let archives = reopened.archives();
        assert_eq!(
            archives
                .iter()
                .map(|entry| entry.updated_at_ms)
                .collect::<Vec<_>>(),
            [base + 13, base + 12, base + 11]
        );
        assert!(reopened.switch_topic(Some(archive)).is_err());
        assert!(reopened.restored_records().is_empty());
        reopened.switch_topic(Some(archives[0].id)).unwrap();
        assert_eq!(reopened.restored_records()[0].id, "qa-13");
        assert_eq!(reopened.history(&idle)[0].assistant, "回答 13");
        reopened.record(idle, &record(14), false).unwrap();
        let reopened = ConversationMemory::load(path.clone()).unwrap();
        assert_eq!(
            reopened
                .history(&ConversationScope::new(&tone, &GameAttachStatus::NoGame))
                .len(),
            2
        );
        assert_eq!(fs::read(&legacy_path).unwrap(), legacy_bytes);
        drop(reopened);
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_file(legacy_path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
