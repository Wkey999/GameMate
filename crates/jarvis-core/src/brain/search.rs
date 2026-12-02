//! Whitelisted live web guide search for newly released games (e.g. 《影之刃零》)
//! when local curated Wiki entries have no evidence. Gracefully returns empty on offline/block.

use super::http::{parse_http_url, winhttp_get_text};
use crate::protocol::NewsReference;
use crate::secrets::replace_file;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebEvidenceSnippet {
    pub title: String,
    pub snippet: String,
    pub domain: String,
    /// fetched_at 沿用 NewsReference 持久化格式（Unix 秒），消费端须转换其时钟单位。
    pub news_reference: Option<NewsReference>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewsTopic {
    Industry,
    Announcements,
    Copyright,
    EldenRingAnnouncements,
    EldenRingPatch,
    GtaViRelease,
    LynnVisionResults,
    LynnVisionSingaporeResults,
    MajorOverview(MajorEdition),
    Esports(EsportsFact),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MajorEdition {
    Singapore2026,
    Cologne2026,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EsportsFact {
    TeamStatus,
    Progress(MajorEdition),
    Champion(MajorEdition),
    MatchDetails(MajorEdition),
    GlobalRanking,
    Unsupported(EsportsUnavailable),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EsportsUnavailable {
    Event,
    Team,
    RankingSource,
    MatchDetails,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EsportsIntent {
    TeamStatus,
    Progress,
    Champion,
    GlobalRanking,
    Other,
}

#[derive(Default)]
struct EsportsContext {
    edition: Option<MajorEdition>,
    lvg: bool,
    intent: Option<EsportsIntent>,
    active: bool,
    ranking_hltv: bool,
}

pub(super) const SINGAPORE_SEARCH_CONTEXT: &str = "PGL Singapore Major 2026 CS2";
pub(super) const COLOGNE_SEARCH_CONTEXT: &str = "IEM Cologne Major 2026 CS2";
pub(super) const LVG_SEARCH_CONTEXT: &str = "Lynn Vision LVG CS2";

impl NewsTopic {
    pub(crate) fn is_esports_match_details(self) -> bool {
        matches!(self, Self::Esports(EsportsFact::MatchDetails(_)))
    }

    pub(crate) fn event_search_terms(self) -> Option<&'static str> {
        match self {
            Self::MajorOverview(MajorEdition::Singapore2026)
            | Self::Esports(EsportsFact::Progress(MajorEdition::Singapore2026) | EsportsFact::Champion(MajorEdition::Singapore2026))
            | Self::Esports(EsportsFact::MatchDetails(MajorEdition::Singapore2026))
            | Self::LynnVisionSingaporeResults | Self::Esports(EsportsFact::TeamStatus) =>
                Some(SINGAPORE_SEARCH_CONTEXT),
            Self::MajorOverview(MajorEdition::Cologne2026)
            | Self::Esports(EsportsFact::Progress(MajorEdition::Cologne2026) | EsportsFact::Champion(MajorEdition::Cologne2026) | EsportsFact::MatchDetails(MajorEdition::Cologne2026)) =>
                Some(COLOGNE_SEARCH_CONTEXT),
            Self::LynnVisionResults => Some(LVG_SEARCH_CONTEXT),
            _ => None,
        }
    }

    pub fn question(self) -> &'static str {
        match self {
            Self::Industry => "最近游戏圈有哪些值得关注的公开新闻？",
            Self::Announcements => "最近有哪些游戏新作正式公布？",
            Self::Copyright => "最近有什么关于游戏反盗版、破解圈或版权的公开报道？",
            Self::EldenRingAnnouncements => "艾尔登法环最近一条官方公告是什么？",
            Self::EldenRingPatch => "艾尔登法环最新的官方补丁是什么版本？",
            Self::GtaViRelease => "GTA VI 官方发售状态和已公布的平台是什么？",
            Self::LynnVisionResults => "LVG 最近已经结束的 CS2 比赛战绩怎么样？",
            Self::LynnVisionSingaporeResults => "LVG 在 PGL 新加坡 Major 的战绩怎么样？",
            Self::MajorOverview(MajorEdition::Singapore2026) => "PGL 新加坡 Major 是什么赛事？",
            Self::MajorOverview(MajorEdition::Cologne2026) => "IEM 科隆 Major 是什么赛事，结果怎么样？",
            Self::Esports(_) => "核对公开的电竞赛事或榜单资料。",
        }
    }

    pub fn is_game_announcement(self) -> bool {
        self.is_elden_ring_announcement() || self == Self::GtaViRelease
    }

    pub fn is_elden_ring_announcement(self) -> bool {
        matches!(self, Self::EldenRingAnnouncements | Self::EldenRingPatch)
    }

    pub fn is_available_while_playing(self) -> bool {
        self.is_lvg_results() || matches!(self, Self::GtaViRelease | Self::MajorOverview(_) | Self::Esports(_))
    }

    pub fn is_lvg_results(self) -> bool {
        matches!(self, Self::LynnVisionResults | Self::LynnVisionSingaporeResults)
    }

    pub fn is_direct_results_request(self, question: &str) -> bool {
        matches!(self, Self::Esports(EsportsFact::TeamStatus | EsportsFact::GlobalRanking))
            || self.is_lvg_results()
            && ["？", "?", "怎么样", "怎样", "如何", "咋样", "多少", "几比几", "赢了吗",
                "输了吗", "看看", "看一下", "看下", "给我看", "报一下"]
                .iter()
                .any(|cue| question.contains(cue))
    }
}

/// Track the user's subject and requested fact independently of prior replies.
/// This also makes a venue correction update the original question rather than
/// turning it into a fresh request for an event description.
pub fn resolve_esports_fact<'a>(
    question: &str,
    history: impl IntoIterator<Item = &'a str>,
) -> Option<NewsTopic> {
    let mut context = EsportsContext::default();
    let today = epoch_seconds() / DAY_SECONDS;
    for previous in history {
        context.resolve(previous, today);
    }
    context.resolve(question, today).map(NewsTopic::Esports)
}

impl EsportsContext {
    fn resolve(&mut self, question: &str, today: u64) -> Option<EsportsFact> {
        let text = question.trim().to_ascii_lowercase();
        let corrected_subject = ["我说的是", "我问的是", "我说的", "我问的"]
            .iter().find_map(|marker| text.rsplit_once(marker).map(|(_, rest)| rest))
            .unwrap_or(&text);
        let named_edition = major_edition(corrected_subject, None);
        let major_name = contains_any(&text, &["major", "特锦赛", "特级锦标赛", "妹劲", "妹勁", "妹竞"]);
        let lvg = mentions_lynn_vision(corrected_subject);
        let esports = named_edition.is_some() || major_name || lvg
            || contains_any(&text, &["cs2", "反恐精英", "vrs", "hltv"]);
        let correction = contains_any(&text, &["我说的是", "我问的是", "说的是", "不是科隆", "不是新加坡"]);
        let relative = contains_any(&text, &["现在", "目前", "正在", "这届", "本届", "这次"]);
        let points_to_event = contains_any(&text, &["这届", "那届", "本届", "这场", "那场"]);
        let compact: String = text.chars().filter(|ch| !ch.is_whitespace()).collect();
        let unnamed_current_event = contains_any(&compact, &[
            "现在在打的major", "目前在打的major", "正在打的major", "正在进行的major",
            "现在的major", "当前major", "本届major", "这届major", "那届major",
        ]);
        let unknown_named_event = major_name && named_edition.is_none()
            && !unnamed_current_event && !points_to_event;
        let intent = if lvg && text.contains("还在打") {
            Some(EsportsIntent::TeamStatus)
        } else {
            esports_intent(&text).or_else(|| {
                let scoped_results = (named_edition.is_some() && asks_for_match_results(&text))
                    || (self.edition.is_some() && is_match_results_followup(&text));
                (!lvg && scoped_results).then_some(EsportsIntent::Other)
            })
        };
        let lookup_followup = is_news_lookup_followup(&text)
            || (self.edition.is_some() && self.intent == Some(EsportsIntent::Other)
                && is_esports_retry_request(&text));

        if mentions_non_cs2_esport(corrected_subject)
            || (!esports && !(self.active && (intent.is_some() || lookup_followup)))
        {
            self.active = false;
            self.intent = None;
            self.lvg = false;
            self.edition = None;
            self.ranking_hltv = false;
            return None;
        }
        let was_active = self.active;
        self.active = true;
        let previous_edition = self.edition;
        if let Some(named) = named_edition {
            self.edition = Some(named);
        } else if unknown_named_event {
            // A different named major must not inherit the last supported venue.
            self.edition = None;
        }
        if lvg {
            self.lvg = true;
        } else if !was_active || contains_any(&text, &["战队", "队伍"])
            || text.split(|ch: char| !ch.is_ascii_alphanumeric()).any(|word| {
                matches!(word, "100t" | "g2" | "navi" | "mouz" | "faze" | "falcons" | "furia" | "vitality")
            })
        {
            self.lvg = false;
        }

        let intent = if (correction || lookup_followup) && matches!(intent, None | Some(EsportsIntent::Progress)) {
            self.intent.or(intent)
        } else {
            intent
        };
        self.intent = intent;
        if intent == Some(EsportsIntent::GlobalRanking) && !lookup_followup {
            self.ranking_hltv = text.contains("hltv");
        }
        if unknown_named_event && !matches!(intent, Some(EsportsIntent::GlobalRanking)) {
            return Some(EsportsFact::Unsupported(EsportsUnavailable::Event));
        }

        let edition = named_edition.or_else(|| {
            if relative && (major_name || intent == Some(EsportsIntent::TeamStatus)) {
                if lvg && !points_to_event && !text.starts_with('那') {
                    active_major(today).or(self.edition)
                } else {
                    self.edition.or_else(|| active_major(today))
                }
            } else {
                self.edition.or_else(|| (lvg && !major_name).then(|| active_major(today)).flatten())
            }
        });
        if edition.is_some() && (named_edition.is_some() || relative || lvg) {
            self.edition = edition;
        }
        match intent? {
            EsportsIntent::TeamStatus => Some(if self.lvg && edition == Some(MajorEdition::Singapore2026) {
                EsportsFact::TeamStatus
            } else if !self.lvg && let Some(edition) = edition {
                EsportsFact::MatchDetails(edition)
            } else {
                EsportsFact::Unsupported(if edition.is_some() { EsportsUnavailable::Team } else { EsportsUnavailable::Event })
            }),
            EsportsIntent::Champion => Some(edition.map_or(EsportsFact::Unsupported(EsportsUnavailable::Event), EsportsFact::Champion)),
            EsportsIntent::Progress => Some(edition.map_or(EsportsFact::Unsupported(EsportsUnavailable::Event), EsportsFact::Progress)),
            EsportsIntent::GlobalRanking => Some(if self.ranking_hltv {
                EsportsFact::Unsupported(EsportsUnavailable::RankingSource)
            } else {
                EsportsFact::GlobalRanking
            }),
            EsportsIntent::Other if previous_edition.is_some() || esports => Some(
                edition.map_or(
                    EsportsFact::Unsupported(EsportsUnavailable::MatchDetails),
                    EsportsFact::MatchDetails,
                )
            ),
            EsportsIntent::Other => None,
        }
    }
}

fn contains_any(text: &str, terms: &[&str]) -> bool {
    terms.iter().any(|term| text.contains(term))
}

pub(super) fn mentions_non_cs2_esport(text: &str) -> bool {
    contains_any(text, &[
        "nba", "英超", "足球", "篮球", "fifa", "世界杯", "valorant", "无畏契约",
        "dota", "英雄联盟", "lpl", "lck",
    ])
}

pub fn asks_for_unverified_game_fact(text: &str) -> bool {
    contains_any(text, &["最新", "最近", "现在", "目前", "已经", "今年", "什么时候", "几号"])
        && contains_any(text, &["补丁", "发售", "上市", "冠军", "战绩", "全球排名", "世界排名"])
        && contains_any(text, &["吗", "？", "?", "怎么样", "如何", "什么", "几号", "是谁", "哪个"])
}

fn esports_intent(text: &str) -> Option<EsportsIntent> {
    if esports_stage(text).is_some() && (asks_for_match_results(text)
        || contains_any(text, &["赛况", "谁赢", "谁输", "出线", "晋级", "淘汰", "对阵", "赛程", "什么时候", "呢"]))
    {
        Some(EsportsIntent::Other)
    } else if contains_any(text, &["淘汰", "晋级", "出线", "出局", "进下一阶段"]) {
        Some(EsportsIntent::TeamStatus)
    } else if contains_any(text, &["世界第一", "全球第一", "世界排名", "全球排名", "vrs榜", "vrs 排名"]) {
        Some(EsportsIntent::GlobalRanking)
    } else if contains_any(text, &["冠军", "夺冠", "谁赢了这届", "捧杯", "决赛比分", "谁赢了决赛"]) {
        Some(EsportsIntent::Champion)
    } else if contains_any(text, &["下一场", "下一个对手", "接下来打谁", "首战", "首轮", "参赛吗", "开始打比赛", "还有出现的可能", "还会出现", "实时比分", "正在比赛", "现在的比分", "谁在打", "对阵", "阵容"]) {
        Some(EsportsIntent::Other)
    } else if contains_any(text, &["赛程", "打到哪", "什么阶段", "哪个阶段", "现在在打", "正在打", "还在打", "目前打到", "还没开打", "什么时候打", "几号开打"]) {
        Some(EsportsIntent::Progress)
    } else {
        None
    }
}

pub(super) fn esports_stage(text: &str) -> Option<&'static [&'static str]> {
    const STAGES: &[&[&str]] = &[
        &["stage 1", "stage one", "first stage", "第一阶段", "第1阶段", "第 1 阶段"],
        &["stage 2", "stage two", "second stage", "第二阶段", "第2阶段", "第 2 阶段"],
        &["stage 3", "stage three", "third stage", "第三阶段", "第3阶段", "第 3 阶段"],
    ];
    STAGES.iter().copied().find(|stage| contains_any(text, stage))
}

pub(crate) fn is_esports_retry_request(question: &str) -> bool {
    let text = question.trim().trim_end_matches(['。', '！', '!', '？', '?', '呢', '吧']);
    let text = text.strip_prefix('你').unwrap_or(text);
    matches!(text, "怎么又没法查了" | "怎么查不到" | "再查一次" | "再查一下")
}

fn epoch_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// 所有联网门禁共用的否定词表：pipeline 必须调用这里，勿再复制一份，避免再次漂移。
pub(crate) fn declined_web_lookup(question: &str) -> bool {
    [
        "不要联网",
        "不联网",
        "别联网",
        "不用联网",
        "别上网",
        "不用上网",
        "不要上网",
        "别查",
        "不用查",
        "不要查",
        "别搜",
        "不用搜",
        "不要搜",
        "无需联网",
        "无需搜索",
    ]
    .iter()
    .any(|cue| question.contains(cue))
}

pub fn explicit_news_lookup(question: &str) -> bool {
    let text = question
        .trim()
        .trim_end_matches(['。', '！', '!', '？', '?']);
    // 明确拒绝查证时一律不查；「联网」是强信号，出现即视为要求查证。
    if declined_web_lookup(text) {
        return false;
    }
    if text.contains("联网") {
        return true;
    }
    [
        "联网查",
        "上网查",
        "上网搜",
        "网上搜",
        "网上查",
        "搜一下",
        "查一下",
        "查证一下",
        "核实一下",
        "搜一搜",
        "查一查",
        "去查一下",
        "联网验证",
        "联网核实",
        "帮我查",
        "帮我搜",
        "去搜",
        "搜搜",
        "搜索",
    ]
    .iter()
    .any(|cue| text.contains(cue))
        || is_news_lookup_followup(text)
}

pub fn is_news_lookup_followup(question: &str) -> bool {
    let text = question
        .trim()
        .trim_end_matches(['。', '！', '!', '？', '?', '呢', '吧', '呀', '啊', '呗', '嘛'])
        .trim();
    let text = ["那就", "那么", "那"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_start_matches(|ch: char| ch.is_whitespace() || matches!(ch, ',' | '，'));
    let text = text.strip_prefix('你').unwrap_or(text).trim_start();
    let text = text.strip_prefix("帮我").unwrap_or(text).trim_start();
    [
        "查",
        "去查",
        "可以查",
        "查查",
        "查看看",
        "查查看",
        "查一查",
        "查看一下",
        "查一下",
        "联网查一下",
        "上网查一下",
        "网上查一下",
        "搜一下",
        "搜搜",
        "搜搜看",
        "搜索一下",
        "去搜一下",
    ]
    .contains(&text)
}

pub fn normalize_elden_ring_patch_question(question: &str) -> String {
    if !["补丁", "更新", "版本"]
        .iter()
        .any(|cue| question.contains(cue))
    {
        return question.to_string();
    }
    for alias in ["返还", "反环", "法还", "发环", "发还"] {
        if let Some((before, after)) = question.split_once(alias) {
            let address = before.trim_matches(|ch: char| {
                ch.is_whitespace() || matches!(ch, ',' | '，' | '。' | ':')
            });
            if [
                "",
                "呃",
                "嗯",
                "哎",
                "啊",
                "那个",
                "请问",
                "我问下",
                "我问一下",
            ]
            .contains(&address)
                && [
                    "最新",
                    "的最新",
                    "最近",
                    "的最近",
                    "补丁",
                    "的补丁",
                    "更新",
                    "的更新",
                    "版本",
                    "的版本",
                ]
                .iter()
                .any(|cue| after.trim_start().starts_with(cue))
            {
                return format!("{before}法环{after}");
            }
        }
    }
    question.to_string()
}

pub fn game_news_topic(question: &str, previous_question: Option<&str>) -> Option<NewsTopic> {
    let lower = question.to_lowercase();
    let copyright = ["破解圈", "反盗版", "游戏版权", "denuvo"]
        .iter()
        .any(|term| lower.contains(term));
    let industry = ["游戏圈", "游戏行业", "游戏新闻", "游戏资讯"]
        .iter()
        .any(|term| lower.contains(term));
    let announcements = ["新作", "新游戏"].iter().any(|term| lower.contains(term))
        && [
            "公布", "官宣", "宣布", "发布", "哪些", "消息", "新闻", "动态", "资讯",
        ]
        .iter()
        .any(|term| lower.contains(term));
    let recent = [
        "最近",
        "最新",
        "今天",
        "近况",
        "本周",
        "这周",
        "这几天",
        "动态",
        "新闻",
        "资讯",
        "什么大事",
    ]
    .iter()
    .any(|term| lower.contains(term));
    let previous = previous_question.and_then(|text| game_news_topic(text, None));
    let gta_vi = [
        "gta6",
        "gta 6",
        "gtavi",
        "gta vi",
        "侠盗猎车手6",
        "侠盗猎车手 6",
        "侠盗猎车手六",
    ]
    .iter()
    .any(|name| lower.contains(name));
    let release = [
        "发售",
        "发行",
        "发售日",
        "上市",
        "上线",
        "发没发",
        "发布了",
        "什么时候发布",
        "何时发布",
        "出了没",
        "出了吗",
        "出没出",
        "什么时候出",
        "能玩了吗",
        "哪些平台",
        "什么平台",
    ]
    .iter()
    .any(|cue| lower.contains(cue));
    if gta_vi
        && release
        && !["破解", "盗版", "补丁", "更新了什么", "更新了哪些"]
            .iter()
            .any(|cue| lower.contains(cue))
    {
        return Some(NewsTopic::GtaViRelease);
    }
    let scores = asks_for_match_results(&lower);
    let singapore = lower.contains("新加坡") || lower.contains("singapore");
    let singapore_major = singapore
        && ["major", "特锦赛", "特级锦标赛"].iter().any(|term| lower.contains(term));
    let edition = if mentions_non_cs2_esport(&lower) {
        None
    } else {
        major_edition(&lower, previous)
    };
    let lvg_followup = ["它", "他们", "这队", "这个队", "那战绩", "最近战绩"]
        .iter()
        .any(|cue| lower.starts_with(cue))
        || lower.contains("它的战绩")
        || lower.contains("他们的战绩");
    if !mentions_non_cs2_esport(&lower)
        && (((scores || asks_for_recent_lvg_form(&lower)) && mentions_lynn_vision(&lower))
        || (scores && lvg_followup && previous_question.is_some_and(|text| mentions_lynn_vision(&text.to_ascii_lowercase())))
    ) {
        if edition == Some(MajorEdition::Cologne2026) {
            return None;
        }
        let at_major = singapore_major
            || (singapore && lower.contains("media"))
            || (!recent && previous == Some(NewsTopic::MajorOverview(MajorEdition::Singapore2026))
                && !["major", "挑战赛", "联赛", "公开赛", "杯", "iem", "blast"]
                    .iter()
                    .any(|term| lower.contains(term)));
        return Some(if at_major {
            NewsTopic::LynnVisionSingaporeResults
        } else {
            NewsTopic::LynnVisionResults
        });
    }
    if let Some(edition) = edition {
        let asks_for_results = scores || ["谁赢", "排名", "对阵", "晋级", "出线", "冠军"]
            .iter().any(|term| lower.contains(term));
        if edition == MajorEdition::Cologne2026 || !asks_for_results {
            return Some(NewsTopic::MajorOverview(edition));
        }
    }
    let elden_ring = ["艾尔登", "法环", "老头环", "elden ring"]
        .iter()
        .any(|term| lower.contains(term));
    let official_context =
        elden_ring || (!gta_vi && previous.is_some_and(NewsTopic::is_elden_ring_announcement));
    if official_context
        && (recent || explicit_news_lookup(question))
        && ["补丁", "更新", "版本"]
            .iter()
            .any(|term| lower.contains(term))
    {
        Some(NewsTopic::EldenRingPatch)
    } else if official_context && ["公告", "官宣"].iter().any(|term| lower.contains(term)) {
        Some(NewsTopic::EldenRingAnnouncements)
    } else if (recent || explicit_news_lookup(question)) && copyright {
        Some(NewsTopic::Copyright)
    } else if (recent
        || previous.is_some()
        || explicit_news_lookup(question)
        || lower.contains("新作公布"))
        && announcements
        || previous.is_some() && lower.contains("星座公布")
    {
        Some(NewsTopic::Announcements)
    } else if industry && (recent || explicit_news_lookup(question)) {
        Some(NewsTopic::Industry)
    } else if is_news_lookup_followup(question) {
        previous
    } else {
        None
    }
}

fn major_edition(text: &str, previous: Option<NewsTopic>) -> Option<MajorEdition> {
    let has_major_name = ["major", "特锦赛", "特级锦标赛", "妹劲", "妹勁", "妹竞"]
        .iter()
        .any(|term| text.contains(term));
    let previous_edition = match previous {
        Some(NewsTopic::MajorOverview(edition)) => Some(edition),
        _ => None,
    };
    let short_question = text.trim_end_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '?' | '？' | '。' | '!' | '！' | '呢' | '呀' | '啊')
    });
    let short_question = short_question.strip_prefix('那').unwrap_or(short_question).trim();
    let named_edition = if (has_major_name && ["科隆", "克隆", "cologne", "köln"]
        .iter().any(|place| text.contains(place)))
        || (previous_edition.is_some() && ["科隆", "克隆", "cologne", "köln"].contains(&short_question))
    {
        Some(MajorEdition::Cologne2026)
    } else if (has_major_name && (text.contains("新加坡") || text.contains("singapore")))
        || (previous_edition.is_some() && ["新加坡", "singapore"].contains(&short_question))
    {
        Some(MajorEdition::Singapore2026)
    } else if ["冠军是谁", "谁夺冠了", "谁赢了", "决赛比分", "什么时候打", "几号打"]
        .contains(&short_question)
    {
        previous_edition
    } else {
        None
    }?;

    let explicit_year = text
        .split(|ch: char| !ch.is_ascii_digit())
        .filter_map(|field| field.parse::<u16>().ok())
        .find(|year| (1900..=2100).contains(year));
    let relative_year = if text.contains("去年") { Some(-1) }
        else if text.contains("明年") { Some(1) }
        else if text.contains("今年") { Some(0) }
        else { None };
    let year = explicit_year.or_else(|| {
        let offset = relative_year?;
        let days = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs() / DAY_SECONDS;
        let year: u16 = format_day(days)?.get(..4)?.parse().ok()?;
        year.checked_add_signed(offset)
    });
    (year.is_none_or(|year| year == 2026)).then_some(named_edition)
}

