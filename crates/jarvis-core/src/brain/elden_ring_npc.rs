use crate::telemetry::{LiveTelemetrySnapshot, elden_ring_named_npc_in};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NpcQuestion {
    Search(String),
    Clarify(&'static str),
    IdentifyImage,
}

pub(crate) fn classify(
    question: &str,
    previous_player_question: Option<&str>,
    telemetry: Option<&LiveTelemetrySnapshot>,
    has_image: bool,
) -> Option<NpcQuestion> {
    let normalized = normalize_names(question);
    let lower = normalized.to_ascii_lowercase();
    let nearby =
        lower.contains("npc") && contains_any(&normalized, &["附近", "周围", "前面", "这边"]);
    let relationship = contains_any(
        &normalized,
        &[
            "这个人",
            "那个人",
            "这个老太婆",
            "那个老太婆",
            "他说自己",
            "他叫",
            "她叫",
            "他不卖",
        ],
    );
    let interaction = contains_any(
        &normalized,
        &[
            "谁",
            "在哪",
            "哪里",
            "怎么找",
            "能杀",
            "可以杀",
            "直接杀",
            "该杀",
            "杀了",
            "打了",
            "杀掉",
            "掉落",
            "支线",
            "卖",
            "买",
            "怎么聊",
            "怎么对话",
            "他自己就是",
        ],
    );
    let identity_check = normalized.contains("这是") || normalized.contains("这不是");
    let explicit_name = (interaction || identity_check || lower.contains("npc"))
        .then(|| elden_ring_named_npc_in(&normalized))
        .flatten();
    let location = telemetry.and_then(|frame| {
        // A very close same-floor grace is a better search anchor than a broad region.
        frame
            .nearby_graces
            .iter()
            .find(|grace| grace.distance_m <= 25.0 && grace.vertical_hint.is_none())
            .map(|grace| grace.name.as_str())
            .or(frame.region_name.as_deref())
    });
    if let Some(name) = explicit_name {
        let anchor = location.map_or(String::new(), |place| {
            format!("，对照玩家所在区域线索「{place}」")
        });
        let focus = if identity_check || normalized.contains("他自己就是") {
            "只核对名字和出现地点或自报姓名的台词。"
        } else {
            "核对原文，区分角色背景与当前出现状态。"
        };
        return Some(NpcQuestion::Search(format!(
            "《艾尔登法环》NPC「{name}」：{normalized}{anchor}。{focus}"
        )));
    }
    if nearby {
        return Some(location.map_or(
            NpcQuestion::Clarify("我现在确认不了你附近有哪些能对话的 NPC。你靠近哪个赐福或地标？"),
            |place| NpcQuestion::Search(format!(
                "《艾尔登法环》「{place}」附近有哪些可对话的 NPC？查攻略里通常的出现位置和前置条件，别断言他们在玩家当前周目已出现。玩家问：{normalized}"
            )),
        ));
    }
    if (relationship && interaction) || (lower.contains("npc") && interaction) {
        if contains_any(
            &normalized,
            &["没有boss", "他就没了", "她就没了", "打了就消失"],
        ) {
            return Some(NpcQuestion::Clarify(
                "按你看到的情况，刚才那个人受击后消失了。单凭消失确认不了是死亡、离开，还是事件变化。你记得对话里叫什么吗？",
            ));
        }
        return Some(if has_image {
            NpcQuestion::IdentifyImage
        } else {
            NpcQuestion::Clarify(
                "我还没确认这个 NPC 是谁。你能读一下对话里显示的名字，或者告诉我他说的那句台词吗？",
            )
        });
    }
    let acknowledgement = matches!(
        question
            .trim()
            .trim_end_matches(['。', '！', '!', '啊', '呢']),
        "我已经看了" | "我看过了" | "我已经说过了"
    );
    if acknowledgement
        && previous_player_question
            .is_some_and(|previous| elden_ring_named_npc_in(&normalize_names(previous)).is_some())
    {
        return Some(NpcQuestion::Clarify(
            "收到。你看到的名字或对话原句是什么？我按那个核对。",
        ));
    }
    None
}

fn normalize_names(question: &str) -> String {
    question
        .replace("夏波利利", "夏玻利利")
        .replace("下波丽莉", "夏玻利利")
        .replace("下布丽莉", "夏玻利利")
        .replace("指头老太婆", "解指老妪")
        .replace("解指老太婆", "解指老妪")
}

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| text.contains(phrase))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::parse_telemetry_json;

    #[test]
    fn routes_npc_names_and_voice_corrections_to_the_same_verifier() {
        for (question, name) in [
            ("这个指头老太婆可以杀了吗？", "解指老妪"),
            ("这不是下波丽莉吗？", "夏玻利利"),
            ("他不卖呀，他说他自己就是下布丽莉呀。", "夏玻利利"),
            ("帕奇杀了掉什么？", "帕奇"),
            ("米莉森的支线怎么走？", "米莉森"),
        ] {
            assert!(
                matches!(classify(question, None, None, false),
                Some(NpcQuestion::Search(query)) if query.contains(name)),
                "{question}"
            );
        }
        assert!(classify("蛇人骨灰掉落在哪？", None, None, false).is_none());
        assert!(classify("这个 Boss 怎么打？", None, None, false).is_none());
    }

    #[test]
    fn unidentified_npc_does_not_get_a_guessed_identity_or_combat_plan() {
        assert!(
            matches!(classify("这个人我可以直接杀吗？", Some("帕奇在哪？"), None, false),
            Some(NpcQuestion::Clarify(message)) if message.contains("还没确认"))
        );
        assert_eq!(
            classify("这个人我可以直接杀吗？", None, None, true),
            Some(NpcQuestion::IdentifyImage)
        );
        assert!(
            matches!(classify("我已经看了。", Some("这个指头老太婆可以杀了吗？"), None, false),
            Some(NpcQuestion::Clarify(message)) if message.contains("对话原句"))
        );
        assert!(
            matches!(classify("没有boss啊，把那个老太婆打了他就没了。", None, None, false),
            Some(NpcQuestion::Clarify(message)) if message.contains("确认不了"))
        );
    }

    #[test]
    fn nearby_npc_lookup_uses_a_same_floor_location_without_claiming_presence() {
        let frame = parse_telemetry_json(
            r#"{
            "game_id":"elden_ring","timestamp_ms":10000,"map_id":[60,49,53,0],
            "nearby_graces":[{"text_id":650001,"distance_m":0.8,"bearing":"西北","discovered":true}]
        }"#,
            10_000,
        )
        .unwrap();
        assert!(
            matches!(classify("前面有什么NPC吗？", None, Some(&frame), false),
            Some(NpcQuestion::Search(query)) if query.contains("萨米尔废墟") && query.contains("别断言"))
        );
        assert!(matches!(classify("前面有什么NPC吗？", None, None, false),
            Some(NpcQuestion::Clarify(message)) if message.contains("确认不了")));
    }
}
