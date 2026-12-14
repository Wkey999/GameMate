//! Read-only cards compiled by tools/compile_pbz.py. Only queried on PBZ questions.
//! Catalog IDs never identify a live actor, equipped item, kill or save flag.
use super::{NewsReference, RagHit};
use aho_corasick::{AhoCorasick, MatchKind};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::LazyLock;

pub(super) const SOURCE: &str = "影之刃零 · 本地 Wiki";
type Part = (String, String, String, String, bool);
#[derive(Deserialize, Default)]
#[serde(default)]
struct Card {
    name: String,
    kind: String,
    aliases: Vec<String>,
    refs: Vec<String>,
    note: String,
    chapter: String,
    location: String,
    tactic: String,
    conflict: String,
    drops: Vec<String>,
    effect: String,
    stats: String,
    limit: String,
    obtain: String,
    category: String,
    count: String,
    parts: Vec<Part>,
    goal: String,
    cost: String,
}
#[derive(Deserialize)]
struct Data {
    cards: BTreeMap<String, Card>,
    sources: BTreeMap<String, [String; 2]>,
}
struct Index {
    data: Data,
    matcher: AhoCorasick,
    ids: Vec<Vec<String>>,
}
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace() && !"，。！？,.?!：“”‘’《》·:".contains(*c))
        .map(|c| c.to_ascii_lowercase())
        .collect()
}
static INDEX: LazyLock<Index> = LazyLock::new(|| {
    let data: Data =
        serde_json::from_str(include_str!("pbz_wiki.json")).expect("validated PBZ cards");
    let mut words = BTreeMap::<String, Vec<String>>::new();
    for (id, c) in &data.cards {
        for word in &c.aliases {
            let term = norm(word);
            if term.chars().count() < 2 {
                continue;
            }
            let ids = words.entry(term).or_default();
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    let matcher = AhoCorasick::builder()
        .match_kind(MatchKind::LeftmostLongest)
        .build(words.keys())
        .expect("small PBZ dictionary");
    Index {
        data,
        matcher,
        ids: words.into_values().collect(),
    }
});

fn any(q: &str, cues: &[&str]) -> bool {
    cues.iter().any(|s| q.contains(s))
}
fn lookup(q: &str) -> Vec<&'static str> {
    let mut hits = Vec::new();
    for m in INDEX.matcher.find_iter(q).take(12) {
        for id in &INDEX.ids[m.pattern().as_usize()] {
            if !hits.contains(&id.as_str()) {
                hits.push(id.as_str());
            }
        }
    }
    hits
}
fn card(id: &str) -> &'static Card {
    &INDEX.data.cards[id]
}

pub(super) struct Reply {
    pub text: String,
    pub refs: Vec<NewsReference>,
}
fn reply(text: impl Into<String>, refs: &[String]) -> Reply {
    let refs = refs
        .iter()
        .filter_map(|s| INDEX.data.sources.get(s))
        .take(3)
        .map(|[title, url]| NewsReference {
            title: title.clone(),
            source: format!(
                "本地资料 · {}",
                url::Url::parse(url)
                    .ok()
                    .and_then(|u| u.host_str().map(str::to_owned))
                    .unwrap_or_default()
            ),
            url: url.clone(),
            cached: true,
            official: false,
            published_date: String::new(),
            fetched_at: 0,
        })
        .collect();
    Reply {
        text: text.into(),
        refs,
    }
}
pub(super) fn scoped(attached: bool, idle: bool, q: &str) -> bool {
    let named = super::qa::detect_explicit_game_id_from_query(q);
    (attached || (idle && named == Some("phantom_blade_zero")))
        && named.is_none_or(|n| n == "phantom_blade_zero")
        && !any(
            q,
            &[
                "鸣潮",
                "原神",
                "星铁",
                "我的世界",
                "法环",
                "艾尔登",
                "王者荣耀",
                "三国杀",
            ],
        )
}
fn unrelated(q: &str) -> bool {
    any(
        q,
        &[
            "放首",
            "播放",
            "点歌",
            "切歌",
            "放一首",
            "听歌",
            "歌名",
            "歌词",
            "唱首",
            "音乐",
            "电影",
            "视频",
            "新闻",
            "文档",
            "帮我写",
            "截图",
            "屏幕",
            "看图",
            "看屏",
            "联网",
            "上网",
            "搜一下",
            "最新",
            "补丁",
        ],
    )
}