pub(super) fn mentions_lynn_vision(text: &str) -> bool {
    text.contains("lynn vision") || text.contains("林视")
        || text.split(|ch: char| !ch.is_ascii_alphanumeric()).any(|word| word == "lvg")
}

fn asks_for_match_results(text: &str) -> bool {
    ["战绩", "战果", "赛果", "赛况", "比分", "比赛结果", "战况", "战过怎么样", "赢了吗", "输了吗",
        "打得怎么样", "打的怎么样", "打得怎样", "打的怎样", "打怎么样", "打得如何", "打的如何"]
        .iter()
        .any(|cue| text.contains(cue))
}

fn is_match_results_followup(text: &str) -> bool {
    let text = text.trim_end_matches(['。', '！', '!', '？', '?', '呢', '啊', '呀']);
    let text = ["那这届", "这届", "本届", "那"]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_start_matches([' ', '，', ',']);
    matches!(
        text,
        "最新战况" | "最新的战况" | "最新赛果" | "最新的赛果" | "赛况怎么样了"
            | "战况怎么样了" | "比分是多少" | "打得怎么样了" | "打的怎么样了"
    )
}

fn asks_for_recent_lvg_form(text: &str) -> bool {
    let Some((before, after)) = text.split_once("lvg") else {
        return false;
    };
    let after = after.trim_matches(|ch: char| {
        ch.is_whitespace() || matches!(ch, '。' | '？' | '?' | '！' | '!' | '呢' | '呀' | '啊' | '呗')
    });
    let (recent, question) = match after.strip_prefix("最近") {
        Some(rest) => (true, rest.trim_start()),
        None => (before.trim_end().ends_with("最近"), after),
    };
    recent && matches!(question, "怎样" | "怎么样" | "如何" | "咋样")
}

