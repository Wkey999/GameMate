//! Wuthering Waves "Peaks of Prestige" (荣耀之丘) voice-only coaching knowledge & board vision prompts.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardRegion {
    Septimont,
    LahaiRoi,
    Unknown,
}

pub(crate) fn detect_region(query: &str) -> CardRegion {
    let lower = query.to_ascii_lowercase();
    if ["七丘", "2.4", "初代", "富里乌斯", "向着荣耀之丘"]
        .iter()
        .any(|kw| lower.contains(kw))
    {
        return CardRegion::Septimont;
    }
    if [
        "拉海洛",
        "罗伊冰原",
        "激斗重燃",
        "3.0",
        "3.1",
        "领域",
        "奇藏",
        "同化",
        "荣光遗迹",
        "倒转之塔",
        "覆雪迷境",
        "海维夏",
        "荣耀狮像",
        "伪作的神王",
        "振铎乐师",
        "奏谕乐师",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
    {
        return CardRegion::LahaiRoi;
    }
    CardRegion::Unknown
}

pub(crate) fn is_card_question(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    [
        "荣耀之丘",
        "激斗重燃",
        "打牌",
        "声骸卡牌",
        "卡牌决斗",
        "调谐",
        "变幻",
        "重构",
        "同化",
        "万变",
        "奇藏",
        "领域牌",
        "领域技能",
        "领域充能",
        "荣耀狮像",
        "振铎乐师",
        "奏谕乐师",
        "伪作的神王",
        "倒转之塔",
        "海维夏",
        "荣光遗迹",
        "覆雪迷境",
        "游鳞机枢",
        "车刃镰",
        "刀车镰",
        "重工铁蹄",
        "审判战士",
        "碎獠猪",
        "工头布偶",
        "云海妖精",
        "隐迹铁影",
        "钳制",
        "叮咚咚",
        "拍怪",
        "牌面",
        "斩杀",
        "卡手",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

pub(crate) fn wants_board_vision(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    let explicit_board = [
        "牌面",
        "手牌",
        "留牌",
        "留哪张",
        "出哪张",
        "先重构",
        "起手留",
        "能斩杀",
        "斩杀吗",
        "看下牌面",
        "看看牌面",
        "卡手",
    ]
    .iter()
    .any(|kw| lower.contains(kw));
    if explicit_board {
        return true;
    }
    let general_decision = ["帮我看", "这把", "怎么打", "先拍", "这回合", "怎么防", "对面这套"]
        .iter()
        .any(|kw| lower.contains(kw));
    general_decision && is_card_question(query)
}

pub(crate) fn board_vision_prompt(question: &str) -> String {
    format!(
        "客观提取当前《鸣潮》荣耀之丘牌桌画面信息，只转述清楚可见的内容，严禁猜测或编造数字，看不清的字直接说看不清。请按以下条目简短回报：\n\
        1. 地区特征：是否有领域槽/奇藏牌（区分七丘或拉海洛）；\n\
        2. 双方生命值与当前可用能量；\n\
        3. 我方手牌与前后排声骸卡名、费用、词条（如嘲讽/坚韧/隐身/同化/钳制）与领域充能层数；\n\
        4. 对方场上声骸与威胁。\n\
        玩家问题：{question}"
    )
}

pub(crate) fn lookup_card_guide(query: &str) -> String {
    let region = detect_region(query);
    let mut sections = Vec::new();

    sections.push(
        "【语音跟打原则】纯语音指导、不代操作（不模拟按键、不读内存）；先简短描述看到的牌面，再给 1-2 句口语建议，不用长表格；用「攻略里常见」「可以试试」表达，看不清直接说没看清，不编造未核实的初始生命、先手规则或卡型。核实词条：调谐、变幻、重构、同化、万变、充能、爆发、坚韧、嘲讽、隐身、钳制、协调。"
            .to_owned(),
    );

    if query.contains("隐匿") {
        sections.push("【词条提醒】卡面标准术语为「隐身」（如先锋幼岩带隐身），语音回应时请温和用「隐身」表达。".to_owned());
    }

    match region {
        CardRegion::Septimont => {
            sections.push(
                "【七丘规则（2.4 激斗！向着荣耀之丘）】4 种基础操作：召唤、调谐（叠放替换，伤害属性叠加且继承旧技能，每个召唤位最多调谐 2 次：先 1 费再 3 费）、变幻（释放后本局移出卡组）、重构（洗回卡组并返还 1 点能量）。最多 8 回合，比存活声骸伤害属性总和或剩余生命；核心声骸不耗能且不可调谐或重构。"
                    .to_owned(),
            );
        }
        CardRegion::LahaiRoi => {
            sections.push(
                "【拉海洛规则（3.0/3.1 荣耀之丘：激斗重燃）】改用「领域 + 奇藏 + 同化」体系：开局必抽领域牌拖入变幻区激活；奇藏卡不占声骸战斗位、次数用尽自动洗回卡组；社区实测拉海洛弃牌/重构与调谐不再回费，且领域充能建议控制在 2 以下以免下回合溢出；具体细则以游戏内牌桌右上角感叹号为准。"
                    .to_owned(),
            );
        }
        CardRegion::Unknown => {
            sections.push(
                "【两代地区规则区分】先看所在地区：七丘（2.4）重构可返还 1 点能量，调谐严格 1→1→3；拉海洛（3.0/3.1）引入领域与奇藏且社区实测弃牌/调谐不回费，领域充能留 2 以下，以游戏内右上角感叹号为准。"
                    .to_owned(),
            );
        }
    }

    let mut matched_archetypes = Vec::new();
    if ["狮像", "振铎", "荣光遗迹", "otk", "无限"]
        .iter()
        .any(|kw| query.to_ascii_lowercase().contains(kw))
    {
        matched_archetypes.push(
            "【荣耀狮像无限 OTK】领域荣光遗迹 + 荣耀狮像 + 振铎乐师×2（主战者千咲/尤诺）。起手别同时留两张鹿或两张车，优先留碎獠猪/工头布偶/欺诈奇藏/路标刻像过牌找核心；拍 4 个 3C 拉出核心后用调律台与红棱镜循环刷属性，伤害总和压过对面生命即可结算斩杀。",
        );
    }
    if ["神王", "奏谕", "覆雪迷境", "电表"]
        .iter()
        .any(|kw| query.contains(kw))
    {
        matched_archetypes.push(
            "【双乐师神王流】伪作的神王 + 奏谕乐师×2 + 领域覆雪迷境。第一回合尽量保证双乐师在场，第二回合再上神王，靠奇藏循环（寒冰之茧/行猎号角/路标刻像）给乐师叠攻防，避免提前出战神王导致发育中断。",
        );
    }
    if ["倒转之塔", "海维夏", "双极同化", "炮车", "小鹿", "小红绿灯", "红绿灯"]
        .iter()
        .any(|kw| query.contains(kw))
    {
        matched_archetypes.push(
            "【拉海洛倒转之塔 + 海维夏】主战者千咲 + 倒转之塔 + 海维夏。前期用炮车+小鹿（完全体换双极同化）站前排，后排靠 1 费卡上场重构刷领域充能上 4 张 3C 拉出海维夏重置领域技能，注意回合末领域充能留 2 以下。",
        );
    }
    if ["万变", "审判战士", "云海妖精", "尤诺"]
        .iter()
        .any(|kw| query.contains(kw))
    {
        matched_archetypes.push(
            "【万变叠加（前期过渡）】审判战士激活万变后可无视规则与任意通常声骸调谐，配合云海妖精变幻回能与路标叠加；后期乏力，只适合前期过渡。",
        );
    }
    if ["灼烧", "重工铁蹄", "热熔棱镜", "棱镜"]
        .iter()
        .any(|kw| query.contains(kw))
    {
        matched_archetypes.push(
            "【灼烧流（重工铁蹄）】重工铁蹄 + 热熔棱镜×4 + 荣耀狮像。前期攒能量把无用卡留手防洗回牌库，过牌压缩到只剩循环棱镜后反复叠加铁蹄与狮像属性或领域灼烧扣血，注意增益仅维持 1 回合。",
        );
    }
    if ["乌龟", "无赖", "苟活", "车刃镰", "刀车镰", "游鳞机枢", "飞廉之猩", "坎特蕾拉", "钳制"]
        .iter()
        .any(|kw| query.contains(kw))
    {
        matched_archetypes.push(
            "【乌龟苟活流】车刃镰 + 游鳞机枢（嘲讽+坚韧回血）+ 飞廉之猩（群体回血），主战者坎特蕾拉。起手留碎獠猪/工头布偶回能过牌，靠嘲讽坚韧减伤 35% 拖到加速结算；叮咚咚需上方覆盖卡牌才能触发钳制。",
        );
    }

    if matched_archetypes.is_empty() {
        sections.push(
            "【常用流派与留牌通则】主流套路包括：荣耀狮像+振铎乐师 OTK、双乐师神王流、拉海洛倒转之塔+海维夏、审判战士万变叠加、重工铁蹄灼烧流、车刃镰+游鳞机枢乌龟流。通用起手优先找碎獠猪/工头布偶/欺诈奇藏/路标刻像，避免车与鹿同时留两张，无用卡可留手以免污染循环。"
                .to_owned(),
        );
    } else {
        sections.extend(matched_archetypes.into_iter().map(str::to_owned));
    }

    sections.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn separates_septimont_and_lahairoi_rules() {
        assert_eq!(detect_region("七丘调谐规则是什么"), CardRegion::Septimont);
        assert_eq!(detect_region("拉海洛倒转之塔怎么玩"), CardRegion::LahaiRoi);
        assert_eq!(detect_region("荣耀之丘怎么玩"), CardRegion::Unknown);

        let sep = lookup_card_guide("七丘重构回几费");
        assert!(sep.contains("返还 1 点能量"));
        assert!(!sep.contains("不再回费"));

        let lah = lookup_card_guide("拉海洛重构回费吗");
        assert!(lah.contains("不再回费"));
        assert!(lah.contains("感叹号"));
    }

    #[test]
    fn matches_all_six_archetypes() {
        assert!(lookup_card_guide("荣耀狮像 OTK 起手怎么留").contains("振铎乐师"));
        assert!(lookup_card_guide("双乐师神王怎么发育").contains("伪作的神王"));
        assert!(lookup_card_guide("倒转之塔海维夏").contains("双极同化"));
        assert!(lookup_card_guide("审判战士万变怎么叠").contains("云海妖精"));
        assert!(lookup_card_guide("重工铁蹄灼烧流").contains("热熔棱镜"));
        assert!(lookup_card_guide("车刃镰游鳞机枢乌龟流").contains("飞廉之猩"));
    }

    #[test]
    fn enforces_terminology_and_anti_hallucination_guardrails() {
        for q in [
            "荣耀之丘怎么打",
            "七丘规则和词条",
            "拉海洛荣耀狮像卡组",
            "车刃镰和隐匿词条怎么算",
        ] {
            let out = lookup_card_guide(q);
            for forbidden in ["连击", "穿刺", "必胜", "100% 胜率", "100%胜率", "同调", "融合", "进阶"] {
                assert!(!out.contains(forbidden), "forbidden term {forbidden} in: {out}");
            }
            assert!(out.contains("纯语音指导"));
            assert!(out.contains("隐身"));
        }
    }

    #[test]
    fn distinguishes_board_vision_from_pure_rules() {
        assert!(wants_board_vision("帮我看下牌面这回合怎么打"));
        assert!(wants_board_vision("起手留哪张，先重构还是先拍"));
        assert!(wants_board_vision("荣耀之丘这把怎么打"));
        assert!(wants_board_vision("这把能斩杀吗"));
        assert!(!wants_board_vision("帮我看下这把武器"));
        assert!(!wants_board_vision("这个 Boss 怎么打"));
        assert!(!is_card_question("帮我看下这把武器"));
        assert!(!is_card_question("这个 Boss 怎么打"));
        assert!(!wants_board_vision("七丘调谐规则是什么"));
        assert!(!wants_board_vision("奇藏卡是什么作用"));
    }

    #[test]
    fn card_question_detection_covers_keywords_without_false_positives() {
        assert!(is_card_question("荣耀之丘怎么玩"));
        assert!(is_card_question("游鳞机枢和碎獠猪怎么配合"));
        assert!(!is_card_question("今晚吃什么"));
        assert!(!is_card_question("散华配队怎么带声骸"));
    }

    #[test]
    fn board_vision_prompt_contains_required_elements() {
        let prompt = board_vision_prompt("帮我看看这回合先出哪张");
        assert!(prompt.contains("领域"));
        assert!(prompt.contains("奇藏"));
        assert!(prompt.contains("生命值"));
        assert!(prompt.contains("看不清"));
    }
}
