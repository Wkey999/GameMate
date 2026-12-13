//! Short-lived, bounded history for generation only. Never use this to select
//! screenshots, approve tools, resolve web sources or infer current location.
use super::*;

const MAX_PAIRS: usize = 12;
const LIVE_AGE: u64 = 90_000;

// Keep both the topic and the final qualification/question. A pasted long
// message should not evict the exchange immediately before it.
fn excerpt(value: &str, limit: usize) -> String {
    let mut chars = value.chars();
    if chars.clone().nth(limit).is_none() {
        return value.to_owned();
    }
    let tail = limit / 3;
    let mut text: String = chars.by_ref().take(limit - tail - 1).collect();
    text.push('…');
    text.extend(chars.rev().take(tail).collect::<Vec<_>>().into_iter().rev());
    text
}

impl ConversationMemory {
    /// None allows fallback, e.g. social chat across games. Some(empty) is a boundary.
    pub(crate) fn dialogue(
        &self,
        scope: &ConversationScope,
        now: u64,
        question: &str,
    ) -> Option<Vec<ChatTurn>> {
        if reset_requested(question) {
            return Some(Vec::new());
        }
        let mut pairs = Vec::new();
        let mut remaining = CASUAL_CONTEXT_CHARS;
        let mut crossed_scene = false;
        let mut web_turns = 0;
        let mut skipped_web = false;
        for turn in self
            .turns
            .iter()
            .rev()
            .filter(|t| t.topic == self.active_topic)
        {
            if reset_requested(&turn.question) || turn.refused {
                return Some(chronological(pairs));
            }
            if turn.scope != *scope {
                break;
            }
            if !turn.recent_at(now) {
                // An expired live answer must not re-enter via the routing history.
                if turn.requires_live_context {
                    return Some(chronological(pairs));
                }
                break;
            }
            let live = turn.requires_live_context;
            // A long pause alone is not a map change. In the same scene the
            // user can still ask what we said two minutes ago.
            let invalid = live && !turn.live_context_available;
            if invalid {
                crossed_scene = true;
                // Carry the player's reported event through the loading screen,
                // never old routes, screenshot guesses or names of stale targets.
                if now - turn.timestamp_ms > LIVE_AGE {
                    break;
                }
                if ![
                    "被传送",
                    "开了宝箱",
                    "打开了箱子",
                    "刚打死",
                    "刚击败",
                    "刚捡到",
                ]
                .iter()
                .any(|needle| turn.question.contains(needle))
                {
                    break;
                }
            } else if crossed_scene {
                break;
            }
            if !invalid && !admit_references(turn, now, &mut web_turns) {
                skipped_web = true;
                continue;
            }
            if remaining < 128 || pairs.len() == MAX_PAIRS {
                break;
            }
            let budget = match pairs.len() {
                0..=1 => 1400,
                2..=4 => 540,
                _ => 220,
            }
            .min(remaining);
            let user = excerpt(&turn.question, budget / 2);
            let assistant = if invalid {
                "（场景已变化，只保留玩家描述的事件。）".into()
            } else {
                let prefix = if live {
                    "【当时的回答，非当前实况】"
                } else {
                    ""
                };
                let available = budget - user.chars().count() - prefix.chars().count();
                let answer = if turn.news_references.is_empty() || local_references(turn) {
                    turn.answer.clone()
                } else {
                    contextual_answer(turn)
                };
                format!("{prefix}{}", excerpt(&answer, available))
            };
            remaining -= user.chars().count() + assistant.chars().count();
            pairs.push(ChatTurn { user, assistant });
        }
        if pairs.is_empty() && !crossed_scene && !skipped_web {
            None
        } else {
            Some(chronological(pairs))
        }
    }
}