// Voice-only repairs for observed PBZ transcriptions. Keep intentional spatial
// descriptions and short everyday words out of the substitution table.
pub(super) fn correct_speech(raw: String, last: Option<&crate::brain::ChatTurn>) -> String {
    let q = norm(&raw);
    if !scoped(true, false, &raw) || unrelated(&q) {
        return raw;
    }
    let prior_map = last.is_some_and(|t| any(&t.user, &["戏梦山庄", "西梦山庄", "西木村庄"]));
    let mut out = raw;
    if prior_map
        || any(
            &q,
            &[
                "山庄",
                "地图",
                "地标",
                "进村",
                "是哪",
                "在哪",
                "到了",
                "已经在",
            ],
        )
    {
        for alias in ["西木村庄", "西梦山庄", "西孟山庄", "戏梦山装"] {
            if q.contains(alias) {
                out = out.replace(alias, "戏梦山庄");
            }
        }
    }
    if any(
        &q,
        &["boss", "波斯", "首领", "怪物", "的怪", "怎么打", "掉什么"],
    ) && !any(&q, &["下面", "上面的", "下面的"])
    {
        out = out
            .replace("上面人偶", "三面人偶")
            .replace("三面人我", "三面人偶")
            .replace("三面人藕", "三面人偶");
    }
    if q.contains("三面人偶") || out.contains("三面人偶") {
        out = out.replace("哪个波斯", "哪个Boss");
    }
    out
}

