use crate::telemetry::{LeyndellPhase, LiveTelemetrySnapshot};

const ROLD_ROUTE: &str = "击败蒙葛特后，查看黄金树入口的荆棘，再回艾尔登宝座赐福休息，梅琳娜会给你完整的洛德符节。拿到后从王城东侧出城，穿过禁域，到洛德大升降机举起洛德符节，就能去巨人山顶。";
const MEDALLION_DISTINCTION: &str =
    "洛德符节是完整的一枚，用来去巨人山顶。圣树秘密符节才分左右两半，用来去化圣雪原。";
const LIFT_ROUTE: &str = "从王城东侧出城，穿过禁域，就能到洛德大升降机。举起梅琳娜给你的洛德符节，升降机会送你去巨人山顶。";

pub(crate) fn answer(
    question: &str,
    previous_question: Option<&str>,
    is_location_question: bool,
    telemetry: &LiveTelemetrySnapshot,
) -> Option<&'static str> {
    let phase = telemetry.leyndell_phase()?;
    let asks_phase = [
        "我没烧树",
        "我没烧数",
        "已经烧树了吗",
        "变灰了吗",
        "是灰烬王城吗",
    ]
    .iter()
    .any(|cue| question.contains(cue));
    let asks_current_location = is_location_question
        && !["找", "拿", "获得", "获取", "怎么", "去哪"]
            .iter()
            .any(|cue| question.contains(cue));
    if asks_current_location || asks_phase {
        return Some(match phase {
            LeyndellPhase::RoyalCapital => "你在王城罗德尔。本周目的王城还没有变成灰烬王城。",
            LeyndellPhase::AshenCapital => "你在灰烬王城罗德尔。本周目的王城已经灰烬化。",
            LeyndellPhase::Unconfirmed => {
                "你在罗德尔。当前地图和本周目进度的读数有冲突，暂时无法确认是哪一种王城状态。"
            }
        });
    }
    if phase != LeyndellPhase::RoyalCapital {
        return None;
    }
    let progress = telemetry.world_milestones.as_ref()?;
    let asks_body = [
        "这是谁的尸体",
        "那是谁的尸体",
        "这具尸体是谁",
        "那具尸体是谁",
        "这是谁的遗体",
        "这具遗体是谁",
        "这是谁的躯体",
    ]
    .iter()
    .any(|cue| question.contains(cue));
    if asks_body && progress.morgott_defeated {
        return Some("如果你指的是艾尔登宝座前倒在地上的那具瘦削躯体，那是战败后的蒙葛特。");
    }

    let asks_about_thorns = (question.contains("黄金树") || question.contains("黄金数"))
        && ["荆棘", "拒绝", "进不去"]
            .iter()
            .any(|cue| question.contains(cue));
    let asks_lift_followup = question.contains("升降机")
        && ["怎么去", "怎么走", "在哪", "哪里"]
            .iter()
            .any(|cue| question.contains(cue))
        && !question.contains("迪可达斯")
        && previous_question.is_some_and(|previous| {
            previous.contains("洛德") || (previous.contains("烧树") && previous.contains("雪原"))
        });
    if question.contains("洛德符节") || question.contains("洛德大升降机") {
        if ["两半", "左右", "拼", "几块", "圣树秘密符节"]
            .iter()
            .any(|cue| question.contains(cue))
        {
            return Some(MEDALLION_DISTINCTION);
        }
        return Some(ROLD_ROUTE);
    }
    if progress.morgott_defeated && asks_lift_followup {
        return Some(LIFT_ROUTE);
    }
    if progress.morgott_defeated
        && (asks_about_thorns
            || (question.contains("烧树")
                && ["雪原", "巨人山顶", "怎么去"]
                    .iter()
                    .any(|cue| question.contains(cue))))
    {
        return Some(ROLD_ROUTE);
    }
    None
}

pub(crate) fn prompt_facts(telemetry: &LiveTelemetrySnapshot) -> Option<&'static str> {
    match telemetry.leyndell_phase()? {
        LeyndellPhase::RoyalCapital
            if telemetry
                .world_milestones
                .as_ref()
                .is_some_and(|m| m.morgott_defeated) =>
        {
            Some(
                "当前周目仍是王城罗德尔，蒙葛特已败。若询问艾尔登宝座前的遗体，那是战败后的蒙葛特。黄金树入口有荆棘时，回宝座赐福休息，从梅琳娜处取得完整的洛德符节，经王城东侧禁域前往洛德大升降机。圣树秘密符节才有左右两半，用来去化圣雪原。",
            )
        }
        LeyndellPhase::RoyalCapital => {
            Some("当前所在是普通王城罗德尔。击败本周目的黑剑玛利喀斯后，王城才会变为灰烬王城。")
        }
        LeyndellPhase::AshenCapital => Some(
            "当前所在是本周目的灰烬王城罗德尔。古兰桑克斯的雷电在普通王城的拾取点本周目已不可用。",
        ),
        LeyndellPhase::Unconfirmed => Some(
            "当前帧的地图与进度读数冲突，王城阶段尚待确认。涉及王城状态、物品能否拾取或当前路线时要说明尚无法确认。",
        ),
    }
}