fn chronological(mut turns: Vec<ChatTurn>) -> Vec<ChatTurn> {
    turns.reverse();
    turns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> ConversationScope {
        ConversationScope {
            tone: PersonaTone::PureTool,
            game_id: Some("elden_ring".into()),
        }
    }

    fn turn(q: &str, a: &str, live: bool) -> SavedTurn {
        SavedTurn {
            scope: scope(),
            topic: 0,
            id: q.into(),
            timestamp_ms: 1_000,
            question: q.into(),
            answer: a.into(),
            casual: Some(!live),
            refused: false,
            requires_live_context: live,
            live_context_available: true,
            news_references: vec![],
        }
    }

    #[test]
    fn follow_up_keeps_both_sides_across_routes_in_actual_model_messages() {
        let mut m = ConversationMemory::default();
        m.turns
            .push(turn("别剧透，我只想拿道具", "只提示下一步。", false));
        m.turns
            .push(turn("前面这个箱子是干嘛的？", "我不确定，先别开。", true));
        let q = "那你为什么这么说？";
        let h = m.dialogue(&scope(), 2_000, q).unwrap();
        let messages = crate::brain::build_chat_messages("test", &h, serde_json::json!(q));
        assert_eq!(messages[1]["content"], "别剧透，我只想拿道具");
        assert!(
            messages[4]["content"]
                .as_str()
                .unwrap()
                .contains("我不确定，先别开。")
        );
        assert_eq!(messages[5]["content"], q);
    }

    #[test]
    fn warp_keeps_event_not_previous_route_and_reset_cuts_history() {
        let mut m = ConversationMemory::default();
        m.turns.push(turn("在哪", "盖尔要塞", true));
        m.turns.push(turn("我怎么被传送了？", "从正门出去。", true));
        m.invalidate_live_context();
        let h = m.dialogue(&scope(), 2_000, "怎么出去").unwrap();
        assert_eq!(h.len(), 1);
        assert_eq!(h[0].user, "我怎么被传送了？");
        assert!(!h[0].assistant.contains("正门"));
        assert!(
            m.dialogue(&scope(), 100_000, "怎么出去")
                .unwrap()
                .is_empty()
        );
        m.turns.push(turn("忘记前面说的话", "好", false));
        assert!(m.dialogue(&scope(), 2_000, "然后呢").unwrap().is_empty());
    }

    #[test]
    fn pause_does_not_erase_a_prior_reply_or_reuse_it_after_a_scope_change() {
        let mut m = ConversationMemory::default();
        m.turns
            .push(turn("这两个选哪个", "我建议第二个，保留第一个备用。", true));
        let h = m.dialogue(&scope(), 121_000, "那第一个呢").unwrap();
        assert!(h[0].assistant.contains("保留第一个"));
        assert!(
            m.dialogue(&scope(), 602_000, "那第一个呢")
                .unwrap()
                .is_empty()
        );
        let mut other = scope();
        other.game_id = None;
        assert!(m.dialogue(&other, 121_000, "那第一个呢").is_none());
        m.active_topic = 1;
        assert!(m.dialogue(&scope(), 121_000, "那第一个呢").is_none());
    }

    #[test]
    fn plan_survives_chatter_and_warp_but_carries_no_assistant_claims() {
        let mut m = ConversationMemory::default();
        m.turns
            .push(turn("今天我要去雪原，别剧透", "左拐去王城", true));
        m.invalidate_live_context();
        for _ in 0..20 {
            m.turns.push(turn("我想听首歌", "建议你去火山官邸", false));
        }
        let q = "嗯，刚才我们要干嘛来着？";
        let now = 20 * 60_000;
        let recall = m.topic_focus(&scope(), now, q).recall.unwrap();
        assert_eq!(recall, "你之前说想去雪原。还说只要提示，别剧透。");
        let resume = m
            .topic_focus(&scope(), now, "接着刚才的计划")
            .background
            .unwrap();
        assert!(resume.contains("雪原") && resume.contains("true"));
        assert!(!resume.contains("左拐") && !resume.contains("火山官邸"));
        assert!(
            m.topic_focus(&scope(), now, "继续播放")
                .background
                .is_none()
        );
    }

    #[test]
    fn latest_plan_and_preference_win_even_in_one_sentence() {
        let mut m = ConversationMemory::default();
        let q = "我之前说要去哪？";
        m.turns.push(turn("别剧透，我想去雪原", "嗯", false));
        m.turns.push(turn("不去雪原了，改去火山官邸", "好", false));
        m.turns.push(turn("可以剧透了", "好", false));
        assert_eq!(
            m.topic_focus(&scope(), 2_000, q).recall.unwrap(),
            "你之前说想去火山官邸。"
        );
        m.turns.push(turn("算了，不去了", "嗯", false));
        let focus = m.topic_focus(&scope(), 2_000, q);
        assert!(focus.recall.unwrap().contains("换了主意"));
        assert!(
            m.topic_focus(&scope(), 2_000, "按原计划继续")
                .background
                .is_none()
        );
        m.turns.push(turn("我想聊聊游戏开发", "行", false));
        assert!(
            m.topic_focus(&scope(), 2_000, "之前我们要做什么来着")
                .recall
                .unwrap()
                .contains("游戏开发")
        );
    }

    #[test]
    fn plan_does_not_cross_time_scope_topic_or_forget_boundaries() {
        let mut m = ConversationMemory::default();
        m.turns.push(turn("我想去雪原", "好", false));
        let q = "刚才我们要干什么";
        assert!(m.topic_focus(&scope(), 1, q).recall.is_none());
        assert!(m.topic_focus(&scope(), 46 * 60_000, q).recall.is_none());
        m.active_topic = 1;
        assert!(m.topic_focus(&scope(), 2_000, q).recall.is_none());
        m.active_topic = 0;
        let mut other = turn("你好", "你好", false);
        other.scope.game_id = None;
        m.turns.push(other);
        assert!(m.topic_focus(&scope(), 2_000, q).recall.is_none());
        m.turns.pop();
        m.turns.push(turn("忘记前面说的话", "好", false));
        assert!(m.topic_focus(&scope(), 2_000, q).recall.is_none());
    }

    #[test]
    fn finishing_a_goal_does_not_create_an_active_target_again() {
        for (event, done) in [
            ("我已经打完了", true),
            ("我刚把大树守卫打死了", true),
            ("我已经杀掉大树守卫了", true),
            ("我还没有击败大树守卫", false),
            ("大树守卫把我打死了", false),
            ("我还没打过大树守卫", false),
            ("我打死了其他怪", false),
            ("我刚把大树守卫打死了吗？", false),
        ] {
            let mut m = ConversationMemory::default();
            m.turns.push(turn("我要打大树守卫", "好", false));
            m.turns.push(turn(event, "嗯", true));
            let f = m.topic_focus(&scope(), 2_000, "继续刚才的计划");
            assert_eq!(f.background.is_none(), done, "{event}");
            assert_eq!(
                f.recall.is_some_and(|r| r.contains("你说已经完成了")),
                done,
                "{event}"
            );
        }
    }

    #[test]
    fn spoken_corrections_work_with_or_without_punctuation() {
        for correction in ["不是雪原，是火山官邸", "不去雪原了改去火山官邸"] {
            let mut m = ConversationMemory::default();
            m.turns.push(turn("我要去雪原", "好", false));
            m.turns.push(turn(correction, "嗯", false));
            let f = m.topic_focus(&scope(), 2_000, "我们刚才要去哪儿来着");
            assert_eq!(f.recall.unwrap(), "你之前说想去火山官邸。");
        }
    }

    #[test]
    fn named_chat_recovers_only_safe_player_words_on_that_subject() {
        let mut m = ConversationMemory::default();
        m.turns
            .push(turn("我对剪辑一窍不通", "猜测的旧答案", false));
        m.turns.push(turn("剪辑软件的密码", "好", false));
        m.turns.push(turn("剪辑软件截图", "看到了", true));
        m.turns.push(turn("我想去雪原", "好", false));
        for _ in 0..20 {
            m.turns.push(turn("听歌", "好", false));
        }
        let f = m.topic_focus(&scope(), 2_000, "接着聊刚才的剪辑");
        let bg = f.background.unwrap();
        assert!(bg.contains("一窍不通"));
        for word in ["猜测", "密码", "截图", "雪原"] {
            assert!(!bg.contains(word));
        }
        assert!(
            m.topic_focus(&scope(), 2_000, "接着聊别的")
                .background
                .is_none()
        );
    }

    #[test]
    fn recap_prefers_recent_conversation_and_does_not_mistake_a_discussion_for_a_trip() {
        let mut m = ConversationMemory::default();
        m.turns.push(turn("我想聊聊配音", "嗯", false));
        m.turns.push(turn("想让声音自然一点", "嗯", false));
        let f = m.topic_focus(&scope(), 2_000, "我们刚才聊到哪儿了？");
        assert!(f.background.unwrap().contains("自然一点"));
        assert!(
            m.topic_focus(&scope(), 2_000, "刚才说要去哪")
                .recall
                .is_none()
        );
        m.turns.push(turn("我想去雪原", "好", false));
        let q = "你还记得我之前说我要去哪里吗？";
        assert!(
            m.topic_focus(&scope(), 2_000, q)
                .recall
                .unwrap()
                .contains("雪原")
        );
    }

    #[test]
    fn summary_tracks_implicit_progress_and_changes_across_a_detour() {
        let mut m = ConversationMemory::default();
        for (q, a) in [
            ("我第一次剪视频完全不懂", "我建议用横屏。"),
            ("预算不能超过一百", "可以。"),
            ("我选横屏", "好"),
            ("不对，改成竖屏", "明白"),
            ("已经录好三段了", "好的"),
            ("我们去雪原吧", "我建议先去王城。"),
            ("那个地方在哪", "在北边"),
        ] {
            m.turns.push(turn(q, a, false));
        }
        for _ in 0..20 {
            m.turns.push(turn("听歌", "好", false));
        }
        for q in ["接着聊剪辑", "你还记得我们之前聊的剪辑吗"] {
            let bg = m.topic_focus(&scope(), 2_000, q).background.unwrap();
            for want in ["剪视频", "预算不能超过一百", "改成竖屏", "已经录好三段了"]
            {
                assert!(bg.contains(want), "{bg}");
            }
            for omit in ["横屏", "王城", "雪原", "那个地方"] {
                assert!(!bg.contains(omit), "{bg}");
            }
        }
        m.turns.push(turn("接着聊剪辑", "好", false));
        let bg = m
            .topic_focus(&scope(), 2_000, "那然后呢？")
            .background
            .unwrap();
        assert!(bg.contains("改成竖屏"));
        m.turns.push(turn("去咖啡馆喝杯拿铁", "嗯", false));
        assert!(
            m.topic_focus(&scope(), 2_000, "然后呢")
                .background
                .is_none()
        );
    }

    #[test]
    fn summary_distinguishes_an_assistant_proposal_from_a_player_choice() {
        let mut m = ConversationMemory::default();
        m.turns.push(turn(
            "麦克风没反应",
            "第一个是试麦，第二个是检查输入设备。",
            false,
        ));
        m.turns.push(turn("我选第二个", "明白", false));
        let bg = m
            .topic_focus(&scope(), 2_000, "说回话筒")
            .background
            .unwrap();
        assert!(bg.contains("助手曾提议") && bg.contains("检查输入设备"));
        assert!(bg.contains("最近选择或更正") && bg.contains("我选第二个"));
        m.turns.push(turn("我想换个话题", "好", false));
        assert!(
            m.topic_focus(&scope(), 2_000, "刚才聊到哪了")
                .background
                .is_none()
        );
    }

    #[test]
    fn long_input_keeps_decisions_and_rejects_whole_sensitive_turns() {
        let mut m = ConversationMemory::default();
        let q = format!(
            "纪录片剪辑还没定。{}最后决定用原声。预算只有一百。",
            "中间还试过别的方法。".repeat(20)
        );
        m.turns.push(turn(&q, "好", false));
        m.turns
            .push(turn("剪辑决定用秘密方案。后面是密码。", "好", false));
        let bg = m
            .topic_focus(&scope(), 2_000, "接着聊剪辑")
            .background
            .unwrap();
        assert!(bg.contains("决定用原声") && bg.contains("预算只有一百"));
        assert!(!bg.contains("秘密方案") && !bg.contains("中间还试过"));
    }

    #[test]
    fn extended_discussion_gets_a_bounded_summary_without_extra_commands() {
        let mut m = ConversationMemory::default();
        m.turns.push(turn("我在做一个独立项目", "哦", false));
        for n in 0..18 {
            m.turns
                .push(turn(&format!("这个方案我希望有第{n}种风格"), "哦", false));
        }
        let bg = m
            .topic_focus(&scope(), 2_000, "你觉得呢")
            .background
            .unwrap();
        assert!(bg.contains("独立项目") && bg.contains("第17种") && !bg.contains("第2种"));
        assert!(bg.chars().count() < 400);
        for q in [
            "把它保存到桌面",
            "继续",
            "下一首",
            "我现在在哪",
            "你看一下屏幕",
        ] {
            assert!(m.topic_focus(&scope(), 2_000, q).background.is_none());
        }
        m.turns.push(turn("忘掉刚才的对话", "好", false));
        assert!(
            m.topic_focus(&scope(), 2_000, "接着聊独立项目")
                .background
                .is_none()
        );
    }

    #[tokio::test]
    async fn cross_scene_video_recall_uses_only_grounded_player_words() {
        let mut m = ConversationMemory::default();
        let mut original = turn(
            "我最近想剪一个游戏视频，学习宣传视频预算只有100，你有推荐的。",
            "我的猜测",
            false,
        );
        original.scope.game_id = None;
        original.casual = Some(false);
        m.turns.push(original);
        m.turns
            .push(turn("你还记得我返还打到哪了吗？", "不知道", false));
        for _ in 0..20 {
            m.turns.push(turn("游戏视频左边是盖利德", "旧画面", true));
        }
        m.turns.push(turn("游戏视频的密码是不可保存", "好", false));
        let q = "你还记得我之前要做视频的事情吗？";
        let quote = m
            .recall_candidates(&scope(), 14 * 60_000, q)
            .unwrap()
            .lookup()
            .await
            .unwrap();
        assert!(quote.contains("预算只有100"));
        for v in ["我的猜测", "盖利德", "密码", "返还"] {
            assert!(!quote.contains(v));
        }
        m.turns.push(turn("忘掉刚才的对话", "好", false));
        assert!(m.recall_candidates(&scope(), 2_000, q).is_none());
    }

    #[test]
    fn guesses_secrets_and_ordinary_requests_are_not_plan_recall() {
        let mut m = ConversationMemory::default();
        for q in [
            "我想去哪里",
            "我想找密码",
            "我想去那里",
            "我想去雪原吗？",
            "你觉得我应该去哪",
        ] {
            m.turns.push(turn(q, "去王城", false));
        }
        assert!(
            m.topic_focus(&scope(), 2_000, "刚才我们要干嘛")
                .recall
                .is_none()
        );
        m.turns.push(turn("我想去雪原", "好", false));
        for q in [
            "我们要去哪",
            "接下来怎么走",
            "然后呢",
            "刚才我们要干嘛，帮我查攻略",
            "换首歌",
        ] {
            let focus = m.topic_focus(&scope(), 2_000, q);
            assert!(focus.recall.is_none() && focus.background.is_none(), "{q}");
        }
    }

    #[test]
    fn long_turns_keep_twelve_pairs_within_character_budget() {
        let mut m = ConversationMemory::default();
        for n in 0..15 {
            m.turns.push(turn(
                &format!("第{n}轮{}", "问".repeat(2800)),
                &format!("{}最后一句", "答".repeat(2800)),
                false,
            ));
        }
        let h = m.dialogue(&scope(), 2_000, "继续").unwrap();
        assert_eq!(h.len(), 12);
        assert!(h[0].user.starts_with("第3轮"));
        assert!(h[11].assistant.ends_with("最后一句"));
        assert!(
            h.iter()
                .map(|p| p.user.chars().count() + p.assistant.chars().count())
                .sum::<usize>()
                <= CASUAL_CONTEXT_CHARS
        );
    }
}