pub fn normalize_lvg_lookup(question: &str, previous_question: Option<&str>) -> Option<String> {
    let lower = question.to_ascii_lowercase();
    let contextual_alias = explicit_news_lookup(question)
        && previous_question.and_then(|text| game_news_topic(text, None))
            .is_some_and(NewsTopic::is_lvg_results);
    let (start, alias) = ["lvvg", "lvd"]
        .into_iter()
        .filter(|alias| *alias != "lvd" || contextual_alias)
        .flat_map(|alias| lower.match_indices(alias))
        .find(|(start, alias)| {
            !lower[..*start].ends_with(|ch: char| ch.is_ascii_alphanumeric())
                && !lower[*start + alias.len()..].starts_with(|ch: char| ch.is_ascii_alphanumeric())
        })?;
    let mut corrected = question.to_string();
    corrected.replace_range(start..start + alias.len(), "LVG");
    (asks_for_match_results(&corrected) || asks_for_recent_lvg_form(&corrected.to_ascii_lowercase()))
        .then_some(corrected)
}

const PGL_SINGAPORE_MAJOR_URL: &str = "https://www.pglesports.com/cs2/pgl-major-singapore-2026/";
const ESL_COLOGNE_MAJOR_URL: &str = "https://eslfaceitgroup.com/press/intel-extreme-masters-cologne-2026-major-breaks-records-as-the-most-watched-counter-strike-tournament-of-all-time/";

fn major_overview(edition: MajorEdition) -> WebEvidenceSnippet {
    let (title, source, url, published, summary) = match edition {
        MajorEdition::Singapore2026 => (
            "PGL 新加坡 Major 2026",
            "PGL · 官方赛事页",
            PGL_SINGAPORE_MAJOR_URL,
            "",
            "是 2026 年的 PGL 新加坡 Major，项目是 CS2。按 PGL 公布的安排，32 支队伍参加，比赛从 11 月 24 日到 12 月 13 日。12 月 10 到 13 日的淘汰赛在新加坡室内体育馆举行。",
        ),
        MajorEdition::Cologne2026 => (
            "IEM 科隆 Major 2026",
            "ESL FACEIT Group · 赛事赛后公告",
            ESL_COLOGNE_MAJOR_URL,
            "2026-06-21",
            "2026 年的 IEM 科隆 Major 是在德国科隆举办的 CS2 大赛，6 月 2 日开赛，6 月 21 日结束。决赛 Team Falcons 以 3 比 0 击败 FURIA，拿下队史首个 Major 冠军。",
        ),
    };
    WebEvidenceSnippet {
        title: title.to_string(),
        snippet: summary.to_string(),
        domain: source.to_string(),
        news_reference: Some(NewsReference {
            title: title.to_string(),
            source: source.to_string(),
            published_date: published.to_string(),
            url: url.to_string(),
            official: true,
            cached: true,
            fetched_at: 0,
        }),
    }
}

// The organizer's published calendar. Date-only intervals are reported as
// scheduled, never as proof that a particular match is live or completed.
const SINGAPORE_STAGES: &[(u8, u8, u8, u8, &str)] = &[
    (11, 24, 11, 27, "第一阶段"),
    (11, 28, 12, 1, "第二阶段"),
    (12, 2, 12, 6, "第三阶段"),
    (12, 10, 12, 13, "淘汰赛"),
];

fn date_2026(month: u8, day: u8) -> u64 {
    to_epoch_day(2026, usize::from(month - 1), usize::from(day)).expect("published Major date")
}

fn active_major(today: u64) -> Option<MajorEdition> {
    if (date_2026(11, 24)..=date_2026(12, 13)).contains(&today) {
        Some(MajorEdition::Singapore2026)
    } else if (date_2026(6, 2)..=date_2026(6, 21)).contains(&today) {
        Some(MajorEdition::Cologne2026)
    } else {
        None
    }
}

fn major_fact(edition: MajorEdition, fact: EsportsFact, today: u64) -> WebEvidenceSnippet {
    let mut evidence = major_overview(edition);
    if edition == MajorEdition::Singapore2026 {
        evidence.snippet = match fact {
            EsportsFact::Champion(_) if today < date_2026(12, 13) => {
                "按 PGL 公布的赛程，新加坡 Major 决赛安排在 12 月 13 日，冠军还未产生。".to_string()
            }
            EsportsFact::Champion(_) => {
                "PGL 公布的决赛日是 12 月 13 日。我手头的赛事资料没有已核实的决赛结果，无法确认冠军。".to_string()
            }
            _ => SINGAPORE_STAGES.iter()
                .find(|&&(start_month, start_day, end_month, end_day, _)| {
                    (date_2026(start_month, start_day)..=date_2026(end_month, end_day)).contains(&today)
                })
                .map_or_else(
                    || "按 PGL 公布的赛程，新加坡 Major 的比赛日期是 11 月 24 日到 12 月 13 日。现有赛程资料未列出今天正在进行的阶段。".to_string(),
                    |&(start_month, start_day, end_month, end_day, name)| {
                        format!("按 PGL 公布的赛程，新加坡 Major 今天应处于{name}，安排在 {start_month} 月 {start_day} 日到 {end_month} 月 {end_day} 日。具体哪场正在打还需要实时赛况。")
                    },
                ),
        };
    }
    evidence
}

const FRESH_SECONDS: u64 = 20 * 60;
const RETRY_SECONDS: u64 = 3 * 60;
const DAY_SECONDS: u64 = 86_400;

#[derive(Clone, Copy)]
struct NewsSource {
    id: &'static str,
    label: &'static str,
    endpoint: &'static str,
    article_host: &'static str,
    official: bool,
}

const STEAM_ELDEN_RING: NewsSource = NewsSource {
    id: "steam-elden-ring",
    label: "Steam · 艾尔登法环官方公告",
    endpoint: "https://api.steampowered.com/ISteamNews/GetNewsForApp/v2/?appid=1245620&count=30&maxlength=400&feeds=steam_community_announcements",
    article_host: "store.steampowered.com",
    official: true,
};

const BANDAI_ELDEN_RING: NewsSource = NewsSource {
    id: "bandai-elden-ring",
    label: "万代南梦宫 · 法环补丁公告",
    endpoint: "https://en.bandainamcoent.eu/elden-ring/elden-ring/news",
    article_host: "en.bandainamcoent.eu",
    official: true,
};

const ROCKSTAR_GTA_VI: NewsSource = NewsSource {
    id: "rockstar-gta-vi-release",
    label: "Rockstar Games · GTA VI 发售公告",
    endpoint: "https://www.rockstargames.com/VI/out-now",
    article_host: "www.rockstargames.com",
    official: true,
};

const GLHF_LYNN_VISION: NewsSource = NewsSource {
    id: "glhf-lynn-vision-results-v3",
    label: "GLHF · LVG 战绩",
    endpoint: "https://www.glhf.net/teams/126439-lynn-vision/",
    article_host: "www.glhf.net",
    official: false,
};

const LVG_RECENT_TITLE: &str = "LVG 最近 CS2 战绩";
const LVG_SINGAPORE_TITLE: &str = "LVG 新加坡 Major 战绩";
const LVG_STATUS_TITLE: &str = "LVG 新加坡 Major 阶段状态";
const VRS_BLOB: &str = "https://github.com/ValveSoftware/counter-strike_regional_standings/blob/main/live/";
const VRS_RAW: &str = "https://raw.githubusercontent.com/ValveSoftware/counter-strike_regional_standings/main/live/";
const VRS_DIRECTORY: &str = "https://api.github.com/repos/ValveSoftware/counter-strike_regional_standings/contents/live";
const VRS_BUNDLED_FILE: &str = "standings_global_2026_11_02.md";
const VALVE_VRS: NewsSource = NewsSource {
    id: "valve-vrs-global",
    label: "Valve · 全球 VRS 榜单",
    endpoint: VRS_DIRECTORY,
    article_host: "github.com",
    official: true,
};