// Exact name, arrival or a spoken clarification only. Never let an arbitrary
// mention override screen questions, requests for actions, or ambiguous names.
pub(super) fn mention(raw: &str) -> Option<Reply> {
    let query = norm(raw);
    if any(&query, &["我现在在", "我已经在", "我在", "我到", "我进"])
        && (query.ends_with('吗') || raw.ends_with(['?', '？']))
    {
        return None;
    }
    let q = query.trim_end_matches(['啊', '呀', '啦', '嘛', '吗', '呢', '了', '吧']);
    if unrelated(q) || q.chars().count() > 32 {
        return None;
    }
    let hits = lookup(q);
    let &[id] = hits.as_slice() else { return None };
    let c = card(id);
    for a in &c.aliases {
        let name = norm(a);
        if name.chars().count() < 2 {
            continue;
        }
        let Some((prefix, suffix)) = q.split_once(&name) else {
            continue;
        };
        let isolated = matches!(
            prefix,
            "" | "叫" | "我说的是" | "我是说" | "是" | "我说" | "那个" | "就叫" | "它叫"
        ) && matches!(suffix, "" | "的怪" | "这个怪" | "这个boss" | "那个boss");
        let text = match c.kind.as_str() {
            "map"
                if name == norm(&c.name)
                    && c.location != "—"
                    && (isolated
                        || (matches!(
                            prefix,
                            "我已经在"
                                | "我现在在"
                                | "我在"
                                | "我到了"
                                | "已经到"
                                | "我已经到"
                                | "我刚到"
                                | "我到"
                                | "我进"
                        ) && suffix.is_empty())
                        || (matches!(prefix, "你连" | "你知道" | "")
                            && matches!(
                                suffix,
                                "是哪都不知道" | "是哪" | "在哪" | "是哪里" | "在哪里"
                            ))) =>
            {
                summary(c, q)
            }
            "item"
                if (!c.effect.is_empty() || !c.obtain.is_empty())
                    && (isolated
                        || (suffix.is_empty()
                            && (matches!(prefix, "这把是" | "我说的枪是")
                                || matches!(
                                    prefix
                                        .trim_start_matches("你看")
                                        .trim_start_matches('我')
                                        .trim_end_matches(['啊', '呀', '叫']),
                                    "这一把枪" | "这把枪" | "这把刀" | "这把武器"
                                )))) =>
            {
                format!(
                    "{}是{}，{}。",
                    c.name,
                    c.category,
                    if c.effect.is_empty() {
                        &c.obtain
                    } else {
                        &c.effect
                    }
                )
            }
            "boss"
                if isolated
                    || (prefix.is_empty()
                        && matches!(suffix, "是哪个boss" | "是哪个首领" | "是谁")) =>
            {
                format!("{}，攻略位置在{}。{}", c.name, c.location, c.tactic)
            }
            _ => continue,
        };
        return Some(reply(text, &c.refs));
    }
    None
}
pub(super) fn gear_scene(q: &str) -> bool {
    any(
        q,
        &[
            "我这套",
            "这什么枪",
            "这一把枪",
            "这把枪",
            "这套配装",
            "这套装备",
            "我装备了",
            "我穿的",
            "我带的",
            "我装的",
            "我现在用",
            "这把刀",
            "这一把刀",
            "这把武器",
            "这一把武器",
            "这把剑",
            "这一把剑",
            "我手上",
            "我这把",
            "我这一把",
            "我现在拿",
            "这件饰品",
            "我刚拿的",
            "看下配装",
            "看一下配装",
            "我还缺",
            "我的配装",
            "我还差",
            "我现在装备",
            "我现在带",
            "我拿的",
            "我现在穿",
            "我现在这把",
            "这个界面",
        ],
    )
}
fn follow(q: &str) -> bool {
    q.chars().count() <= 22
        && any(
            q,
            &[
                "这套",
                "那",
                "最后的区域",
                "最后一个区域",
                "最后一张",
                "它",
                "他",
                "她",
                "这个",
                "这把",
                "哪里",
                "怎么拿",
                "在哪",
                "怎么打",
                "怎么获得",
                "掉什么",
                "还有什么",
                "饰品呢",
                "秘药呢",
                "主武器呢",
                "换什么",
                "什么效果",
                "有啥用",
                "怎么配",
                "有什么用",
                "哪个槽",
            ],
        )
}
fn resolve(q: &str, last: Option<&crate::brain::ChatTurn>) -> Vec<&'static str> {
    let mut hits = lookup(q);
    if hits.is_empty()
        && let Some(prev) = last
        && prev.assistant.contains("你说的火流星")
    {
        if any(q, &["武器", "武装", "装备", "流星锤"]) {
            return vec!["I017"];
        }
        if any(q, &["首领", "boss", "鬼差", "敌人"]) {
            return vec!["B013"];
        }
    }
    if hits.is_empty()
        && follow(q)
        && let Some(prev) = last
    {
        let mut prior = lookup(&norm(&prev.user));
        if prior.is_empty()
            && any(
                &prev.assistant,
                &[
                    "血条上写的是",
                    "当前主武器槽",
                    "当前影之武装槽",
                    "攻略资料",
                    "社区配装",
                    "阶段称呼",
                    "配装参考",
                ],
            )
        {
            // Follow the subject, not incidental items in a build.
            let subject = prev
                .assistant
                .split("的社区配装参考")
                .next()
                .unwrap_or_default();
            prior = lookup(&norm(subject));
        }
        if prior.len() == 1 || prior == ["B013", "I017"] {
            hits = prior;
        }
    }
    if hits.contains(&"I017") && hits.contains(&"B013") {
        if any(
            q,
            &[
                "武器",
                "装备",
                "武装",
                "哪拿",
                "怎么拿",
                "获取",
                "获得",
                "哪刷",
                "什么槽",
                "流星锤",
                "怎么用",
            ],
        ) {
            hits.retain(|id| *id != "B013")
        } else if any(
            q,
            &[
                "首领",
                "boss",
                "怎么打",
                "怎么过",
                "阶段",
                "弱点",
                "掉落",
                "掉什么",
                "怎么躲",
                "怎么挡",
            ],
        ) {
            hits.retain(|id| *id != "I017")
        }
    }
    hits
}
fn plan(c: &Card, q: &str) -> String {
    let mut lines = Vec::new();
    let types = ["主武器", "影之武装", "饰品", "秘药", "能力"];
    let filter = types.iter().find(|s| q.contains(**s));
    for ty in types {
        if filter.is_some_and(|s| *s != ty) {
            continue;
        }
        let names = c
            .parts
            .iter()
            .filter(|p| p.0.starts_with(ty))
            .map(|p| {
                let name = if p.2 == "B020" {
                    "扩饰品槽节点一级"
                } else {
                    &p.3
                };
                if p.4 {
                    name.to_owned()
                } else {
                    format!("{name}（可选）")
                }
            })
            .collect::<Vec<_>>();
        if !names.is_empty() {
            lines.push(format!("{ty}用{}", names.join("、")));
        }
    }
    if lines.is_empty() {
        return format!("{}的社区方案里没有列出这一栏，不能确定该放什么。", c.name);
    }
    format!("{}的社区配装参考，{}。", c.name, lines.join("。"))
}
fn summary(c: &Card, q: &str) -> String {
    match c.kind.as_str() {
        "plan" => plan(c, q),
        "boss" => [
            c.name.as_str(),
            &c.note,
            &c.location,
            &c.tactic,
            &c.conflict,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("。"),
        "map" => format!("{}对应{}，地标有{}。", c.name, c.chapter, c.location),
        _ => [
            c.name.as_str(),
            &c.category,
            &c.effect,
            &c.stats,
            &c.conflict,
            &c.note,
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("。"),
    }
}
fn guide_question(q: &str) -> bool {
    any(
        q,
        &[
            "怎么",
            "是什么",
            "是哪个",
            "怎么打",
            "有啥",
            "什么",
            "如何",
            "哪",
            "掉",
            "谁",
            "效果",
            "几级",
            "属性",
            "用法",
            "介绍",
            "推荐",
            "配装",
            "怎么配",
            "机制",
            "战术",
            "武器",
            "装备",
            "饰品",
            "阶段",
            "获得",
            "获取",
            "铸魂",
            "多少",
            "几章",
            "几个",
            "区别",
            "好用",
            "怎么样",
            "呢",
            "强吗",
            "需要",
            "带",
            "打完",
            "打过",
            "死了",
            "击败",
            "打赢",
            "打死",
            "还活",
            "转场",
            "躲",
            "打法",
            "能换",
            "解释",
            "地标",
            "铃铛",
            "技能",
            "路线",
            "打错",
            "要闪",
            "换掉",
            "攻略",
        ],
    )
}
// A short location update can sit between a named map and a route question.
// Only cross that one turn, never cross an unrelated question or a new topic.
pub(super) fn prior<'a>(
    raw: &str,
    history: &'a [crate::brain::ChatTurn],
) -> Option<&'a crate::brain::ChatTurn> {
    let (last, earlier) = history.split_last()?;
    if any(
        raw,
        &["最后的区域", "最后一个区域", "最后一张图", "最后一张地图"],
    ) && matches!(
        norm(&last.user).trim_end_matches(['呀', '啊', '了']),
        "我进村" | "我进来" | "我到" | "进村" | "到了"
    ) {
        return earlier.last();
    }
    Some(last)
}
pub(super) fn answer(raw: &str, last: Option<&crate::brain::ChatTurn>) -> Option<Reply> {
    let q = norm(raw);
    let q = q.as_str();
    if any(
        q,
        &["最后的区域", "最后一个区域", "最后一张图", "最后一张地图"],
    ) && !unrelated(q)
    {
        let ids = resolve(q, last);
        let mut maps = ids.iter().map(|id| card(id)).filter(|c| c.kind == "map");
        if let Some(c) = maps.next()
            && maps.next().is_none()
        {
            return Some(reply(
                format!(
                    "{}对应{}。现有地图资料没有标明终点，还不能确认这是最后一个区域。",
                    c.name, c.chapter
                ),
                &c.refs,
            ));
        }
    }
    let clarifying = last.is_some_and(|p| p.assistant.contains("你说的火流星"))
        && q.chars().count() <= 12
        && any(q, &["boss", "首领", "武器", "武装", "装备", "鬼差"]);
    if any(
        q,
        &[
            "最新",
            "联网",
            "上网",
            "查一下",
            "搜一下",
            "今天",
            "刚更新",
            "补丁",
            "新闻",
            "看屏",
            "看图",
            "截图",
            "屏幕",
            "我现在",
            "我刚",
            "我有没有",
            "视频",
            "播放",
            "帮我写",
            "文档",
            "我的装备",
            "我已经",
            "血量",
            "还剩",
            "当前",
            "我这里",
            "现在这",
            "看一眼",
            "这套",
            "比较",
            "对比",
            "哪个好",
            "换掉",
            "强不强",
            "后期",
            "值不值得",
            "值得用",
            "值得练",
            "强度",
            "评价",
            "评测",
            "口碑",
            "t度",
            "排行",
        ],
    ) || gear_scene(q)
        || (!guide_question(q) && !clarifying)
    {
        return None;
    }
    let hits = resolve(q, last);
    if hits == ["B013", "I017"] {
        return Some(reply(
            "你说的火流星，是那位鬼差队长，还是同名的影之武装？",
            &[],
        ));
    }
    if any(
        q,
        &[
            "打完了",
            "打过了",
            "死了",
            "打死了",
            "击败了",
            "打赢了",
            "还活着",
        ],
    ) && hits.iter().any(|id| card(id).kind == "boss")
    {
        return Some(reply(
            "还没有这场的明确结算证据。血条消失也可能是换阶段或退场。",
            &[],
        ));
    }
    if q.contains("血条变") && q.contains("打错") {
        return Some(reply(
            "血条换名字可能是转阶段。比如白赤练会显示为献祭之蛇。新血条叫什么？",
            &card("B003").refs,
        ));
    }
    if any(q, &["结局条件", "几个结局", "多少个结局"]) {
        return Some(reply(
            "现有资料对结局数量和触发条件有分歧，暂时不能给出确定结论。",
            &[],
        ));
    }
    if any(q, &["饰品槽", "无量容量", "无界容量"])
        && any(q, &["开", "解锁", "扩", "升", "几个", "怎么点", "多少"])
    {
        return Some(reply(
            "攻略里饰品初始两槽，在铃铛的能力修行里逐级扩到六槽。找无量容量，有的攻略写成无界容量，以面板为准。",
            &card("SL004").refs,
        ));
    }
    if hits.is_empty() {
        if q.contains("蓝光") && any(q, &["闪", "挡", "躲", "弹", "怎么接"]) {
            return Some(reply(
                "按通用攻略，蓝光优先精准格挡，红光优先闪避。",
                &["S014".into()],
            ));
        }
        if q.contains("杀气") && any(q, &["没了怎么办", "怎么回", "耗尽怎么办"]) {
            return Some(reply(
                "可以切换主武器回杀气，留意另一把的冷却。",
                &card("SL001").refs,
            ));
        }
        if any(q, &["心法怎么点", "能力怎么点", "怎么洗点"]) {
            return Some(reply(
                "去铃铛找能力修行。你想扩饰品槽，还是提高暗源火花上限？",
                &card("SL005").refs,
            ));
        }
        return None;
    }
    if hits.len() != 1 {
        return None;
    }
    let id = hits[0];
    let c = card(id);
    let get = any(
        q,
        &[
            "怎么拿",
            "哪里拿",
            "哪拿",
            "哪里刷",
            "哪刷",
            "哪里出",
            "哪出",
            "怎么得",
            "获得",
            "获取",
            "哪儿",
            "在哪",
            "哪里",
            "谁掉",
            "谁给",
            "怎么找",
            "位置",
            "铃铛",
            "哪找",
            "地标",
            "哪一章",
            "第几章",
        ],
    );
    let drops = any(q, &["掉什么", "掉啥", "掉落", "奖励", "给什么", "出什么"]);
    let tactic = any(
        q,
        &[
            "怎么打",
            "怎么过",
            "招式",
            "打法",
            "战术",
            "怎么躲",
            "攻略",
            "怎么挡",
            "怎么破",
        ],
    );
    let info = any(
        q,
        &[
            "是什么",
            "哪个boss",
            "哪个首领",
            "是谁",
            "是哪个boss",
            "什么boss",
            "什么用",
            "什么效果",
            "什么武器",
            "啥用",
            "介绍",
            "有啥",
            "什么装备",
            "什么类型",
            "阶段",
            "叫什么",
            "属性",
            "怎么样",
            "效果",
            "什么槽",
            "哪个槽",
            "哪个栏",
            "怎么用",
            "哪个角色",
            "谁的",
        ],
    );
    let text = match c.kind.as_str() {
        "boss" if id == "B005" && any(q, &["隐藏", "缎带", "丝带", "触发"]) => {
            c.conflict.clone()
        }
        "boss" if drops && id == "B002" => c.conflict.clone(),
        "boss" if drops && !c.drops.is_empty() => format!(
            "攻略列出的{}掉落有{}。{}",
            c.name,
            c.drops.join("、"),
            if id == "B011" {
                "序章首次遭遇要分开看。"
            } else {
                ""
            }
        ),
        "boss" if drops => return None,
        "boss" if get && !c.location.is_empty() => format!(
            "{}的攻略位置在{}，对应章节{}。",
            c.name, c.location, c.chapter
        )
        .replace("，对应章节。", "。"),
        "boss" if tactic && !c.tactic.is_empty() => format!("{}，攻略建议{}。", c.name, c.tactic),
        "boss" if (info || clarifying) && !tactic => format!("{}。{}", c.name, c.note),
        "item" if get && !c.obtain.is_empty() => {
            format!("{}的获取线索是{}。{}", c.name, c.obtain, c.note)
        }
        "item" if q.contains("铸魂") && c.limit.contains("铸魂") => {
            format!("{}，{}。", c.name, c.limit)
        }
        "item" if id == "I010" && any(q, &["数值", "伤害", "多少", "属性"]) => {
            c.conflict.clone()
        }
        "item" if (info || clarifying) && !get => summary(c, q),
        "ability" if info => summary(c, q),
        "plan" if any(q, &["代价", "弱点", "缺点"]) && !c.cost.is_empty() => {
            format!("{}，{}。", c.name, c.cost)
        }
        "plan"
            if any(
                q,
                &[
                    "配",
                    "带",
                    "饰品",
                    "秘药",
                    "主武器",
                    "武装",
                    "能力",
                    "怎么玩",
                    "推荐",
                    "组成",
                    "需要",
                    "穿",
                    "搭",
                ],
            ) =>
        {
            plan(c, q)
        }
        "map"
            if c.location != "—"
                && any(q, &["铃铛", "几章", "哪章", "章节", "地标", "哪个区域"]) =>
        {
            summary(c, q)
        }
        "slot" if any(q, &["几个", "多少", "几格", "几个槽"]) => {
            format!("攻略列出的{}数量是{}。{}", c.name, c.count, c.effect)
        }
        _ => return None,
    };
    let mut refs = c.refs.clone();
    let preferred = if id == "B005" && text == c.conflict {
        "S018"
    } else if drops {
        "S010"
    } else {
        ""
    };
    refs.sort_by_key(|s| s != preferred);
    Some(reply(
        text.trim_end_matches(['。', '；']).to_owned() + "。",
        &refs,
    ))
}

