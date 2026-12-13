fn contains(q: &str, cues: &[&str]) -> bool {
    cues.iter().any(|cue| q.contains(cue))
}

fn chest(q: &str) -> bool {
    q.contains("宝箱")
        || (q.contains("箱子") && contains(q, &["这个", "前面", "眼前", "开", "陷阱"]))
}

fn scene(q: &str) -> bool {
    chest(q)
        || contains(
            q,
            &[
                "怎么出去",
                "怎么才能出去",
                "出口在哪",
                "怎么离开这里",
                "被传送",
                "猩红腐败",
                "大树守卫",
                "黑夜骑兵",
                "这条飞龙",
                "你帮我看一下",
                "看看这个",
                "眼前这个",
                "前面那个怪",
                "前面这个怪",
            ],
        )
}

pub(super) fn live_question(q: &str, recent: &[String]) -> bool {
    if crate::conversation::reset_requested(q) {
        return false;
    }
    if scene(q) || super::companion::visual_request(q) {
        return true;
    }
    let short = q.trim_matches([' ', '。', '？', '?', '！', '!']);
    let direction = [
        "西北", "东北", "西南", "东南", "东", "南", "西", "北", "左", "右", "前", "后",
    ]
    .iter()
    .any(|d| {
        short
            .strip_prefix(d)
            .is_some_and(|s| matches!(s, "" | "边" | "边呢" | "那边" | "那边呢" | "方向" | "方呢"))
    });
    (direction || contains(q, &["怎么不提前告诉我", "怎么没提醒我", "怎么不提醒我"]))
        && recent
            .first()
            .is_some_and(|prev| scene(prev) || super::asks_about_game_context(prev))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_routes_short_followups_only_with_game_evidence() {
        for q in [
            "前面这个箱子是干嘛的？",
            "我怎么被传送了？",
            "你有箱子，我肯定要开呀。",
            "我怎么出去啊？",
        ] {
            assert!(live_question(q, &[]), "{q}");
        }
        for (q, prev) in [
            ("那你怎么不提前告诉我？", "我怎么被传送了？"),
            ("西北那边。", "这附近有什么boss吗？"),
        ] {
            assert!(live_question(q, &[prev.into()]));
            assert!(!live_question(q, &[]));
            assert!(!live_question(q, &["换一首".into()]));
        }
        for q in [
            "换一首",
            "暂停音乐",
            "我今天好累",
            "忘记前面说的话吧，我要开宝箱",
        ] {
            assert!(!live_question(q, &["我怎么被传送了？".into()]));
        }
    }
}