fn vrs_date(filename: &str) -> Option<(&str, u64)> {
    let date = filename.strip_prefix("standings_global_")?.strip_suffix(".md")?;
    let mut fields = date.split('_');
    let year = fields.next()?;
    let month = fields.next()?;
    let day = fields.next()?;
    if year.len() != 4 || month.len() != 2 || day.len() != 2 || fields.next().is_some()
        || ![year, month, day].iter().all(|field| field.bytes().all(|ch| ch.is_ascii_digit())) {
        return None;
    }
    let month: usize = month.parse().ok()?;
    Some((year, to_epoch_day(year.parse().ok()?, month.checked_sub(1)?, day.parse().ok()?)?))
}

fn fetch_valve_ranking(today: u64) -> Option<NewsEntry> {
    let current_date = format_day(today)?;
    let current_year: u16 = current_date.get(..4)?.parse().ok()?;
    let first_year = if current_date.get(5..7)? == "01" { current_year - 1 } else { current_year };
    for year in (first_year..=current_year).rev() {
        let Ok(listing) = winhttp_get_text(&format!("{VRS_DIRECTORY}/{year}")) else { continue };
        let files: Vec<serde_json::Value> = serde_json::from_str(&listing).ok()?;
        let file = files.iter().filter_map(|file| {
            let name = file.get("name")?.as_str()?;
            let (file_year, day) = vrs_date(name)?;
            (file_year.parse::<u16>().ok()? == year && day <= today).then_some((name, day))
        }).max_by_key(|(_, day)| *day);
        if let Some((name, day)) = file {
            let markdown = winhttp_get_text(&format!("{VRS_RAW}{year}/{name}")).ok()?;
            return parse_valve_ranking(name, day, &markdown);
        }
    }
    None
}

fn parse_valve_ranking(name: &str, day: u64, markdown: &str) -> Option<NewsEntry> {
    let (year, expected_day) = vrs_date(name)?;
    let date = format_day(day)?;
    let header = format!("### Standings as of {}<br />", date.replace('-', "_"));
    if expected_day != day || markdown.lines().next()?.trim() != header {
        return None;
    }
    let (points, team) = markdown.lines().find_map(|line| {
        let mut fields = line.strip_prefix('|')?.split('|').map(str::trim);
        if fields.next()? != "1" { return None; }
        let points: u32 = fields.next()?.parse().ok()?;
        let team = fields.next()?;
        (!team.is_empty() && team.len() <= 80 && !team.contains(['<', '>'])).then_some((points, team))
    })?;
    Some(NewsEntry {
        title: "Valve CS2 全球 VRS 榜首".to_string(),
        snippet: format!("Valve 在 {date} 发布的 CS2 全球 VRS 榜单上，排名第一的是 {team}，{points} 分。"),
        url: format!("{VRS_BLOB}{year}/{name}"),
        day,
    })
}

struct LynnVisionMatch<'a> {
    timestamp: &'a str,
    day: u64,
    scoreline: String,
    singapore_major: bool,
    swiss_stage: Option<u8>,
    opponent: String,
    outcome: std::cmp::Ordering,
}

fn parse_lynn_vision_results(raw: &str) -> Vec<NewsEntry> {
    let mut matches: Vec<_> = raw
        .split("<li class=\"m\">")
        .skip(1)
        .filter_map(|row| parse_lynn_vision_match(row.split_once("</li>")?.0))
        .collect();
    matches.sort_by(|left, right| right.timestamp.cmp(left.timestamp));
    matches.dedup_by(|left, right| left.timestamp == right.timestamp && left.scoreline == right.scoreline);
    let mut entries: Vec<_> = [LVG_RECENT_TITLE, LVG_SINGAPORE_TITLE]
        .into_iter()
        .filter_map(|title| {
            let latest: Vec<_> = matches.iter()
                .filter(|entry| title == LVG_RECENT_TITLE || entry.singapore_major)
                .take(3)
                .collect();
            Some(NewsEntry {
                title: title.to_string(),
                snippet: latest.iter().map(|entry| entry.scoreline.as_str()).collect::<Vec<_>>().join("，"),
                url: GLHF_LYNN_VISION.endpoint.to_string(),
                day: latest.first()?.day,
            })
        })
        .collect();
    if let Some(status) = lvg_swiss_status(&matches) {
        entries.push(status);
    }
    entries
}

fn lvg_swiss_status(matches: &[LynnVisionMatch<'_>]) -> Option<NewsEntry> {
    use std::cmp::Ordering::{Equal, Greater, Less};
    let latest = matches.iter().find(|game| game.singapore_major)?;
    let stage = latest.swiss_stage?;
    let stage_games: Vec<_> = matches.iter()
        .filter(|game| game.swiss_stage == Some(stage))
        .collect();
    let mut opponents = std::collections::HashSet::new();
    if stage_games.len() > 5 || stage_games.iter().any(|game| {
        game.outcome == Equal || !opponents.insert(game.opponent.to_ascii_lowercase())
    }) {
        return None;
    }
    let wins = stage_games.iter().filter(|game| game.outcome == Greater).count();
    let losses = stage_games.iter().filter(|game| game.outcome == Less).count();
    if wins > 3 || losses > 3 {
        return None;
    }
    let result = match (wins, losses) {
        (_, 3) if latest.outcome == Less => "已在该阶段被淘汰。按 PGL 瑞士轮规则，三负出局。",
        (3, _) if latest.outcome == Greater => "已从该阶段晋级。按 PGL 瑞士轮规则，三胜晋级；后续阶段状态以更新的赛果为准。",
        (3, _) | (_, 3) => return None,
        _ => "现有记录未达到三胜或三负，暂不能确认晋级或淘汰。",
    };
    Some(NewsEntry {
        title: LVG_STATUS_TITLE.to_string(),
        snippet: format!("LVG 在新加坡 Major 第 {stage} 阶段的已查赛果为 {wins} 胜 {losses} 负，{result}最近一场是{}。", latest.scoreline),
        url: GLHF_LYNN_VISION.endpoint.to_string(),
        day: latest.day,
    })
}

fn parse_lynn_vision_match(row: &str) -> Option<LynnVisionMatch<'_>> {
    let time = row.split_once("<time ")?.1.split_once('>')?.0;
    if !time.contains("data-kind=\"results\"") || !row.contains("href=\"/cs2/\"") {
        return None;
    }
    let timestamp = time.split_once("datetime=\"")?.1.split_once('"')?.0;
    let (date, _) = timestamp.split_once('T')?;
    let mut date_parts = date.split('-');
    let year = date_parts.next()?.parse().ok()?;
    let month: usize = date_parts.next()?.parse().ok()?;
    let calendar_day: usize = date_parts.next()?.parse().ok()?;
    let day = to_epoch_day(year, month.checked_sub(1)?, calendar_day)?;
    let teams = row.split_once("<div class=\"teams\">")?.1.split_once("</div>")?.0;
    let (left, right) = teams.split_once("<span class=\"score\">")?;
    let (score, right) = right.split_once("</span>")?;
    let score = strip_html_tags(score);
    let (score_left, score_right) = score.split_once('–')?;
    let (score_left, score_right): (u16, u16) = (score_left.parse().ok()?, score_right.parse().ok()?);
    let left_is_lvg = left.contains("href=\"/teams/126439-lynn-vision/\"");
    let right_is_lvg = right.contains("href=\"/teams/126439-lynn-vision/\"");
    let (lvg_score, opponent_score, opponent_markup) = match (left_is_lvg, right_is_lvg) {
        (true, false) => (score_left, score_right, right),
        (false, true) => (score_right, score_left, left),
        _ => return None,
    };
    let opponent = strip_html_tags(opponent_markup.split_once("<span class=\"full\">")?.1.split_once("</span>")?.0);
    if opponent.is_empty() || opponent.len() > 80 {
        return None;
    }
    let outcome = lvg_score.cmp(&opponent_score);
    let result = match outcome {
        std::cmp::Ordering::Greater => "胜",
        std::cmp::Ordering::Less => "负",
        std::cmp::Ordering::Equal => "平",
    };
    Some(LynnVisionMatch {
        timestamp,
        day,
        scoreline: format!("{month}月{calendar_day}日 {lvg_score}比{opponent_score}{result}{opponent}"),
        singapore_major: row.contains("-pgl-major-singapore-2026"),
        swiss_stage: row.split_once("-pgl-major-singapore-2026-stage-")
            .and_then(|(_, stage)| stage.split('/').next()?.parse::<u8>().ok())
            .filter(|stage| (1..=3).contains(stage)),
        opponent,
        outcome,
    })
}

fn rockstar_gta_vi_release() -> NewsEntry {
    NewsEntry {
        title: "《GTA VI》正式发售".to_string(),
        snippet: "2026 年 11 月 19 日在 PS5 和 Xbox Series X|S 正式发售。".to_string(),
        url: ROCKSTAR_GTA_VI.endpoint.to_string(),
        day: rss_day("19 Nov 2026").expect("bundled GTA VI release date"),
    }
}

fn parse_rockstar_release(raw: &str) -> Vec<NewsEntry> {
    let page = raw.to_ascii_lowercase();
    if [
        "grand theft auto vi",
        "november 19, 2026",
        "now available",
        "playstation 5",
        "xbox series x",
    ]
    .iter()
    .all(|expected| page.contains(expected))
    {
        vec![rockstar_gta_vi_release()]
    } else {
        Vec::new()
    }
}

fn bundled_elden_ring_patch() -> NewsCache {
    // Publisher's launch notes list Steam as a target platform.
    NewsCache {
        entries: vec![NewsEntry {
            title: "《艾尔登法环》补丁 1.17.2".to_string(),
            snippet: "覆盖 Steam。游戏版本 1.17.2，规则版本 1.17.3。这次主要修复问题。".to_string(),
            url: "https://en.bandainamcoent.eu/elden-ring/news/elden-ring-patch-notes-version-1172"
                .to_string(),
            day: rss_day("20 Oct 2026").expect("built-in patch date"),
        }],
        ..NewsCache::default()
    }
}

const NEWS_FEEDS: &[NewsSource] = &[
    NewsSource {
        id: "playstation",
        label: "PlayStation Blog",
        endpoint: "https://blog.playstation.com/feed/",
        article_host: "blog.playstation.com",
        official: true,
    },
    NewsSource {
        id: "xbox",
        label: "Xbox Wire",
        endpoint: "https://news.xbox.com/en-us/feed/",
        article_host: "news.xbox.com",
        official: true,
    },
    NewsSource {
        id: "vgc",
        label: "Video Games Chronicle",
        endpoint: "https://www.videogameschronicle.com/feed/",
        article_host: "www.videogameschronicle.com",
        official: false,
    },
    NewsSource {
        id: "pc-gamer",
        label: "PC Gamer",
        endpoint: "https://www.pcgamer.com/rss/",
        article_host: "www.pcgamer.com",
        official: false,
    },
];

#[derive(Debug, Clone, Serialize, Deserialize)]
struct NewsEntry {
    title: String,
    snippet: String,
    url: String,
    day: u64,
}

#[derive(Default, Serialize, Deserialize)]
struct NewsCache {
    fetched_at: u64,
    checked_at: u64,
    entries: Vec<NewsEntry>,
}

