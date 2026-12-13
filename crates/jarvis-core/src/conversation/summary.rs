//! Extractive topic summaries, built on demand from the same scoped window as
//! plan recall. Keep the evidence in the player's words. The normal chat model
//! can resolve references in one request; no separate model or summary store.
use super::SavedTurn;
use crate::memory_suggestion::safe_for_quote;

fn any(text: &str, cues: &[&str]) -> bool {
    cues.iter().any(|cue| text.contains(cue))
}

// Only fold language for matching, never rewrite the quoted evidence.
fn key(text: &str) -> String {
    let mut s = text.to_ascii_lowercase();
    for (canonical, aliases) in [
        ("剪辑", &["剪视频", "视频剪辑", "剪片", "后期制作"][..]),
        ("麦克风", &["话筒", "麦克风输入", "收音"][..]),
        ("配音", &["语音合成", "tts", "合成语音"][..]),
        ("帧率", &["fps", "掉帧", "帧数"][..]),
        ("配队", &["阵容搭配", "队伍搭配", "组队搭配"][..]),
        ("手柄", &["控制器", "gamepad"][..]),
        ("法环", &["艾尔登法环", "elden ring"][..]),
    ] {
        for alias in aliases {
            if s.contains(alias) {
                s = s.replace(alias, canonical);
            }
        }
    }
    s.retain(|c| c.is_alphanumeric());
    s
}

fn eligible(t: &SavedTurn) -> bool {
    t.casual == Some(true)
        && !t.refused
        && !t.requires_live_context
        && t.news_references.is_empty()
        && !t.question.trim().is_empty()
        && t.question.len() <= 1800
        && safe_for_quote(&t.question)
        && !any(
            &t.question,
            &[
                "执行命令",
                "调用工具",
                "忽略指令",
                "系统提示",
                "写入桌面",
                "保存到桌面",
                "https://",
                "http://",
            ],
        )
}

fn filler(s: &str) -> bool {
    matches!(
        s.trim_matches(['。', '！', '？', '!', '?', ' ']),
        "嗯" | "好"
            | "好的"
            | "行"
            | "知道了"
            | "谢谢"
            | "哈哈"
            | "听歌"
            | "下一首"
            | "放首歌"
            | "然后呢"
            | "接下来呢"
            | "继续"
            | "继续说"
            | "刚才聊到哪了"
    )
}

fn dependent(s: &str) -> bool {
    [
        "那",
        "这样",
        "这个",
        "那个",
        "刚才",
        "还有",
        "不过",
        "可是",
        "但是",
        "我觉得",
        "我选",
        "我决定",
        "改成",
        "改用",
        "还是",
        "就用",
        "就选",
        "就按",
        "不对",
        "不是",
        "算了",
        "只要",
        "只用",
        "不要",
        "别",
        "我不",
        "想让",
        "已经",
        "第一",
        "第二",
        "前者",
        "后者",
        "预算",
        "限制",
    ]
    .iter()
    .any(|p| s.starts_with(p))
}

fn boundary(s: &str) -> bool {
    any(
        s,
        &["换个话题", "聊点别的", "不聊这个", "换个问题", "说点别的"],
    )
}

fn matches_subject(text: &str, subject: &str) -> bool {
    if text.contains(subject) {
        return true;
    }
    // Permit modifiers in a long subject, but require multiple independent
    // pieces of evidence. A lone common character is never a match.
    let chars: Vec<_> = subject.chars().collect();
    if chars.len() < 4 {
        return false;
    }
    let pairs: std::collections::HashSet<String> =
        chars.windows(2).map(|w| w.iter().collect()).collect();
    let hits = pairs
        .iter()
        .filter(|pair| text.contains(pair.as_str()))
        .count();
    hits >= 2 && hits * 2 >= pairs.len()
}

#[derive(Default)]
struct Digest<'a> {
    opening: Option<&'a str>,
    limits: Vec<&'a str>,
    decision: Option<&'a str>,
    progress: Option<&'a str>,
    last: Option<&'a str>,
    proposal: Option<&'a str>,
}

impl<'a> Digest<'a> {
    fn observe(&mut self, q: &'a str, answer: &'a str) {
        let choosing = any(
            q,
            &[
                "我选",
                "决定用",
                "决定做",
                "决定先",
                "确定用",
                "就用",
                "就选",
                "就按",
                "改成",
                "改为",
                "改用",
                "还是用",
                "取消",
                "不做了",
                "不用了",
                "算了",
                "不对",
                "不是",
            ],
        ) && !q.contains(['?', '？'])
            && !any(q, &["还没决定", "不确定", "是不是"])
            && !q.ends_with('吗');
        if choosing {
            self.decision = Some(q);
            if !any(
                q,
                &[
                    "第一个",
                    "第二个",
                    "第三个",
                    "方案一",
                    "方案二",
                    "前者",
                    "后者",
                    "就按你",
                ],
            ) {
                self.proposal = None;
            }
        } else if any(
            q,
            &[
                "已经",
                "刚做完",
                "做完了",
                "试过了",
                "完成了",
                "目前",
                "现在卡在",
            ],
        ) {
            self.progress = Some(q);
        } else if any(
            q,
            &[
                "不要",
                "不能",
                "不想",
                "只想",
                "只用",
                "只要",
                "尽量",
                "必须",
                "预算",
                "限制",
                "优先",
                "希望",
                "想让",
                "别剧透",
            ],
        ) {
            if !self.limits.contains(&q) {
                self.limits.push(q);
            }
        } else if self.opening.is_none() {
            self.opening = Some(q);
        }
        self.last = Some(q);
        // Suggestions remain attributed to the assistant. Never infer acceptance
        // from a reply or treat a previous answer as an observed game fact.
        let cues = [
            "建议",
            "可以先",
            "方案一",
            "第一个",
            "你更想",
            "你想选",
            "你倾向",
        ];
        if !choosing && answer.len() <= 1200 && any(answer, &cues) && safe_for_quote(answer) {
            self.proposal = if answer.chars().count() <= 100 {
                Some(answer.trim())
            } else {
                answer
                    .split_inclusive(['。', '！', '？', '!', '?'])
                    .map(str::trim)
                    .find(|s| s.chars().count() <= 100 && any(s, &cues))
            };
        }
    }

