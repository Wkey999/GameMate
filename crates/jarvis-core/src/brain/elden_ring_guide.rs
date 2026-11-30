use crate::telemetry::LiveTelemetrySnapshot;

pub(crate) fn answer(
    question: &str,
    previous_player_question: Option<&str>,
    telemetry: Option<&LiveTelemetrySnapshot>,
) -> Option<String> {
    let question = question
        .replace("神兽塔", "神授塔")
        .replace("赐符", "赐福")
        .replace("次符", "赐福")
        .replace("做哪个赐福", "坐哪个赐福")
        .replace("恶照的孪生子", "恶兆孪生子")
        .replace("恶照人生子", "恶兆孪生子");
    let position = telemetry.and_then(|frame| frame.region_name.as_deref());

    if is_current_place_question(&question) {
        if let Some(answer) = telemetry
            .and_then(|t| super::leyndell::answer(&question, previous_player_question, true, t))
        {
            return Some(answer.to_owned());
        }
        // With no named location, fall through so a clear in-game map label can still answer.
        return position.map(|name| format!("你现在在「{name}」。"));
    }
    if asks_for_nearby_grace(&question) {
        let answer = match telemetry {
            None => "我现在确认不了你附近的赐福。你地图上当前区域叫什么？".to_owned(),
            Some(frame) => {
                let activated_only =
                    contains_any(&question, &["传送", "已激活", "点亮", "能用", "坐"]);
                let grace = frame
                    .nearby_graces
                    .iter()
                    .filter(|grace| !activated_only || grace.discovered)
                    .min_by(|a, b| a.distance_m.total_cmp(&b.distance_m));
                match grace {
                    Some(grace) => {
                        let level = grace
                            .vertical_hint
                            .as_deref()
                            .map_or(String::new(), |hint| format!("，在{hint}"));
                        let discovery = if grace.discovered {
                            "已激活"
                        } else {
                            "还没确认激活"
                        };
                        let bearing = match grace.bearing.as_str() {
                            "正北" | "东北" | "正东" | "东南" | "正南" | "西南" | "正西"
                            | "西北" => {
                                format!("，在你{0}方向{level}", grace.bearing)
                            }
                            _ => level,
                        };
                        format!(
                            "附近能确认的赐福里，最近的是「{}」{bearing}，{discovery}。",
                            grace.name
                        )
                    }
                    None if activated_only => {
                        "附近没有我能确认已激活的赐福。你可以打开地图看一下可传送的点。".to_owned()
                    }
                    None => "我现在没确认到附近的赐福。你能看到地图上最近标了哪个吗？".to_owned(),
                }
            }
        };
        return Some(answer);
    }
    if contains_any(
        &question,
        &[
            "我只看到一只",
            "我就看到一只",
            "我只看见一只",
            "只有一条血条",
        ],
    ) {
        return Some("那就先按你看到的这一只来。我现在确认不了还有没有别的敌人。".to_owned());
    }
    if contains_any(&question, &["为什么会在这里", "这里为什么会有", "为什么这里会有"])
        && let [boss] = super::boss_db::find_boss_counters_in_text(&question, 2).as_slice()
    {
        let current = position.map_or(String::new(), |name| format!("你现在在「{name}」。"));
        return Some(format!(
            "{current}你说的「{}」为什么会在这里，我现在确认不了触发原因。",
            boss.name_zh
        ));
    }
    if matches!(
        question
            .trim()
            .trim_end_matches(['？', '?', '。', '！', '!', '啊', '呢', '呀']),
        "接下来干嘛"
            | "接下来去哪"
            | "接下来怎么走"
            | "接下来做什么"
            | "下一步做什么"
            | "下一步干嘛"
            | "下一步去哪"
            | "我该干嘛"
            | "我该去哪"
            | "这里怎么走"
            | "这边怎么走"
            | "我现在该干嘛"
            | "现在干嘛"
            | "往哪走"
    ) {
        let ask = "你想推进主线，还是先找附近的赐福或道具？";
        return Some(position.map_or_else(
            || ask.to_owned(),
            |name| format!("你现在在「{name}」。{ask}"),
        ));
    }
    telemetry
        .and_then(|t| super::leyndell::answer(&question, previous_player_question, false, t))
        .map(str::to_owned)
}

fn contains_any(question: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| question.contains(phrase))
}

fn is_current_place_question(question: &str) -> bool {
    contains_any(
        question,
        &[
            "这里是哪",
            "我这是哪",
            "这是哪儿",
            "这是哪里",
            "我在哪",
            "我现在在哪",
            "这是什么地方",
            "这是什么塔",
            "这是哪个神授塔",
            "这不是神授塔吗",
            "这里是神授塔吗",
            "这是什么地图",
            "这是哪个地图",
            "这是哪个区域",
            "这地方叫什么",
        ],
    )
}