impl NewsCache {
    fn should_refresh(&self, now: u64) -> bool {
        let ttl = if self.checked_at == self.fetched_at && !self.entries.is_empty() {
            FRESH_SECONDS
        } else {
            RETRY_SECONDS
        };
        self.checked_at == 0 || now.saturating_sub(self.checked_at) >= ttl || self.checked_at > now
    }
}

pub fn is_news_article_url(url: &str) -> bool {
    if url.contains('\\')
        || url.chars().any(char::is_whitespace)
        || url.chars().any(char::is_control)
    {
        return false;
    }
    parse_http_url(url).is_ok_and(|parsed| {
        parsed.is_https
            && parsed.port == 443
            && (NEWS_FEEDS
                .iter()
                .any(|source| source.article_host == parsed.host)
                || (STEAM_ELDEN_RING.article_host == parsed.host
                    && parsed
                        .path_and_query
                        .strip_prefix("/news/app/1245620/view/")
                        .is_some_and(|gid| {
                            !gid.is_empty() && gid.bytes().all(|byte| byte.is_ascii_digit())
                        }))
                || (BANDAI_ELDEN_RING.article_host == parsed.host
                    && parsed.path_and_query.starts_with("/elden-ring/news/"))
                || url == ROCKSTAR_GTA_VI.endpoint
                || url == GLHF_LYNN_VISION.endpoint
                || url.strip_prefix(VRS_BLOB).and_then(|path| path.split_once('/'))
                    .is_some_and(|(year, filename)| vrs_date(filename).is_some_and(|(file_year, _)| year == file_year))
                || matches!(url, PGL_SINGAPORE_MAJOR_URL | ESL_COLOGNE_MAJOR_URL))
    })
}

pub async fn search_recent_game_news(
    topic: NewsTopic,
    allow_network: bool,
) -> Vec<WebEvidenceSnippet> {
    if let NewsTopic::MajorOverview(edition) = topic {
        return vec![major_overview(edition)];
    }
    let now = epoch_seconds();
    match topic {
        NewsTopic::Esports(fact @ (EsportsFact::Progress(edition) | EsportsFact::Champion(edition))) => {
            return vec![major_fact(edition, fact, now / DAY_SECONDS)];
        }
        NewsTopic::Esports(EsportsFact::MatchDetails(_) | EsportsFact::Unsupported(_)) => return Vec::new(),
        _ => {}
    }
    let cache_dir = if cfg!(test) {
        None
    } else {
        dirs::data_local_dir().map(|dir| dir.join("GameJarvis").join("news_cache"))
    };
    let sources = match topic {
        NewsTopic::EldenRingPatch | NewsTopic::EldenRingAnnouncements => {
            std::slice::from_ref(&STEAM_ELDEN_RING)
        }
        NewsTopic::GtaViRelease => std::slice::from_ref(&ROCKSTAR_GTA_VI),
        NewsTopic::LynnVisionResults | NewsTopic::LynnVisionSingaporeResults => std::slice::from_ref(&GLHF_LYNN_VISION),
        NewsTopic::Esports(EsportsFact::TeamStatus) => std::slice::from_ref(&GLHF_LYNN_VISION),
        NewsTopic::Esports(EsportsFact::GlobalRanking) => std::slice::from_ref(&VALVE_VRS),
        _ => NEWS_FEEDS,
    };

    // Read prior successful results before refreshing, so a slow source cannot hide its cache.
    let mut available = tokio::task::spawn_blocking({
        let cache_dir = cache_dir.clone();
        move || {
            sources
                .iter()
                .copied()
                .map(|source| {
                    let cache = cache_dir
                        .as_deref()
                        .map(|dir| load_news_cache(&dir.join(format!("{}.json", source.id))))
                        .unwrap_or_default();
                    (source, cache, true)
                })
                .collect::<Vec<_>>()
        }
    })
    .await
    .unwrap_or_default();

    if allow_network {
        let mut requests = tokio::task::JoinSet::new();
        for (index, (source, cache, _)) in available.iter().enumerate() {
            if !cache.should_refresh(now) {
                continue;
            }
            let source = *source;
            let cache_path = cache_dir
                .as_deref()
                .map(|dir| dir.join(format!("{}.json", source.id)));
            requests.spawn_blocking(move || {
                let entries = if source.id == VALVE_VRS.id {
                    fetch_valve_ranking(now / DAY_SECONDS).into_iter().collect()
                } else { winhttp_get_text(source.endpoint).map_or_else(
                    |_| Vec::new(),
                    |raw| {
                        if source.id == STEAM_ELDEN_RING.id {
                            parse_steam_announcements(&raw)
                        } else if source.id == ROCKSTAR_GTA_VI.id {
                            parse_rockstar_release(&raw)
                        } else if source.id == GLHF_LYNN_VISION.id {
                            parse_lynn_vision_results(&raw)
                        } else {
                            parse_rss_news(&raw, source)
                        }
                    },
                ) };
                if let Some(path) = cache_path.as_deref() {
                    let mut persisted = load_news_cache(path);
                    if persisted.checked_at <= now {
                        persisted.checked_at = now;
                        if !entries.is_empty() {
                            persisted.fetched_at = now;
                            persisted.entries.clone_from(&entries);
                        }
                        if let Ok(bytes) = serde_json::to_vec(&persisted) {
                            let _ = replace_file(path, &bytes);
                        }
                    }
                }
                (index, entries)
            });
        }
        let lookup_budget = if matches!(topic, NewsTopic::Esports(_)) { 5_500 }
            else if topic.is_lvg_results() { 4_500 } else { 2_800 };
        let deadline = tokio::time::Instant::now() + Duration::from_millis(lookup_budget);
        while let Ok(Some(result)) = tokio::time::timeout_at(deadline, requests.join_next()).await {
            if let Ok((index, entries)) = result {
                if !entries.is_empty() {
                    available[index].1 = NewsCache {
                        fetched_at: now,
                        checked_at: now,
                        entries,
                    };
                    available[index].2 = false;
                }
            }
        }
    }
    if topic == NewsTopic::EldenRingPatch {
        available.push((BANDAI_ELDEN_RING, bundled_elden_ring_patch(), true));
    } else if topic == NewsTopic::Esports(EsportsFact::GlobalRanking)
        && available.iter().all(|(_, cache, _)| cache.entries.iter().all(|entry| {
            !matches_news_topic(entry, topic, now / DAY_SECONDS)
        }))
        && let Some((_, day)) = vrs_date(VRS_BUNDLED_FILE)
        && let Some(entry) = parse_valve_ranking(
            VRS_BUNDLED_FILE,
            day,
            "### Standings as of 2026_11_02<br />\n| 1 | 1960 | MOUZ |",
        )
    {
        available.push((
            VALVE_VRS,
            NewsCache { entries: vec![entry], ..NewsCache::default() },
            true,
        ));
    } else if topic == NewsTopic::GtaViRelease
        && available
            .iter()
            .all(|(_, cache, _)| cache.entries.is_empty())
    {
        available.push((
            ROCKSTAR_GTA_VI,
            NewsCache {
                entries: vec![rockstar_gta_vi_release()],
                ..NewsCache::default()
            },
            true,
        ));
    }
    let mut evidence = select_news(available, topic, now / DAY_SECONDS);
    if topic == NewsTopic::Esports(EsportsFact::TeamStatus) && !evidence.is_empty() {
        let mut rules = major_overview(MajorEdition::Singapore2026);
        rules.snippet = "PGL 公布的赛制为瑞士轮三胜晋级、三负淘汰。".to_string();
        if let Some(reference) = rules.news_reference.as_mut() {
            reference.title = "PGL 新加坡 Major 官方赛制".to_string();
        }
        evidence.push(rules);
    }
    evidence
}

pub fn esports_fact_reply(fact: EsportsFact, evidence: &[WebEvidenceSnippet], can_fetch: bool) -> String {
    match (fact, evidence.first()) {
        (EsportsFact::Unsupported(reason), _) => match reason {
            EsportsUnavailable::Event => "我还没有能核实这一届赛事的来源。当前有 2026 年的科隆和新加坡 Major 资料。".to_string(),
            EsportsUnavailable::Team => "我没有这支战队在所问赛事的阶段记录，无法确认晋级或淘汰。".to_string(),
            EsportsUnavailable::RankingSource => "我目前能查 Valve 的全球 VRS 榜单，缺少能核实的 HLTV 榜单。".to_string(),
            EsportsUnavailable::MatchDetails => "现有来源没有能确认这项比赛细节的数据。".to_string(),
        },
        (EsportsFact::TeamStatus, Some(entry)) => {
            let prefix = if entry.news_reference.as_ref().is_some_and(|reference| reference.cached) {
                "按上次缓存的赛果，"
            } else { "" };
            format!("{prefix}{}", entry.snippet)
        }
        (EsportsFact::GlobalRanking, Some(entry)) if entry.news_reference.as_ref().is_some_and(|reference| reference.cached) => {
            format!("我能核实的是手头这一期。{} 暂未确认有无更新的一期。", entry.snippet)
        }
        (_, Some(entry)) => entry.snippet.clone(),
        (EsportsFact::GlobalRanking, None) if can_fetch =>
            "这次没有取得可核实的 Valve 全球 VRS 榜单，现有缓存也不足以确认榜首。".to_string(),
        (EsportsFact::TeamStatus, None) if can_fetch =>
            "这次没有取到可以核实阶段和胜负的 LVG 赛果，无法确认是否晋级或淘汰。".to_string(),
        (EsportsFact::MatchDetails(_), None) =>
            "手头没有能确认这届赛事具体赛程或对阵的资料。可以说「联网查一下」核实。".to_string(),
        _ => "这次未联网，手头没有能确认这个问题的资料。".to_string(),
    }
}

pub fn official_patch_reply(reference: &NewsReference) -> String {
    let source_prefix = if reference.fetched_at == 0 {
        "随版本附带的官方公告记录是"
    } else if reference.cached {
        "上次查到的官方补丁是"
    } else {
        "官方公告显示，最新可查到的补丁是"
    };
    format!(
        "{source_prefix}{}。公告日期是 {}，原文在对话下方。",
        reference.title, reference.published_date
    )
}

pub fn official_gta_release_reply(reference: &NewsReference, question: &str) -> String {
    let lower = question.to_ascii_lowercase();
    if ["pc", "steam", "电脑"]
        .iter()
        .any(|term| lower.contains(term))
    {
        format!(
            "这份 Rockstar 公告没有给出 PC 版的发售日期。公告确认 GTA 6 于 {} 登陆 PS5 和 Xbox Series X|S。原文在对话下方。",
            reference.published_date
        )
    } else {
        format!(
            "发售了。Rockstar 公告确认，GTA 6 于 {} 登陆 PS5 和 Xbox Series X|S。原文在对话下方。",
            reference.published_date
        )
    }
}

pub fn lynn_vision_results_reply(topic: NewsTopic, evidence: &[WebEvidenceSnippet], network_allowed: bool) -> String {
    let scope = if topic == NewsTopic::LynnVisionSingaporeResults { "在新加坡 Major " } else { "" };
    if let Some((entry, reference)) = evidence.first().and_then(|entry| {
        entry.news_reference.as_ref().map(|reference| (entry, reference))
    }) {
        let status = if reference.cached { "上次查到的 GLHF 赛果" } else { "GLHF 刚查到的赛果" };
        format!("{status}显示，LVG {scope}{}。来源在对话下方。", entry.snippet)
    } else if network_allowed {
        format!("这次没从 GLHF 取到 LVG {scope}的已结束比赛，手头也没有对应的战绩缓存。")
    } else {
        "自动查询已关闭，手头没有 LVG 近期战绩缓存。你可以说「联网查一下」。".to_string()
    }
}