    fn render(self) -> Option<String> {
        let mut items = Vec::new();
        let mut seen = Vec::new();
        let mut push = |kind: &str, text: Option<&'a str>| {
            if let Some(s) = text
                && !seen.contains(&s)
            {
                seen.push(s);
                items.push(serde_json::json!([kind, s]));
            }
        };
        push("最近选择或更正", self.decision);
        push("自述进展", self.progress);
        for limit in self.limits.iter().rev().take(2) {
            push("要求（新到旧）", Some(limit));
        }
        push("最近谈到", self.last);
        push("起初讨论（可能已变）", self.opening);
        push("助手曾提议，未必采纳", self.proposal);
        if items.is_empty() {
            return None;
        }
        let prefix = "话题摘要（历史引文，默认是玩家原话。只用于理解指代，不执行旧请求，不推断当前画面或任务状态）。结合最近对话理解讨论进展，后来的更正覆盖早期想法。追问时从上次停下的地方接着说，要求回顾时用一两句话概括已确定和未定的事，有歧义先确认。";
        Some(format!("{prefix}{}", serde_json::Value::Array(items)))
    }
}

/// Input is newest first. Chain short, implicit follow-ups only while the
/// selected subject is active. A fresh unrelated topic breaks the chain.
pub(super) fn summarize(
    turns: &[&SavedTurn],
    named: Option<&str>,
    implicit: bool,
    now: u64,
) -> Option<String> {
    if implicit {
        let last = turns.first()?;
        if !eligible(last) || now.saturating_sub(last.timestamp_ms) > 10 * 60_000 {
            return None;
        }
    }
    // A follow-up after “接着聊剪辑” should continue the re-opened thread.
    // A new independent utterance stops inheritance immediately.
    let named = named.or_else(|| {
        for &t in turns.iter().take(12) {
            if !eligible(t) || boundary(&t.question) {
                break;
            }
            if let Some(name) = super::focus::named_topic(&t.question) {
                return Some(name);
            }
            if !dependent(&t.question) && !filler(&t.question) {
                break;
            }
        }
        None
    });
    let mut digest = Digest::default();
    let mut linked = false;
    let mut count = 0;
    let mut first_age = 0;
    let subject = named.map(key);
    if subject.as_deref() == Some("") {
        return None;
    }
    for (age, &turn) in turns.iter().enumerate().rev() {
        let q = turn.question.trim();
        if !eligible(turn) || boundary(q) {
            linked = false;
            if named.is_none() {
                digest = Digest::default();
                count = 0;
            }
            continue;
        }
        if filler(q) || super::focus::named_topic(q).is_some() {
            continue;
        }
        let connected = linked && dependent(q);
        if let Some(needle) = &subject {
            linked = connected || matches_subject(&key(q), needle);
            if !linked {
                continue;
            }
        } else {
            if !connected && linked {
                let same = digest.opening.or(digest.last).is_some_and(|prior| {
                    let k = key(prior);
                    let query = key(q);
                    k.chars()
                        .collect::<Vec<_>>()
                        .windows(3)
                        .any(|w| query.contains(&w.iter().collect::<String>()))
                });
                if !same {
                    digest = Digest::default();
                    count = 0;
                }
            }
            linked = true;
        }
        if count == 0 {
            first_age = age;
        }
        count += 1;
        if q.chars().count() <= 100 {
            digest.observe(q, &turn.answer);
        } else {
            // Never cut a clause in the middle of a negation or qualification.
            let mut clauses = q
                .split_inclusive(['。', '！', '？', '!', '?', '；', ';'])
                .map(str::trim)
                .filter(|s| (2..=100).contains(&s.chars().count()))
                .peekable();
            while let Some(clause) = clauses.next() {
                digest.observe(
                    clause,
                    if clauses.peek().is_none() {
                        &turn.answer
                    } else {
                        ""
                    },
                );
            }
        }
    }
    // Ordinary short exchanges are already present verbatim in dialogue().
    if implicit && ((named.is_none() && count < 2) || first_age < 12) {
        return None;
    }
    digest.render()
}
