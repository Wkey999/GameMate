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
    if question.contains("大树守卫")
        && contains_any(&question, &["还在", "还有", "杀了", "打死", "击败", "杀过", "还活"])
        && let Some(name) = telemetry.and_then(LiveTelemetrySnapshot::local_defeated_sentinel)
        && (!question.contains("龙装") || name.contains("龙装"))
        && (!question.contains("双大树") || name.contains("双大树"))
    {
        return Some(format!("{name}，你这周目已经击败了。"));
    }

    if let Some(reply) = boss_observation(&question, telemetry) {
        return Some(reply);
    }

    if is_current_place_question(&question) {
        if let Some(answer) = telemetry
            .and_then(|t| super::leyndell::answer(&question, previous_player_question, true, t))
        {
            return Some(answer.to_owned());
        }
        if let Some(frame) = telemetry
            && let Some(region) = position
            && frame
                .map_id_str
                .as_deref()
                .is_some_and(|id| id.starts_with("m60_"))
        {
            // An overworld tile covers multiple points of interest. Its examples
            // and even a nearby marker are not proof that we are inside one.
            let area = region.split('（').next().unwrap_or(region);
            let mut reply = format!("大致在「{area}」一带。");
            if let Some(mark) = frame
                .nearby_landmarks
                .iter()
                .filter(|m| {
                    m.distance_m.is_finite()
                        && (0.0..=100.0).contains(&m.distance_m)
                        && m.vertical_hint.is_none()
                        && !m.name.is_empty()
                })
                .min_by(|a, b| a.distance_m.total_cmp(&b.distance_m))
            {
                reply.push_str(&format!("附近有「{}」。", mark.name));
            } else {
                reply.push_str("具体地点还不能确定。");
            }
            return Some(reply);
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
    if contains_any(
        &question,
        &["为什么会在这里", "这里为什么会有", "为什么这里会有"],
    ) && let [boss] = super::boss_db::find_boss_counters_in_text(&question, 2).as_slice()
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

fn normalized_boss_question(question: &str) -> String {
    let q = question
        .to_ascii_lowercase()
        .replace([' ', '，', '。', '？', '?'], "");
    q.trim_end_matches(['呢', '啊', '呀', '吗']).to_owned()
}

pub(crate) fn asks_boss_identity(question: &str) -> bool {
    matches!(
        normalized_boss_question(question).as_str(),
        "这是什么boss" | "这是哪个boss" | "这个boss是谁" | "这是什么首领"
        | "这只boss是谁" | "这是什么波斯" | "这个boss叫什么" | "这是什么波士"
    )
}

fn boss_observation(question: &str, tel: Option<&LiveTelemetrySnapshot>) -> Option<String> {
    let normalized = normalized_boss_question(question);
    let q = normalized.as_str();
    let identity = asks_boss_identity(question);
    let nearby = matches!(
        q,
        "附近有什么boss"
            | "这附近有什么boss"
            | "附近有boss"
            | "附近有没有boss"
            | "我附近有什么boss"
            | "这附近有boss"
    );
    let correction = matches!(
        q,
        "我附近怎么没有boss"
            | "附近怎么没有boss"
            | "怎么没看到boss"
            | "我怎么没看到boss"
            | "这附近怎么没有boss"
    );
    if !identity && !nearby && !correction {
        return None;
    }
    if let Some(t) = tel
        && t.in_combat
        && let Some(name) = t.active_boss_name.as_deref()
    {
        return Some(format!("当前交战的目标是「{name}」。"));
    }
    // A nearby candidate cannot identify an enemy on screen. Let the visual
    // path inspect the current frame for a readable name instead.
    if identity {
        return None;
    }
    if let Some(target) = tel.and_then(|t| {
        t.nearby_threats
            .iter()
            .filter(|th| th.is_boss && th.hp > 0)
            .min_by(|a, b| a.distance_m.total_cmp(&b.distance_m))
    }) {
        return Some(format!(
            "附近{}方向有「{}」的线索，但不能确定它就在眼前。",
            target.bearing, target.name
        ));
    }
    if correction {
        return Some("确实还没法确认附近有 Boss，先别按刚才的猜测找了。".into());
    }
    let t = tel?;
    Some(
        if let Some(th) = t.nearby_threats.iter().find(|th| th.hp > 0) {
            format!("{}方向有强敌，但还不能确认是 Boss。", th.bearing)
        } else {
            "暂时没确认到附近的 Boss，也不能排除周围有敌人。".into()
        },
    )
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
    fn overworld_tile_does_not_imply_a_specific_church_or_chest() {
        let raw = TOWER_FRAME.replace("[34,14,0,0]", "[60,42,37,0]");
        let mut frame = parse_telemetry_json(&raw, 10_000).unwrap();
        let reply = answer("这里是哪里？", None, Some(&frame)).unwrap();
        assert!(reply.contains("宁姆格福西部") && !reply.contains("艾雷教堂"));
        frame
            .nearby_landmarks
            .push(crate::telemetry::NearbyLandmarkInfo {
                name: "测试地标".into(),
                text_id: 1,
                distance_m: 20.0,
                bearing: "西北".into(),
                vertical_hint: None,
                discovered: true,
                cleared: false,
            });
        assert!(
            answer("这里是哪里？", None, Some(&frame))
                .unwrap()
                .contains("附近有「测试地标」")
        );
        frame.nearby_landmarks[0].vertical_hint = Some("上方".into());
        assert!(
            !answer("这里是哪里？", None, Some(&frame))
                .unwrap()
                .contains("测试地标")
        );
        assert!(answer("前面这个箱子是干嘛的？", None, Some(&frame)).is_none());
    }

    #[test]
    fn boss_correction_does_not_inherit_a_name_or_claim_a_visible_bar() {
        let mut frame = parse_telemetry_json(TOWER_FRAME, 10_000).unwrap();
        frame
            .nearby_threats
            .push(crate::telemetry::NearbyThreatInfo {
                name: "测试强敌".into(),
                chr_id: 4999,
                distance_m: 70.0,
                bearing: "西北".into(),
                vertical_hint: None,
                hp: 12000,
                max_hp: 12000,
                is_boss: false,
                entity_key: "test".into(),
            });
        let nearby = answer("这附近有什么boss吗？", None, Some(&frame)).unwrap();
        assert!(nearby.contains("西北") && nearby.contains("不能确认"));
        let reply = answer(
            "我附近怎么没有boss啊？",
            Some("这是黑夜骑兵吗"),
            Some(&frame),
        )
        .unwrap();
        assert!(!reply.contains("黑夜骑兵") && !reply.contains("血条"));
        frame.nearby_threats[0].is_boss = true;
        assert!(boss_observation("这是什么boss啊？", Some(&frame)).is_none());
        frame.active_boss_name = Some("测试首领".into());
        frame.in_combat = true;
        assert!(
            answer("这是什么boss啊？", None, Some(&frame))
                .unwrap()
                .contains("测试首领")
        );
        assert!(boss_observation("这是什么boss啊，怎么打？", Some(&frame)).is_none());
    }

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