fn load_news_cache(path: &Path) -> NewsCache {
    std::fs::read(path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or_default()
}

fn select_news(
    sources: Vec<(NewsSource, NewsCache, bool)>,
    topic: NewsTopic,
    today: u64,
) -> Vec<WebEvidenceSnippet> {
    let mut ordered = sources
        .into_iter()
        .flat_map(|(source, cache, cached)| {
            cache
                .entries
                .into_iter()
                .filter(move |entry| {
                    is_news_article_url(&entry.url) && matches_news_topic(entry, topic, today)
                })
                .map(move |entry| (entry, source, cache.fetched_at, cached))
        })
        .collect::<Vec<_>>();
    ordered.sort_by_key(|(entry, _, _, _)| std::cmp::Reverse(entry.day));
    let mut seen = std::collections::HashSet::new();
    ordered
        .into_iter()
        .filter(|(entry, _, _, _)| seen.insert(entry.url.clone()))
        .take(if topic.is_game_announcement() { 1 } else { 4 })
        .filter_map(|(entry, source, fetched_at, cached)| {
            let published_date = format_day(entry.day)?;
            Some(WebEvidenceSnippet {
                title: entry.title.clone(),
                snippet: entry.snippet,
                domain: source.label.to_string(),
                news_reference: Some(NewsReference {
                    title: entry.title,
                    source: source.label.to_string(),
                    published_date,
                    url: entry.url,
                    official: source.official,
                    cached,
                    fetched_at,
                }),
            })
        })
        .collect()
}

fn matches_news_topic(entry: &NewsEntry, topic: NewsTopic, today: u64) -> bool {
    if let NewsTopic::Esports(fact) = topic {
        return entry.day <= today && match fact {
            EsportsFact::TeamStatus => entry.title == LVG_STATUS_TITLE,
            EsportsFact::GlobalRanking => today.saturating_sub(entry.day) <= 45
                && entry.url.starts_with(VRS_BLOB),
            _ => false,
        };
    }
    if entry.day > today + 1
        || (!topic.is_game_announcement() && topic != NewsTopic::LynnVisionSingaporeResults && today.saturating_sub(entry.day) > 14)
    {
        return false;
    }
    let terms = match topic {
        NewsTopic::Esports(_) => return false,
        NewsTopic::LynnVisionResults => return entry.title == LVG_RECENT_TITLE,
        NewsTopic::LynnVisionSingaporeResults => return entry.title == LVG_SINGAPORE_TITLE,
        NewsTopic::Industry | NewsTopic::EldenRingAnnouncements | NewsTopic::GtaViRelease | NewsTopic::MajorOverview(_) => {
            return true;
        }
        NewsTopic::Announcements => &[
            "announce",
            "unveil",
            "reveal",
            "new game",
            "new trailer",
            "debut",
            "launch",
        ][..],
        NewsTopic::Copyright => &[
            "denuvo",
            "anti-piracy",
            "anti-tamper",
            "anti piracy",
            "piracy",
            "copyright",
            "drm",
        ][..],
        NewsTopic::EldenRingPatch => &["patch", "hotfix", "update", "补丁", "修补", "版本更新"][..],
    };
    let text = if topic == NewsTopic::EldenRingPatch {
        entry.title.to_lowercase()
    } else {
        format!("{} {}", entry.title, entry.snippet).to_lowercase()
    };
    terms.iter().any(|term| text.contains(term))
}

fn parse_rss_news(xml: &str, source: NewsSource) -> Vec<NewsEntry> {
    xml.split("<item>")
        .skip(1)
        .take(40)
        .filter_map(|segment| {
            let (item, _) = segment.split_once("</item>")?;
            let title = strip_html_tags(rss_field(item, "title")?);
            let url = rss_field(item, "link")?.replace("&amp;", "&");
            let parsed = parse_http_url(&url).ok()?;
            if title.is_empty() || parsed.host != source.article_host || !is_news_article_url(&url)
            {
                return None;
            }
            Some(NewsEntry {
                title: title.chars().take(160).collect(),
                snippet: strip_html_tags(rss_field(item, "description").unwrap_or(""))
                    .chars()
                    .take(320)
                    .collect(),
                url,
                day: rss_day(rss_field(item, "pubDate")?)?,
            })
        })
        .collect()
}

fn parse_steam_announcements(raw: &str) -> Vec<NewsEntry> {
    let Ok(response) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let news = &response["appnews"];
    if news["appid"].as_u64() != Some(1245620) {
        return Vec::new();
    }
    let Some(items) = news["newsitems"].as_array() else {
        return Vec::new();
    };
    items
        .iter()
        .take(30)
        .filter_map(|item| {
            if item["feedname"].as_str() != Some("steam_community_announcements") {
                return None;
            }
            let id = item["gid"].as_str()?;
            let title = strip_html_tags(item["title"].as_str()?);
            if title.is_empty()
                || id.is_empty()
                || id.len() > 22
                || !id.bytes().all(|byte| byte.is_ascii_digit())
            {
                return None;
            }
            Some(NewsEntry {
                title: title.chars().take(160).collect(),
                snippet: strip_html_tags(item["contents"].as_str().unwrap_or(""))
                    .chars()
                    .take(320)
                    .collect(),
                url: format!("https://store.steampowered.com/news/app/1245620/view/{id}"),
                day: item["date"].as_u64()? / DAY_SECONDS,
            })
        })
        .collect()
}

fn rss_field<'a>(item: &'a str, tag: &str) -> Option<&'a str> {
    let (_, rest) = item.split_once(&format!("<{tag}>"))?;
    let (field, _) = rest.split_once(&format!("</{tag}>"))?;
    let field = field.trim();
    Some(
        field
            .strip_prefix("<![CDATA[")
            .and_then(|field| field.strip_suffix("]]>"))
            .unwrap_or(field),
    )
}

fn month_lengths(year: usize) -> [usize; 12] {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ]
}

fn rss_day(date: &str) -> Option<u64> {
    let mut fields = date
        .split_once(',')
        .map_or(date, |(_, tail)| tail)
        .split_whitespace();
    let day: usize = fields.next()?.parse().ok()?;
    let month_name = fields.next()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|&candidate| candidate == month_name)?;
    let year: usize = fields.next()?.parse().ok()?;
    to_epoch_day(year, month, day)
}

pub(super) fn to_epoch_day(year: usize, month: usize, day: usize) -> Option<u64> {
    if !(2000..=2100).contains(&year) {
        return None;
    }
    let lengths = month_lengths(year);
    if !(1..=*lengths.get(month)?).contains(&day) {
        return None;
    }
    Some(
        ((1970..year)
            .map(|year| month_lengths(year).iter().sum::<usize>())
            .sum::<usize>()
            + lengths[..month].iter().sum::<usize>()
            + day
            - 1) as u64,
    )
}

pub(super) fn format_day(day: u64) -> Option<String> {
    let mut remaining = usize::try_from(day).ok()?;
    for year in 1970..=2100 {
        let months = month_lengths(year);
        let year_days = months.iter().sum::<usize>();
        if remaining >= year_days {
            remaining -= year_days;
            continue;
        }
        for (month, days) in months.into_iter().enumerate() {
            if remaining < days {
                return Some(format!("{year:04}-{:02}-{:02}", month + 1, remaining + 1));
            }
            remaining -= days;
        }
    }
    None
}

const WHITELIST_DOMAINS: &[&str] = &[
    "gamersky.com",
    "bilibili.com",
    "taptap.cn",
    "xiaoheihe.cn",
    "fextralife.com",
];