pub(super) fn hud_tip(rows: &[(String, u8)], q: &str) -> Option<(String, NewsReference)> {
    if rows.len() != 1 || !super::pbz::tactics(q) || any(q, &["两个", "哪个", "先打"]) {
        return None;
    }
    let name = norm(&rows[0].0);
    let hits = lookup(&name);
    let id = hits.iter().find(|id| {
        let c = card(id);
        c.kind == "boss" && c.aliases.iter().any(|s| norm(s) == name)
    })?;
    let c = card(id);
    if c.tactic.is_empty() || *id == "B005" {
        return None;
    }
    let mut tip = reply(
        format!("血条是{}。攻略建议{}。", rows[0].0, c.tactic),
        &c.refs,
    );
    Some((tip.text, tip.refs.drain(..).next()?))
}

pub(super) fn context(
    raw: &str,
    last: Option<&crate::brain::ChatTurn>,
    rows: Option<&[(String, u8)]>,
) -> Vec<RagHit> {
    let q = norm(raw);
    let mut ids = resolve(&q, last);
    if let Some(rows) = rows {
        for (n, _) in rows {
            let name = norm(n);
            for id in lookup(&name) {
                if card(id).kind == "boss"
                    && card(id).aliases.iter().any(|a| norm(a) == name)
                    && !ids.contains(&id)
                {
                    ids.push(id)
                }
            }
        }
    }
    if ids.is_empty()
        || unrelated(&q)
        || (!guide_question(&q)
            && !gear_scene(&q)
            && rows.is_none()
            && !ids.iter().any(|id| {
                let c = card(id);
                matches!(c.kind.as_str(), "map" | "boss" | "item") && q.contains(&norm(&c.name))
            }))
    {
        return vec![];
    }
    ids.into_iter().take(3).map(|id|{
        let c=card(id);
        let info=summary(c,&q);
        let mut body=format!("{}。{}",info,c.obtain);
        if !c.goal.is_empty(){body.push_str(&c.goal);}
        RagHit{score:1.0,entry:crate::brain::rag::WikiEntry{
            id:format!("pbz-{id}"),game_id:"phantom_blade_zero".into(),title:c.name.clone(),aliases:Vec::new(),
            source_tag:SOURCE.into(),content:body.chars().take(225).collect(),
            anti_trap_warning:Some("社区参考。已装备必须有本轮装备标记，选中或未显示不能推断已穿戴或缺件。不能据攻略认定当前角色、进度或击杀。".into()),
        }}
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pbz_voice_repairs_stay_local() {
        let history = [
            crate::brain::ChatTurn {
                user: "你连戏梦山庄是哪都不知道吗？".into(),
                assistant: "".into(),
            },
            crate::brain::ChatTurn {
                user: "我进村了呀。".into(),
                assistant: "".into(),
            },
        ];
        let q = "整个地图最后的区域了吗？";
        assert!(
            answer(q, prior(q, &history))
                .unwrap()
                .text
                .contains("戏梦山庄")
        );
        for q in [
            "播放西梦山庄",
            "上面人偶下面是书",
            "鸣潮上面人偶怎么打",
            "我想听歌",
            "上面的人偶是哪个boss",
        ] {
            assert_eq!(correct_speech(q.to_string(), None), q);
            assert!(mention(q).is_none());
        }
        for q in [
            "我拿的真是雷霆枪吗",
            "火流星",
            "截图看看三面人偶",
            "播放破军",
            "我现在在戏梦山庄吗？",
            "破军好用啊",
        ] {
            assert!(mention(q).is_none(), "{q}");
        }
    }
    fn ask(q: &str) -> String {
        answer(q, None).unwrap_or_else(|| panic!("{q}")).text
    }
    #[test]
    fn pbz_wiki_integrity_and_aliases() {
        assert_eq!(INDEX.data.cards.len(), 68);
        assert_eq!(
            INDEX
                .data
                .cards
                .values()
                .map(|c| c.parts.len())
                .sum::<usize>(),
            21
        );
        for c in INDEX.data.cards.values() {
            assert!(!c.refs.is_empty());
            for s in &c.refs {
                assert!(INDEX.data.sources.contains_key(s));
            }
            for p in &c.parts {
                assert!(INDEX.data.cards.contains_key(&p.2));
            }
        }
        assert!(ask("献祭之蛇是哪个Boss").contains("白赤练"));
        assert!(ask("撕裂锯轮是谁").contains("荒行子"));
        assert!(ask("火流星怎么样").contains("还是"));
        assert!(ask("火流星怎么打").contains("格挡"));
        assert!(ask("火流星这件武器怎么获得").contains("廊桥"));
        assert!(ask("破军怎么获得").contains("斩骑"));
        assert!(ask("斩骑掉什么").contains("破军"));
        assert!(ask("血色森林有哪些铃铛").contains("亡命徒陷阱"));
        assert!(!ask("金面具黑衣人是谁").contains("魔渊"));
    }
    #[test]
    fn pbz_prevents_false_live_claims_and_conflicting_facts() {
        for q in [
            "我这套配装差什么",
            "我刚拿的破军能换掉哪把",
            "最新版本破军怎么获得",
            "联网查一下斩骑怎么打",
            "帮我写破军攻略",
            "我现在拿的什么武器",
            "破军好用啊",
            "帮我播放破军",
            "这两个先打谁",
        ] {
            assert!(answer(q, None).is_none(), "{q}");
        }
        assert!(ask("斩骑打完了吗").contains("结算"));
        assert!(ask("沐小葵隐藏阶段怎么触发").contains("不能确定"));
        assert!(ask("三张脸的魔偶掉什么武器").contains("冲突"));
        assert!(ask("残钢刃属性多少").contains("冲突"));
        assert!(ask("饰品槽怎么开到6个").contains("六槽"));
        assert!(ask("蓝光是不是要闪避").contains("格挡"));
        assert!(ask("杀气没了怎么办").contains("切换"));
        assert!(ask("心法怎么点").contains("能力修行"));
        assert!(ask("血条变了我是不是打错Boss了").contains("转阶段"));
        assert!(!scoped(false, false, "破军怎么获得"));
        assert!(!scoped(true, false, "鸣潮破军怎么获得"));
        assert!(scoped(false, true, "影之刃零破军怎么获得"));
    }
    #[test]
    fn pbz_loadouts_and_followup() {
        for (q, v) in [
            ("召唤流怎么配", "百相傩面"),
            ("破防流带什么", "破军"),
            ("吸血套怎么配", "贪狼"),
            ("流血流怎么配", "黑伤双刃"),
        ] {
            assert!(ask(q).contains(v));
        }
        let last = crate::brain::ChatTurn {
            user: "召唤流怎么配".into(),
            assistant: String::new(),
        };
        let a = answer("那饰品呢", Some(&last)).unwrap();
        assert!(
            a.text.contains("人偶木心") && a.text.contains("可选") && !a.text.contains("红妆鬼斩")
        );
        assert!(a.refs[0].url.contains("gamersky"));
        let ctx = context("我这套配装差什么", Some(&last), None);
        assert_eq!(ctx.len(), 1);
        assert!(
            ctx[0]
                .entry
                .anti_trap_warning
                .as_ref()
                .unwrap()
                .contains("已装备")
        );
        let last = crate::brain::ChatTurn {
            user: "这是什么boss".into(),
            assistant: "血条上写的是双蛇夫人：白赤练。".into(),
        };
        assert!(
            answer("那她怎么打", Some(&last))
                .unwrap()
                .text
                .contains("弦者")
        );
        assert!(hud_tip(&[("双蛇夫人：白赤练".into(), 50)], "这个boss怎么打").is_some());
        assert!(hud_tip(&[("未知白赤练".into(), 50)], "这个boss怎么打").is_none());
    }
    #[test]
    fn pbz_demonstrative_gear_variants_match_scene_without_false_positives() {
        assert!(gear_scene("那这一把刀怎么样?"));
        assert!(super::super::companion::Adapter::PhantomBlade.scene("那这一把刀怎么样?"));
        for q in [
            "这一把武器怎么样",
            "这把剑强吗",
            "这一把剑怎么用",
            "我这一把怎么样",
        ] {
            assert!(gear_scene(q), "{q}");
            assert!(super::super::companion::Adapter::PhantomBlade.scene(q), "{q}");
        }
        for negative in ["今天吃什么好", "联网查一下", "帮我播放"] {
            assert!(!gear_scene(negative), "{negative}");
            assert!(!super::super::companion::Adapter::PhantomBlade.scene(negative), "{negative}");
        }
    }
}