fn asks_for_nearby_grace(question: &str) -> bool {
    question.contains("赐福")
        && contains_any(
            question,
            &[
                "最近的赐福",
                "最近能用",
                "最近的",
                "附近",
                "最近有",
                "周围",
                "前面有",
            ],
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{TELEMETRY_MAX_AGE_MS, parse_telemetry_json};

    const TOWER_FRAME: &str = r#"{
        "game_id": "elden_ring", "timestamp_ms": 10000, "map_id": [34,14,0,0],
        "nearby_graces": [
            {"text_id":341401,"distance_m":68.3,"bearing":"正南","dy_m":304.2},
            {"text_id":341400,"distance_m":4.0,"bearing":"正南","discovered":false}
        ],
        "world_milestones": {"morgott_defeated":true,"maliketh_defeated":false}
    }"#;

    #[test]
    fn tower_and_other_dungeons_are_identified_from_their_grounded_place_names() {
        for (map, name) in [
            ("[34,14,0,0]", "东亚坛神授塔"),
            ("[34,10,0,0]", "宁姆格福神授塔"),
            ("[30,0,0,0]", "灵庙原野地下墓地"),
        ] {
            let raw = TOWER_FRAME.replace("[34,14,0,0]", map);
            let frame = parse_telemetry_json(&raw, 10_000).unwrap();
            assert_eq!(frame.region_name.as_deref(), Some(name));
            assert_eq!(
                answer("这是什么塔？这是哪个神兽塔？", None, Some(&frame)).unwrap(),
                format!("你现在在「{name}」。")
            );
        }
    }

    #[test]
    fn old_routes_and_approximate_landmarks_do_not_override_the_current_goal() {
        let frame = parse_telemetry_json(TOWER_FRAME, 10_000).unwrap();
        let response =
            answer("接下来怎么走呢？", Some("那我怎么去雪原烧树"), Some(&frame)).unwrap();
        assert!(response.contains("东亚坛神授塔") && response.contains("你想"));
        assert!(!response.contains("洛德") && !response.contains("往北"));
        let response = answer("对最近的赐符应该是做哪个次符呢？", None, Some(&frame)).unwrap();
        assert!(response.contains("没有我能确认已激活的赐福"));
        let response = answer("这附近有没有赐福？", None, Some(&frame)).unwrap();
        assert!(response.contains("东亚坛神授塔（门口）") && response.contains("还没确认激活"));
        let stale = parse_telemetry_json(TOWER_FRAME, 10_000 + TELEMETRY_MAX_AGE_MS + 1);
        let response = answer("这附近有没有赐福？", None, stale.as_ref()).unwrap();
        assert!(!response.contains("东亚坛神授塔") && response.contains("确认不了"));
        let response = answer("我只看到一只哎。", Some("这是什么？"), Some(&frame)).unwrap();
        assert!(response.contains("你看到的这一只") && response.contains("确认不了"));
        let response = answer("所以这里为什么会有恶照的孪生子？", None, Some(&frame)).unwrap();
        assert!(response.contains("东亚坛神授塔") && response.contains("确认不了触发原因"));
        assert!(answer("为什么我在这里打不过恶兆孪生子？", None, Some(&frame)).is_none());
    }

    #[test]
    #[ignore = "requires a local recording from the East Altus Divine Tower"]
    fn replays_recorded_tower_at_the_time_of_capture() {
        let raw =
            std::fs::read_to_string(std::env::var_os("GAMEMATE_TOWER_FRAME").unwrap()).unwrap();
        let timestamp = serde_json::from_str::<serde_json::Value>(&raw).unwrap()["timestamp_ms"]
            .as_u64()
            .unwrap();
        let frame = parse_telemetry_json(&raw, timestamp).unwrap();
        assert_eq!(frame.map_id_str.as_deref(), Some("m34_14_00_00"));
        for (question, expected) in [
            ("这是什么塔？这是哪个神兽塔？", "东亚坛神授塔"),
            ("这不是神兽塔吗？", "东亚坛神授塔"),
            ("我只看到一只哎。", "先按你看到的这一只"),
            ("所以这里为什么会有恶照的孪生子？", "确认不了触发原因"),
        ] {
            let reply = answer(question, None, Some(&frame)).unwrap();
            assert!(reply.contains(expected), "{reply}");
            println!("{question} => {reply}");
        }
    }

    #[test]
    fn royal_capital_route_depends_on_the_requested_step_and_known_progress() {
        let raw = TOWER_FRAME.replace("[34,14,0,0]", "[11,0,0,0]");
        let frame = parse_telemetry_json(&raw, 10_000).unwrap();
        let route = |question| answer(question, None, Some(&frame)).unwrap();
        assert!(route("洛德符节有什么用？").contains("完整的一枚"));
        assert!(route("那我怎么去雪原烧树呢？").contains("背包里有洛德符节了吗"));
        let lift = route("我有洛德符节，怎么去巨人山顶？");
        assert!(lift.contains("禁域") && !lift.contains("梅琳娜"));
        let thorns = route("黄金树进不去，我该怎么办？");
        assert!(thorns.contains("如果还没拿到") && !thorns.contains("从王城东侧"));
        let raw = raw.replace("\"morgott_defeated\":true", "\"morgott_defeated\":false");
        let earlier = parse_telemetry_json(&raw, 10_000).unwrap();
        let response = answer("洛德符节怎么拿？", None, Some(&earlier)).unwrap();
        assert!(response.contains("击败蒙葛特后") || response.contains("是在击败蒙葛特并"));
    }
}