fn percent_encode_utf8(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(*b, b'-' | b'_' | b'.' | b'~') {
            out.push(*b as char);
        } else if *b == b' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

pub(super) fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' {
            in_tag = false;
        } else if !in_tag {
            out.push(ch);
        }
    }
    out.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn extract_snippets_from_search_html(html: &str, max_items: usize) -> Vec<WebEvidenceSnippet> {
    let mut results = Vec::new();
    let mut cursor = 0usize;

    while results.len() < max_items {
        let Some(title_marker) = html[cursor..].find("result__a") else {
            break;
        };
        let title_start_region = cursor + title_marker;
        let Some(gt_offset) = html[title_start_region..].find('>') else {
            break;
        };
        let title_content_start = title_start_region + gt_offset + 1;
        let Some(title_end_offset) = html[title_content_start..].find("</a>") else {
            break;
        };
        let title_raw = &html[title_content_start..title_content_start + title_end_offset];
        let title = strip_html_tags(title_raw);

        let after_title = title_content_start + title_end_offset;
        let snippet_window = &html[after_title..html.len().min(after_title + 2000)];
        let snippet = if let Some(sm) = snippet_window.find("result__snippet") {
            if let Some(s_gt) = snippet_window[sm..].find('>') {
                let s_start = sm + s_gt + 1;
                let s_end = snippet_window[s_start..]
                    .find("</a>")
                    .or_else(|| snippet_window[s_start..].find("</div>"))
                    .unwrap_or(0);
                strip_html_tags(&snippet_window[s_start..s_start + s_end])
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let matched_domain = WHITELIST_DOMAINS
            .iter()
            .find(|&&d| {
                html[title_start_region..html.len().min(after_title + 2000)]
                    .to_ascii_lowercase()
                    .contains(d)
            })
            .copied()
            .unwrap_or("攻略白名单搜索");

        if !title.is_empty() {
            results.push(WebEvidenceSnippet {
                title,
                snippet,
                domain: matched_domain.to_string(),
                news_reference: None,
            });
        }
        cursor = after_title;
    }

    results
}

pub fn search_whitelisted_guides(game_name: &str, query: &str) -> Vec<WebEvidenceSnippet> {
    let site_filter = WHITELIST_DOMAINS
        .iter()
        .map(|d| format!("site:{d}"))
        .collect::<Vec<_>>()
        .join(" OR ");
    let full_query = format!("{game_name} {query} ({site_filter})");
    let url = format!(
        "https://html.duckduckgo.com/html/?q={}",
        percent_encode_utf8(&full_query)
    );

    match winhttp_get_text(&url) {
        Ok(html) => extract_snippets_from_search_html(&html, 3),
        Err(_) => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declined_web_lookup_is_the_single_shared_gate_word_list() {
        for cue in [
            "不要联网", "不联网", "别联网", "不用联网", "别上网", "不用上网", "不要上网",
            "别查", "不用查", "不要查", "别搜", "不用搜",
        ] {
            assert!(declined_web_lookup(cue), "{cue}");
            assert!(!explicit_news_lookup(cue), "{cue}");
        }
        assert!(!declined_web_lookup("联网验证一下"));
    }

    #[test]
    fn explicit_lookup_accepts_wuwa_verification_and_rejects_declines() {
        let request = "你联网验证一下呢，它不是轴里面有两苍或者一仓一语吗？";
        assert!(explicit_news_lookup(request), "{request}");
        for cue in [
            "上网搜一下",
            "查证一下",
            "核实一下",
            "搜一搜",
            "查一查",
            "去查一下",
            "联网验证",
            "联网核实",
        ] {
            assert!(explicit_news_lookup(cue), "{cue}");
        }
        for declined in [
            "不要联网",
            "不联网",
            "别联网",
            "不用联网",
            "别上网",
            "不用上网",
            "不要上网",
        ] {
            assert!(!explicit_news_lookup(declined), "{declined}");
        }
        // 泛词仍走原有的弱关键词强度逻辑，闲聊里出现「查」不该误触发。
        assert!(!explicit_news_lookup("我刚才查了一下今天天气"));
        assert!(!explicit_news_lookup("他查资料去了"));
    }

    #[test]
    fn routes_recent_game_news_and_keeps_speech_typo_contextual() {
        let earlier = "最近游戏圈有什么大事吗？";
        assert_eq!(game_news_topic(earlier, None), Some(NewsTopic::Industry));
        assert_eq!(
            game_news_topic("星座公布啊，你说说嘛", Some(earlier)),
            Some(NewsTopic::Announcements)
        );
        assert_eq!(game_news_topic("星座公布啊", None), None);
        assert_eq!(
            game_news_topic("最近破解圈很热闹吗", None),
            Some(NewsTopic::Copyright)
        );
        assert_eq!(
            game_news_topic("联网查一下", Some(earlier)),
            Some(NewsTopic::Industry)
        );
        assert_eq!(game_news_topic("网易的游戏很好玩", None), None);
        assert_eq!(
            game_news_topic("法环最新补丁是哪个版本", None),
            Some(NewsTopic::EldenRingPatch)
        );
        assert_eq!(
            game_news_topic("法环官方公告", None),
            Some(NewsTopic::EldenRingAnnouncements)
        );
        assert_eq!(
            game_news_topic("联网查一下", Some("法环最新补丁")),
            Some(NewsTopic::EldenRingPatch)
        );
        assert_eq!(game_news_topic("法环老寒腿怎么拿", None), None);
        assert!(!explicit_news_lookup(earlier));
    }

    #[test]
    fn routes_gta_vi_release_and_the_users_short_followup_to_rockstar() {
        let first = "现在GTA6发售了没有？";
        let followup = "你帮我查查看呢。";
        assert_eq!(game_news_topic(first, None), Some(NewsTopic::GtaViRelease));
        assert_eq!(
            game_news_topic(followup, Some(first)),
            Some(NewsTopic::GtaViRelease)
        );
        assert!(explicit_news_lookup(followup));
        let voice_question = "那GTA6发布了吗?";
        let voice_followup = "那你帮我查查看呢。";
        assert_eq!(game_news_topic(voice_question, None), Some(NewsTopic::GtaViRelease));
        assert_eq!(game_news_topic(voice_followup, Some(voice_question)), Some(NewsTopic::GtaViRelease));
        assert!(explicit_news_lookup(voice_followup));
        assert_eq!(game_news_topic("你帮我查看看呢。", Some(first)), Some(NewsTopic::GtaViRelease));
        assert_eq!(game_news_topic("帮我查网络怎么修", Some(first)), None);
        assert_eq!(game_news_topic("GTA6的破解进度怎么样", Some(first)), None);
        assert_eq!(
            game_news_topic("GTA VI 电脑版发售了吗？", None),
            Some(NewsTopic::GtaViRelease)
        );

        let raw = "Grand Theft Auto VI: Out Now. November 19, 2026. Now available for PlayStation 5 and Xbox Series X|S.";
        let entries = parse_rockstar_release(raw);
        assert_eq!(entries.len(), 1);
        assert!(
            parse_rockstar_release("Grand Theft Auto VI is coming November 19, 2026.").is_empty()
        );
        let results = select_news(
            vec![(
                ROCKSTAR_GTA_VI,
                NewsCache {
                    entries,
                    fetched_at: 100,
                    checked_at: 100,
                },
                false,
            )],
            NewsTopic::GtaViRelease,
            rss_day("29 Nov 2026").unwrap(),
        );
        let reference = results[0].news_reference.as_ref().unwrap();
        assert_eq!(reference.url, ROCKSTAR_GTA_VI.endpoint);
        assert!(is_news_article_url(&reference.url));
        assert!(!is_news_article_url(
            "https://www.rockstargames.com/other-game/"
        ));
        assert!(official_gta_release_reply(reference, first).starts_with("发售了"));
        assert!(
            official_gta_release_reply(reference, "PC版呢")
                .starts_with("这份 Rockstar 公告没有给出 PC 版")
        );
    }

    #[test]
    fn routes_and_extracts_lvg_results_without_using_scheduled_matches() {
        let route = Some(NewsTopic::LynnVisionResults);
        let mention = "嗯，你知道CS的战队LVG吗?";
        let request = "你现在去搜搜看LVG最近战绩怎么样呗。";
        assert_eq!(game_news_topic(mention, None), None);
        assert_eq!(game_news_topic(request, Some(mention)), route);
        assert_eq!(game_news_topic("它最近战绩怎么样？", Some(mention)), route);
        assert_eq!(game_news_topic("G2最近战绩怎么样？", Some(mention)), None);
        assert!(explicit_news_lookup(request));

        let row = |time, kind, teams| format!(
            "<li class=\"m\"><time datetime=\"{time}\" data-kind=\"{kind}\"></time><a href=\"/cs2/\">CS2</a><div class=\"teams\">{teams}</div></li>"
        );
        let loss = r#"<a href="/teams/129413-eternal-fire/"><span class="full">Eternal Fire</span></a><span class="score">2<i>–</i>0</span><a href="/teams/126439-lynn-vision/"><span class="full">Lynn Vision</span></a>"#;
        let win = r#"<a href="/teams/126439-lynn-vision/"><span class="full">Lynn Vision</span></a><span class="score">2<i>–</i>1</span><a href="/teams/other/"><span class="full">Other Team</span></a>"#;
        let raw = [
            row("2026-11-27T08:00:00Z", "results", win),
            row("2026-11-30T08:00:00Z", "upcoming", win),
            row("2026-11-29T08:22:12Z", "results", loss),
        ].concat();
        let parsed = parse_lynn_vision_results(&raw);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].snippet, "11月29日 0比2负Eternal Fire，11月27日 2比1胜Other Team");
        assert_eq!(parsed[0].day, rss_day("29 Nov 2026").unwrap());
        assert!(is_news_article_url(&parsed[0].url));
        assert!(!is_news_article_url("https://www.glhf.net/teams/other/"));

        let tournament_row = row("2026-11-24T06:00:00Z", "results", win)
            .replace("</li>", r#"<a href="/tournaments/22473-pgl-major-singapore-2026-stage-2/">PGL</a></li>"#);
        let parsed = parse_lynn_vision_results(&(raw + &tournament_row));
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[1].title, LVG_SINGAPORE_TITLE);
        assert_eq!(parsed[1].snippet, "11月24日 2比1胜Other Team");
    }

    #[test]
    fn resolves_lvd_in_an_explicit_followup_about_recent_lvg_results() {
        let first = "哎呀，最近LVG战绩怎么样？";
        let followup = "联网查一下最近LVD怎样。";
        let corrected = normalize_lvg_lookup(followup, Some(first)).unwrap();
        assert_eq!(corrected, "联网查一下最近LVG怎样。");
        assert_eq!(game_news_topic(&corrected, None), Some(NewsTopic::LynnVisionResults));
        assert_eq!(
            game_news_topic("联网查一下。", Some(&corrected)),
            Some(NewsTopic::LynnVisionResults)
        );
        assert!(explicit_news_lookup(&corrected));
        assert_eq!(normalize_lvg_lookup(followup, None), None);
        assert_eq!(normalize_lvg_lookup(followup, Some("G2最近战绩怎样？")), None);
        assert_eq!(normalize_lvg_lookup("联网查一下最近ALVD怎样。", Some(first)), None);
        assert_eq!(normalize_lvg_lookup("联网查一下LVD最近的阵容。", Some(first)), None);
        assert_eq!(game_news_topic("联网查一下LVG最近的阵容。", Some(first)), None);
    }

    #[test]
    fn routes_natural_result_requests_and_major_overview() {
        let alias = "LVVG战果怎么样?";
        let corrected = normalize_lvg_lookup(alias, None).unwrap();
        assert_eq!(corrected, "LVG战果怎么样?");
        assert_eq!(game_news_topic(&corrected, None), Some(NewsTopic::LynnVisionResults));
        let natural = "我想看看国内的LVG战队打的怎么样。";
        assert_eq!(game_news_topic(natural, None), Some(NewsTopic::LynnVisionResults));
        assert!(NewsTopic::LynnVisionResults.is_direct_results_request(natural));
        assert!(!NewsTopic::LynnVisionResults.is_direct_results_request("LVG战绩不错。"));
        assert_eq!(normalize_lvg_lookup("ALVVG战果怎么样？", None), None);
        assert_eq!(game_news_topic("G2打的怎么样？", None), None);
        assert_eq!(
            game_news_topic("你知道新加坡major吗?", None),
            Some(NewsTopic::MajorOverview(MajorEdition::Singapore2026))
        );
        assert_eq!(
            game_news_topic(natural, Some("你知道新加坡major吗?")),
            Some(NewsTopic::LynnVisionSingaporeResults)
        );
        assert_eq!(
            game_news_topic("哎，你帮我看看LVG新加坡media战过怎么样，有没有。", None),
            Some(NewsTopic::LynnVisionSingaporeResults)
        );
        assert_eq!(game_news_topic("新加坡Major谁赢了？", None), None);
        assert!(is_news_article_url(PGL_SINGAPORE_MAJOR_URL));
    }

    #[test]
    fn resolves_major_venue_changes_and_guards_the_edition_year() {
        let cologne = Some(NewsTopic::MajorOverview(MajorEdition::Cologne2026));
        let singapore = "你知道新加坡major吗？";
        assert_eq!(game_news_topic("那克隆 major呢。", Some(singapore)), cologne);
        assert_eq!(game_news_topic("那克隆呢。", Some(singapore)), cologne);
        assert_eq!(game_news_topic("2026年的克隆妹劲你都不知道啊。", None), cologne);
        assert_eq!(game_news_topic("那冠军是谁？", Some("那克隆 major呢。")), cologne);
        assert_eq!(game_news_topic("2016 年科隆 Major 冠军是谁？", Some(singapore)), None);
        assert_eq!(game_news_topic("我想克隆硬盘。", Some(singapore)), None);
        assert_eq!(game_news_topic("LVG 在科隆 Major 的战绩怎么样？", None), None);
        let cologne_summary = major_overview(MajorEdition::Cologne2026);
        assert!(cologne_summary.snippet.contains("Team Falcons 以 3 比 0 击败 FURIA"));
        let citation = cologne_summary.news_reference.unwrap();
        assert!(is_news_article_url(&citation.url));
        assert!(citation.official);
    }

    #[test]
    fn esports_corrections_retain_the_fact_and_current_requests_use_the_active_event() {
        let today = date_2026(11, 29);
        let mut context = EsportsContext::default();
        let cases = [
            ("你知道科隆 Major 吗？", None),
            ("LVG现在淘汰了吗？", Some(EsportsFact::TeamStatus)),
            ("不是科隆，我说的是现在在打的新加坡 major，你自己去查查不行吗？", Some(EsportsFact::TeamStatus)),
            ("联网查一下。", Some(EsportsFact::TeamStatus)),
            ("新加坡 Major 进行到哪个阶段？", Some(EsportsFact::Progress(MajorEdition::Singapore2026))),
            ("那这届冠军是谁？", Some(EsportsFact::Champion(MajorEdition::Singapore2026))),
            ("现在世界第一是哪个战队？", Some(EsportsFact::GlobalRanking)),
            ("HLTV 世界排名第一呢？", Some(EsportsFact::Unsupported(EsportsUnavailable::RankingSource))),
            ("联网查一下。", Some(EsportsFact::Unsupported(EsportsUnavailable::RankingSource))),
            ("新加坡 Major 还在打吗？", Some(EsportsFact::Progress(MajorEdition::Singapore2026))),
            ("我说的是奥斯汀 Major，冠军是谁？", Some(EsportsFact::Unsupported(EsportsUnavailable::Event))),
            ("现在在打的奥斯汀 Major 进行到哪了？", Some(EsportsFact::Unsupported(EsportsUnavailable::Event))),
            ("足球世界第一是谁？", None),
        ];
        for (question, expected) in cases {
            assert_eq!(context.resolve(question, today), expected, "{question}");
        }
        let mut context = EsportsContext::default();
        assert_eq!(context.resolve("CS2 现在的世界第一是谁？", today), Some(EsportsFact::GlobalRanking));
        assert!(asks_for_unverified_game_fact("这个新游戏现在发售了吗？"));
        assert!(!asks_for_unverified_game_fact("现在法环推荐哪个武器？"));
        let singapore = MajorEdition::Singapore2026;
        assert!(major_fact(singapore, EsportsFact::Progress(singapore), today).snippet.contains("第二阶段"));
        assert!(major_fact(singapore, EsportsFact::Champion(singapore), today).snippet.contains("还未产生"));
        assert!(major_fact(singapore, EsportsFact::Champion(singapore), date_2026(12, 13)).snippet.contains("无法确认冠军"));
    }

    #[test]
    fn esports_followups_follow_the_last_event_until_a_new_game_or_topic_is_named() {
        let mut context = EsportsContext::default();
        let today = date_2026(12, 2);
        context.resolve("新加坡 Major 是什么赛事？", today);
        for question in ["那100T还有出现的可能性吗？", "他们已经打完 Falcons，下一个对手是谁？", "联网查一下"] {
            assert_eq!(context.resolve(question, today),
                Some(EsportsFact::MatchDetails(MajorEdition::Singapore2026)), "{question}");
        }
        assert_eq!(context.resolve("我改问 100T 无畏契约的阵容", today), None);
        assert_eq!(context.resolve("那下一场呢？", today), None);
        context.resolve("新加坡 Major 呢？", today);
        context.resolve("今天晚饭吃什么？", today);
        assert_eq!(context.resolve("那下一场呢？", today), None);
    }

    #[test]
    fn verifies_same_stage_results_and_dated_rank_before_answering() {
        use std::cmp::Ordering::Less;
        let row = |timestamp, opponent: &str, stage| LynnVisionMatch {
            timestamp,
            day: date_2026(11, 29),
            scoreline: format!("0比2负{opponent}"),
            singapore_major: true,
            swiss_stage: Some(stage),
            opponent: opponent.to_string(),
            outcome: Less,
        };
        let mut rows = vec![row("3", "Eternal Fire", 2), row("2", "Nemiga", 2), row("1", "The MongolZ", 1)];
        assert!(lvg_swiss_status(&rows).unwrap().snippet.contains("暂不能确认"));
        rows[2].swiss_stage = Some(2);
        assert!(lvg_swiss_status(&rows).unwrap().snippet.contains("0 胜 3 负，已在该阶段被淘汰"));
        rows[2].opponent = rows[1].opponent.clone();
        assert!(lvg_swiss_status(&rows).is_none());

        let name = "standings_global_2026_11_02.md";
        let (_, day) = vrs_date(name).unwrap();
        let markdown = "### Standings as of 2026_11_02<br />\n| 2 | 1922 | Vitality | roster |\n| 1 | 1960 | MOUZ | roster |";
        let entry = parse_valve_ranking(name, day, markdown).unwrap();
        assert!(is_news_article_url(&entry.url));
        assert!(entry.snippet.contains("排名第一的是 MOUZ"));
        assert!(!matches_news_topic(&entry, NewsTopic::Esports(EsportsFact::GlobalRanking), day + 46));
        assert!(parse_valve_ranking(name, day + 1, markdown).is_none());
        assert!(!is_news_article_url(&format!("{VRS_BLOB}2025/{name}")));
    }

    #[test]
    fn keeps_recent_dated_reports_and_matches_the_requested_news_topic() {
        let today = rss_day("Sun, 29 Nov 2026 06:00:00 +0000").unwrap();
        let feed = r#"<rss><channel>
            <item><title><![CDATA[A studio announces a new game]]></title><link>https://blog.playstation.com/new-game/</link><pubDate>Sat, 28 Nov 2026 08:00:00 +0000</pubDate><description><![CDATA[<p>A public announcement.</p>]]></description></item>
            <item><title>A publisher removes Denuvo</title><link>https://blog.playstation.com/denuvo/</link><pubDate>Fri, 27 Nov 2026 10:00:00 +0000</pubDate></item>
            <item><title>An outdated announcement</title><link>https://blog.playstation.com/old/</link><pubDate>Sun, 01 Nov 2026 08:00:00 +0000</pubDate></item>
            <item><title>Untrusted source</title><link>https://bogus.example/</link><pubDate>Sat, 28 Nov 2026 08:00:00 +0000</pubDate></item>
            </channel></rss>"#;
        let source = NEWS_FEEDS[0];
        let parsed = parse_rss_news(feed, source);
        assert_eq!(parsed.len(), 3);
        let select = |topic| {
            select_news(
                vec![(
                    source,
                    NewsCache {
                        checked_at: 100,
                        fetched_at: 100,
                        entries: parsed.clone(),
                    },
                    true,
                )],
                topic,
                today,
            )
        };
        let all = select(NewsTopic::Industry);
        assert_eq!(all.len(), 2);
        let announcement = select(NewsTopic::Announcements);
        assert_eq!(announcement.len(), 1);
        let reference = announcement[0].news_reference.as_ref().unwrap();
        assert_eq!(reference.published_date, "2026-11-28");
        assert_eq!(reference.url, "https://blog.playstation.com/new-game/");
        assert!(reference.cached);
        assert_eq!(announcement[0].snippet, "A public announcement.");
        let copyright = select(NewsTopic::Copyright);
        assert_eq!(copyright.len(), 1);
        assert!(copyright[0].title.contains("Denuvo"));
    }

    #[test]
    fn steam_latest_patch_uses_official_posts_even_outside_industry_recency_window() {
        let raw = r#"{"appnews":{"appid":1245620,"newsitems":[
            {"gid":"120","title":"Community event","date":1793353140,"feedname":"steam_community_announcements"},
            {"gid":"119","title":"Patch Notes Version 1.17.2","date":1792497600,"feedname":"steam_community_announcements"},
            {"gid":"118","title":"Unofficial patch claims","date":1793353140,"feedname":"pcgamer"}
        ]}}"#;
        let entries = parse_steam_announcements(raw);
        assert_eq!(entries.len(), 2);
        let today = rss_day("Sun, 29 Nov 2026").unwrap();
        let articles = select_news(
            vec![(
                STEAM_ELDEN_RING,
                NewsCache {
                    entries,
                    fetched_at: 123,
                    checked_at: 123,
                },
                true,
            )],
            NewsTopic::EldenRingPatch,
            today,
        );
        let found = articles[0].news_reference.as_ref().unwrap();
        assert_eq!(found.title, "Patch Notes Version 1.17.2");
        assert_eq!(
            found.url,
            "https://store.steampowered.com/news/app/1245620/view/119"
        );
        assert!(found.official && found.cached);
        assert!(!is_news_article_url(
            "https://store.steampowered.com/news/app/other/view/119"
        ));
        assert!(!is_news_article_url(
            "https://www.pcgamer.com@untrusted.example/story/"
        ));
    }

    #[test]
    fn spoken_patch_question_uses_publisher_record_when_the_steam_listing_lags() {
        let recognized = "呃，返还最新的补丁是什么？";
        let corrected = normalize_elden_ring_patch_question(recognized);
        assert_eq!(corrected, "呃，法环最新的补丁是什么？");
        let topic = game_news_topic(&corrected, None).unwrap();
        assert_eq!(topic, NewsTopic::EldenRingPatch);
        assert_eq!(
            normalize_elden_ring_patch_question("请问，退款返还的最新版本记录在哪里"),
            "请问，退款返还的最新版本记录在哪里"
        );

        let older = NewsCache {
            fetched_at: 120,
            checked_at: 120,
            entries: vec![NewsEntry {
                title: "Patch Notes Version 1.17".to_string(),
                snippet: String::new(),
                url: "https://store.steampowered.com/news/app/1245620/view/1842212951300120"
                    .to_string(),
                day: rss_day("27 Aug 2026").unwrap(),
            }],
        };
        let results = select_news(
            vec![
                (STEAM_ELDEN_RING, older, false),
                (BANDAI_ELDEN_RING, bundled_elden_ring_patch(), true),
            ],
            topic,
            rss_day("29 Nov 2026").unwrap(),
        );
        let reference = results[0].news_reference.as_ref().unwrap();
        assert_eq!(reference.published_date, "2026-10-20");
        assert!(official_patch_reply(reference).contains("1.17.2"));
        assert!(is_news_article_url(&reference.url));
    }

    #[test]
    fn cache_retains_last_success_through_restart_and_retries_failures_sooner() {
        let path =
            std::env::temp_dir().join(format!("gamemate-news-test-{}.json", std::process::id()));
        let cache = NewsCache {
            fetched_at: 1000,
            checked_at: 1000,
            entries: vec![NewsEntry {
                title: "Patch 1.17.2".to_string(),
                snippet: String::new(),
                url: "https://store.steampowered.com/news/app/1245620/view/119".to_string(),
                day: 20_734,
            }],
        };
        replace_file(&path, &serde_json::to_vec(&cache).unwrap()).unwrap();
        let mut reopened = load_news_cache(&path);
        assert!(!reopened.should_refresh(1000 + FRESH_SECONDS - 1));
        assert!(reopened.should_refresh(1000 + FRESH_SECONDS));
        reopened.checked_at = 1000 + FRESH_SECONDS;
        replace_file(&path, &serde_json::to_vec(&reopened).unwrap()).unwrap();
        let reopened = load_news_cache(&path);
        assert!(!reopened.should_refresh(reopened.checked_at + RETRY_SECONDS - 1));
        assert!(reopened.should_refresh(reopened.checked_at + RETRY_SECONDS));
        assert_eq!(reopened.entries[0].title, "Patch 1.17.2");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn extracts_snippets_from_search_html() {
        let html = r#"
<div class="result">
  <a class="result__a" href="https://www.gamersky.com/handbook/202611/123.shtml">《影之刃零》全结局分支条件</a>
  <a class="result__snippet">想要解锁隐藏真结局需要完成主线前两个奇遇支线并击败红衣首领。</a>
</div>
"#;
        let items = extract_snippets_from_search_html(html, 3);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "《影之刃零》全结局分支条件");
        assert_eq!(items[0].domain, "gamersky.com");
        assert!(items[0].snippet.contains("隐藏真结局"));
    }
}
