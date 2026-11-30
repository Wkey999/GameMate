//! Zero-dependency local Okapi BM25 Wiki retrieval with CJK bigram tokenization,
//! player-slang alias expansion, and strict Noise Gate (`rag-refused`).
//! Also supports hot-loading external JSON packs from `%APPDATA%\GameJarvis\knowledge\*.json`.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WikiEntry {
    pub id: String,
    pub game_id: String,
    pub title: String,
    pub aliases: Vec<String>,
    pub anti_trap_warning: Option<String>,
    pub content: String,
    pub source_tag: String,
}

#[derive(Debug, Clone)]
pub struct RagHit {
    pub entry: WikiEntry,
    pub score: f64,
}

#[derive(Debug, Clone)]
pub enum RagSearchResult {
    Matched(Vec<RagHit>),
    NoEvidence,
}

const NOISE_GATE_MIN_SCORE: f64 = 3.6;

const CASUAL_STOPWORDS: &[&str] = &[
    "现在", "一点", "怎么", "什么", "没有", "不是", "可以", "这个", "那个", "已经", "一个",
    "一下", "起来", "出来", "不要", "不能", "的话", "还是", "就是", "因为", "所以", "如果",
    "但是", "哥们", "时候", "这么", "那么", "感觉", "其实", "真的", "确实", "然后", "或者",
    "而且", "不过", "可能", "应该", "觉得", "知道", "看到", "听到", "说话", "问题", "速度",
    "延迟", "回复", "声音", "模型", "设置", "有点", "快点", "为啥",
    "这里", "里是", "我在", "问您",
];

const SLANG_ALIASES: &[(&str, &str)] = &[
    ("老寒腿", "冻霜踏地 战灰 战技 卡利亚城寨"),
    ("女武神", "玛莲妮亚 圣树 腐败 水鸟乱舞"),
    ("月隐", "名刀月隐 盖尔坑道 居合 魔力"),
    ("黑剑", "玛利喀斯 法姆亚兹拉 烧树 灰城 不可逆"),
    ("归还塔", "归还塔 传送宝箱 神授桥 恩惠露滴护符 王城罗德尔"),
    ("药水", "塞尔维斯 琥珀药水 涅斐丽 食粪者 傀儡 支线"),
    ("大哥", "仿身泪滴 骨灰 永恒之城 诺克隆恩"),
    ("碎星", "拉塔恩 红狮子城 祭典 亚坛高原"),
    ("烧树", "巨人火焰大锅 灰城 罗德尔 不可逆 断支线 古兰桑克斯"),
    ("雷枪", "古兰桑克斯的雷电 传说武器 灰城 不可逆"),
    ("龙息废墟", "龙息废墟 陷阱宝箱 瑟利亚结晶坑道 盖利德"),
    ("红光", "影之刃零 红光 杀招 不可盾反 闪避"),
    ("幽影树碎片", "幽影地 幽影树庇护 减伤 增伤 收集"),
    ("大卢恩破碎", "魅惑失效 幽影城靠近 支线推进 不可逆 休里耶"),
    ("指头之母", "尤弥尔 梅蒂尔 教堂 吹哨 支线"),
    ("双月骑士", "蕾拉娜 恩希斯城 格挡 跳劈 月亮"),
    ("穿刺者", "梅瑟莫 幽影城 物种保藏库 火焰"),
    ("米塔恩", "约定之王 拉塔恩 幽影地 终局 Boss 圣光"),
    ("老鬼", "狂龙 贝勒 龙飨 埃贡 尖刺山"),
    ("大头", "幽门 大虎 虎先锋 卧虎寺 黑神话"),
    ("幽魂", "黑风山 广智 变身 大头 苍狼林"),
    ("隐藏图", "黑风山 金池长老 斯哈里国 紫云山 碧水洞"),
    ("紫云山", "晦月魔君 毒敌大王 靡道人 绣花针 盘丝洞 断支线"),
    ("杨戬", "二郎显圣真君 梅山 浮屠塔 芭蕉扇 隐藏结局"),
    ("百眼魔君", "黄花观 绣花针 盘丝岭 二阶段 金光"),
    ("法环新手", "新手 逃课 开荒 盖利德 老龙 玛尔基特"),
    ("宫崎英高", "宫崎英高 老贼 笑话 故事 小时候 快慢刀 读指令 传送陷阱 符节 毒沼泽"),
    ("老贼", "宫崎英高 笑话 故事 小时候 快慢刀 读指令 传送陷阱 毒沼泽"),
    ("笑话", "宫崎英高 笑话 故事 段子 小时候 锁定 传送陷阱 快慢刀"),
    ("段子", "宫崎英高 笑话 故事 段子 小时候"),
    ("故事", "宫崎英高 小时候 故事 笑话 作业刷新 电梯符节"),
    ("三百六十五里路", "三百六十五里路 365里路 跑图 坐牢 唱歌 改词 交界地"),
    ("365里路", "三百六十五里路 365里路 跑图 坐牢 唱歌 改词 交界地"),
    ("兰斯桑克斯", "古龙兰斯桑克斯 亚坛高原 弃置棺材 城墙旁小径 红雷 薙刀"),
    ("石像鬼", "石像鬼 英雄石像鬼 黑剑眷属 免疫出血 打击"),
    ("双大树守卫", "大树守卫 正门台阶 幻影树 赐福 逃课"),
    ("坠星兽物", "坠星兽物 亚坛高原 陨石坑 重力 打击"),
    ("王城城区", "王城罗德尔 王城城墙前方 进王城"),
    ("龙装大树守卫", "龙装大树守卫 王城城墙前方 王城城区入口"),
];

pub fn expand_query_aliases(query: &str) -> String {
    let mut expanded = query.to_string();
    let lower = query.to_ascii_lowercase();
    for (slang, canonical) in SLANG_ALIASES {
        if lower.contains(&slang.to_ascii_lowercase()) {
            expanded.push(' ');
            expanded.push_str(canonical);
        }
    }
    expanded
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x4E00..=0x9FFF | 0x3400..=0x4DBF)
}

pub fn tokenize_zh_en(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut ascii_buf = String::new();
    let mut cjk_run: Vec<char> = Vec::new();

    let flush_ascii = |buf: &mut String, out: &mut Vec<String>| {
        if !buf.is_empty() {
            if buf.len() >= 2 {
                out.push(buf.to_ascii_lowercase());
            }
            buf.clear();
        }
    };

    let flush_cjk = |run: &mut Vec<char>, out: &mut Vec<String>| {
        if run.is_empty() {
            return;
        }
        if run.len() == 1 {
            out.push(run[0].to_string());
        } else {
            for win in run.windows(2) {
                let mut s = String::with_capacity(6);
                s.push(win[0]);
                s.push(win[1]);
                out.push(s);
            }
        }
        run.clear();
    };

    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            flush_cjk(&mut cjk_run, &mut tokens);
            ascii_buf.push(ch);
        } else if is_cjk(ch) {
            flush_ascii(&mut ascii_buf, &mut tokens);
            cjk_run.push(ch);
        } else {
            flush_ascii(&mut ascii_buf, &mut tokens);
            flush_cjk(&mut cjk_run, &mut tokens);
        }
    }
    flush_ascii(&mut ascii_buf, &mut tokens);
    flush_cjk(&mut cjk_run, &mut tokens);
    tokens
}

pub struct LocalKnowledgeIndex {
    entries: Vec<WikiEntry>,
    doc_tfs: Vec<HashMap<String, usize>>,
    doc_lens: Vec<usize>,
    avg_dl: f64,
    df: HashMap<String, usize>,
}

impl LocalKnowledgeIndex {
    pub fn load_default() -> Self {
        let mut entries = builtin_entries();
        if let Some(cfg_dir) = dirs::config_dir() {
            let knowledge_dir = cfg_dir.join("GameJarvis").join("knowledge");
            load_json_packs_from_dir(&knowledge_dir, &mut entries);
        }
        Self::from_entries(entries)
    }

    pub fn from_entries(entries: Vec<WikiEntry>) -> Self {
        let mut doc_tfs = Vec::with_capacity(entries.len());
        let mut doc_lens = Vec::with_capacity(entries.len());
        let mut df: HashMap<String, usize> = HashMap::new();
        let mut total_len = 0usize;

        for entry in &entries {
            let combined = format!(
                "{} {} {} {}",
                entry.title,
                entry.aliases.join(" "),
                entry.anti_trap_warning.as_deref().unwrap_or(""),
                entry.content
            );
            let toks = tokenize_zh_en(&combined);
            total_len += toks.len();
            doc_lens.push(toks.len());

            let mut tf: HashMap<String, usize> = HashMap::new();
            let mut seen = HashSet::new();
            for t in toks {
                *tf.entry(t.clone()).or_insert(0) += 1;
                if seen.insert(t.clone()) {
                    *df.entry(t).or_insert(0) += 1;
                }
            }
            doc_tfs.push(tf);
        }

        let avg_dl = if entries.is_empty() {
            1.0
        } else {
            (total_len as f64) / (entries.len() as f64)
        };

        Self {
            entries,
            doc_tfs,
            doc_lens,
            avg_dl: avg_dl.max(1.0),
            df,
        }
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    pub fn entry_count_for_game(&self, game_id: &str) -> usize {
        self.entries.iter().filter(|e| e.game_id == game_id).count()
    }

    pub fn search(&self, game_id: Option<&str>, query: &str, top_k: usize) -> RagSearchResult {
        if self.entries.is_empty() {
            return RagSearchResult::NoEvidence;
        }
        let expanded = expand_query_aliases(query);
        let q_tokens: Vec<String> = tokenize_zh_en(&expanded)
            .into_iter()
            .filter(|t| !CASUAL_STOPWORDS.contains(&t.as_str()))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        if q_tokens.is_empty() {
            return RagSearchResult::NoEvidence;
        }

        let query_lower = query.to_ascii_lowercase();
        let has_slang_hit = SLANG_ALIASES
            .iter()
            .any(|(slang, _)| query_lower.contains(&slang.to_ascii_lowercase()));

        let n = self.entries.len() as f64;
        let k1 = 1.5;
        let b = 0.75;
        let mut scored = Vec::new();

        for (idx, entry) in self.entries.iter().enumerate() {
            if let Some(gid) = game_id {
                if entry.game_id != gid {
                    continue;
                }
            }
            let dl = (self.doc_lens[idx] as f64).max(1.0);
            let tf_map = &self.doc_tfs[idx];
            let mut score = 0.0_f64;
            let mut matched_terms = 0usize;

            for qt in &q_tokens {
                let Some(&tf) = tf_map.get(qt) else {
                    continue;
                };
                matched_terms += 1;
                let doc_freq = *self.df.get(qt).unwrap_or(&0) as f64;
                let idf = ((n - doc_freq + 0.5) / (doc_freq + 0.5) + 1.0).ln();
                let tf_f = tf as f64;
                let denom = tf_f + k1 * (1.0 - b + b * (dl / self.avg_dl));
                score += idf * ((tf_f * (k1 + 1.0)) / denom);
            }

            let title_lower = entry.title.to_ascii_lowercase();
            let alias_or_title_hit = entry
                .aliases
                .iter()
                .any(|alias| query_lower.contains(&alias.to_ascii_lowercase()))
                || q_tokens.iter().any(|qt| title_lower.contains(qt.as_str()));

            if score >= NOISE_GATE_MIN_SCORE
                && (matched_terms >= 2 || has_slang_hit || alias_or_title_hit)
            {
                scored.push(RagHit {
                    entry: entry.clone(),
                    score,
                });
            }
        }

        scored.sort_by(|a, b| b.score.total_cmp(&a.score));
        if let Some(top_score) = scored.first().map(|h| h.score) {
            let min_relative = (top_score * 0.50).max(NOISE_GATE_MIN_SCORE);
            scored.retain(|h| h.score >= min_relative);
        }
        scored.truncate(top_k);

        if scored.is_empty() {
            RagSearchResult::NoEvidence
        } else {
            RagSearchResult::Matched(scored)
        }
    }
}

fn load_json_packs_from_dir(dir: &Path, out: &mut Vec<WikiEntry>) {
    if !dir.is_dir() {
        return;
    }
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("json"))
                    .unwrap_or(false)
            {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(mut items) = serde_json::from_str::<Vec<WikiEntry>>(&raw) {
                        out.append(&mut items);
                    }
                }
            }
        }
    }
}

fn builtin_entries() -> Vec<WikiEntry> {
    vec![
        WikiEntry {
            id: "er-ancient-ruins-precipice".into(),
            game_id: "elden_ring".into(),
            title: "古遗迹断崖（m39 · 亚坛高原入口的木栈道吊桥区）".into(),
            aliases: vec![
                "古遗迹断崖".into(),
                "古一遗迹断崖".into(),
                "遗迹断崖".into(),
                "木栈道".into(),
                "吊桥".into(),
                "亚坛高原入口".into(),
            ],
            anti_trap_warning: Some("这里是悬空栈道区：木栈道与吊桥两侧没有缓冲平台，掉下去直接摔死，别为了捡远处石墙边的东西硬跳。".into()),
            content: "古遗迹断崖位于本体交界地，是通往亚坛高原（王城外围）的入口过渡区，地图编号 m39（例如 m39_20_00_00）。场景特征是沿山体悬空延伸的木栈道、中段连接的吊桥，以及远处高耸的灰色石墙与断壁。沿栈道一直往里走即可进入亚坛高原地界，这一段没有主线 Boss，属于纯过渡地图，主要风险是栈道与吊桥下方的深渊坠落。".into(),
            source_tag: "内置法环百科 · 区域与陷阱".into(),
        },
        WikiEntry {
            id: "er-lansseax-altus".into(),
            game_id: "elden_ring".into(),
            title: "古龙兰斯桑克斯（亚坛高原初遇半血飞走与二战位置）".into(),
            aliases: vec![
                "兰斯桑克斯".into(),
                "古龙兰斯桑克斯".into(),
                "古龙".into(),
                "弃置棺材".into(),
                "兰斯桑克斯的薙刀".into(),
            ],
            anti_trap_warning: Some("从古遗迹断崖上到亚坛高原「弃置棺材」赐福往北坡走时，古龙兰斯桑克斯会从天而降；打到大约 60% 血量它会直接飞走消失，这是正常的剧情转场不是 Bug！不用四处找它。".into()),
            content: "兰斯桑克斯二战固定在「城墙旁小径」赐福点西南方的高台草坡上刷新（需夜晚或重新坐火触发）。打法：骑马绕腿修脚或用远距离/大体型战技打头胸（古龙全身极硬但头部倍率高），见到红雷蓄力横扫与跳砸要立刻骑马横冲或滚无敌帧躲开；彻底击败掉落红雷祷告「兰斯桑克斯的薙刀」。".into(),
            source_tag: "内置法环百科 · Boss遭遇".into(),
        },
        WikiEntry {
            id: "er-altus-plateau-routes".into(),
            game_id: "elden_ring".into(),
            title: "亚坛高原入口（弃置棺材、黄金种子与碎星祭典触发）".into(),
            aliases: vec![
                "亚坛高原".into(),
                "弃置棺材".into(),
                "城墙旁小径".into(),
                "黄金种子".into(),
            ],
            anti_trap_warning: Some("只要坐上亚坛高原的任意一座赐福（例如弃置棺材或三岔口），盖利德红狮子城就会立刻触发「碎星拉塔恩祭典」并跳过老将+熔炉双 Boss 房；另外弃置棺材上坡后的金黄草坡左侧有 1 颗黄金种子。".into()),
            content: "从古遗迹断崖上梯子坐火「弃置棺材」后，主路沿坡道往上穿过废墟往王城方向推进；沿途可拿黄金种子、解锁三岔口赐福并触发古龙兰斯桑克斯初遇，想进王城需击败至少两个碎片君王大卢恩并击败城门外的龙装大树守卫。".into(),
            source_tag: "内置法环百科 · 区域攻略".into(),
        },
        WikiEntry {
            id: "er-leyndell-outer-gate-sentinels".into(),
            game_id: "elden_ring".into(),
            title: "正门台阶：双大树守卫逃课路线与「幻影树」赐福".into(),
            aliases: vec![
                "双大树守卫".into(),
                "大树守卫".into(),
                "正门台阶".into(),
                "王城外围幻影树".into(),
                "幻影树".into(),
                "坠星兽物".into(),
            ],
            anti_trap_warning: Some("门口两只大树守卫之间的台阶本身没有赐福，别在门外硬莽两只围殴！标准逃课打法是骑托雷特直接贴边高速冲进正门拱洞，穿过门洞立刻就能摸到门后的「王城外围幻影树」赐福和黄金种子。".into()),
            content: "摸完门后的「王城外围幻影树」赐福再回头：在门洞卡视角就能把两只大树守卫一只一只单拉出来逐个击杀，死了就从门后复活，完全不用重跑长坡（击败掉黄金树大盾与英雄卢恩）。另外大树守卫台阶往西偏草坡的陨石坑里藏着一只高血量「坠星兽物」，不想打可骑马绕开，击败掉锻造石。".into(),
            source_tag: "内置法环百科 · 逃课与赐福".into(),
        },
        WikiEntry {
            id: "er-leyndell-capital-rampart-entry".into(),
            game_id: "elden_ring".into(),
            title: "王城外围深处与王城城区入口：龙装大树守卫与「王城城墙前方」".into(),
            aliases: vec![
                "王城城区".into(),
                "进王城".into(),
                "王城怎么进".into(),
                "王城城墙前方".into(),
                "龙装大树守卫".into(),
                "王城外围深处".into(),
                "王城北侧城墙外".into(),
                "王城外围内侧".into(),
                "王城外围战场".into(),
                "隐居商人的破屋".into(),
                "罗德尔入口".into(),
            ],
            anti_trap_warning: Some("王城外围内侧还没有进入罗德尔主城区！真正的城区大门在王城外围东北最北端的「王城城墙前方」，门口守着「龙装大树守卫」，且至少需持有 2 个大卢恩才能解开进城封印。".into()),
            content: "在王城外围深处沿城墙内侧向东北绕行，沿途可解锁「王城外围战场」「隐居商人的破屋」等赐福；继续往北绕到城墙北端坡道即为「王城城墙前方」与守门 Boss「龙装大树守卫」，击败它进门即可进入王城罗德尔城区（也可走地下深根底层菲雅支线传送门绕进城内）。".into(),
            source_tag: "内置法环百科 · 区域攻略".into(),
        },
        WikiEntry {
            id: "er-gargoyles-and-kindred".into(),
            game_id: "elden_ring".into(),
            title: "石像鬼与黑剑眷属（异常免疫与打击弱点）".into(),
            aliases: vec![
                "石像鬼".into(),
                "英雄石像鬼".into(),
                "黑剑眷属".into(),
                "双石像鬼".into(),
            ],
            anti_trap_warning: Some("所有石像鬼与黑剑眷属完全免疫出血、冻伤、中毒与猩红腐败！打这种石质敌别拿太刀/出血流硬刮痧。".into()),
            content: "石像鬼与黑剑眷属弱「打击（锤/连枷/大棒）」和「魔力/辉石」伤害，打法优先绕胯下修双脚，看到它振翅喷毒雾（绿雾）或放黑剑红黑剑气立刻往侧后方拉开；王城外围通往城墙与希芙拉河导水桥均有出现。".into(),
            source_tag: "内置法环百科 · Boss对策".into(),
        },
        WikiEntry {
            id: "er-tower-of-return".into(),
            game_id: "elden_ring".into(),
            title: "归还塔传送宝箱与王城神授桥".into(),
            aliases: vec!["啜泣半岛".into(), "恩惠露滴护符".into(), "王城罗德尔".into(), "孤岛".into()],
            anti_trap_warning: Some("被归还塔顶楼陷阱宝箱传到王城神授桥并不代表推进到王城主线，通往内城的升降机此时无法使用。".into()),
            content: "啜泣半岛西南角归还塔顶部的宝箱会把玩家直接传送到王城罗德尔的神授桥赐福附近。旁边巨型魔像守着宝箱里的恩惠露滴护符（持续回血），激活神授桥赐福后可通过地图传送离开，不必强打魔像。".into(),
            source_tag: "内置法环百科 · 区域与陷阱".into(),
        },
        WikiEntry {
            id: "er-seluvis-potion".into(),
            game_id: "elden_ring".into(),
            title: "塞尔维斯的药水（涅斐丽与食粪者支线分歧）".into(),
            aliases: vec!["琥珀药水".into(), "涅斐丽".into(), "百智爵士".into(), "傀儡".into()],
            anti_trap_warning: Some("千万不要把药水喂给涅斐丽！否则涅斐丽立刻变成傀儡并永久断掉后续海德要塞古龙岩锻造石奖励。".into()),
            content: "正确防坑路线：要么把药水交给圆桌厅堂的百智爵士基甸奥夫尼销毁（保住涅斐丽和肯尼斯海德后续支线拿2个古龙岩锻造石），要么在下水道喂给已被绑住的食粪者拿到最强重装傀儡。".into(),
            source_tag: "内置法环百科 · 高危支线".into(),
        },
        WikiEntry {
            id: "er-burn-erdtree-missables".into(),
            game_id: "elden_ring".into(),
            title: "烧树与击杀黑剑玛利喀斯的不可逆断档清单".into(),
            aliases: vec!["巨人火焰大锅".into(), "灰城".into(), "王城消失".into(), "不可逆".into()],
            anti_trap_warning: Some("击败法姆亚兹拉的黑剑玛利喀斯后王城会变成灰城，以下物品和支线将永久无法补拿。".into()),
            content: "击杀黑剑前务必确认：1) 王城金色大枪「古兰桑克斯的雷电」（传说武器成就必需）；2) 死眠少女与金面具在王城阶段的对话；3) 柯林支线与王城原版武器道具。点巨人火焰大锅前也建议先清完圆桌和王城常规探索。".into(),
            source_tag: "内置法环百科 · 不可逆预警".into(),
        },
        WikiEntry {
            id: "er-bolt-of-gransax".into(),
            game_id: "elden_ring".into(),
            title: "古兰桑克斯的雷电（唯一永久错过传说武器）".into(),
            aliases: vec!["传说武器".into(), "白金成就".into(), "王城大枪".into()],
            anti_trap_warning: Some("击败黑剑把王城变为灰城后，古兰桑克斯的雷电将永久消失，只能等下一周目补拿。".into()),
            content: "在王城罗德尔击败初始之王葛孚雷（灵庙幻影）后，从赐福点往西下电梯，跳到巨大石枪模型上走过去即可拾取古兰桑克斯的雷电，需要 20 力气、40 灵巧。".into(),
            source_tag: "内置法环百科 · 传说收集".into(),
        },
        WikiEntry {
            id: "er-ranni-quest".into(),
            game_id: "elden_ring".into(),
            title: "菈妮支线核心节点与推进顺序".into(),
            aliases: vec!["群星结局".into(), "雪魔女".into(), "猎杀指头刀".into(), "暗月大剑".into()],
            anti_trap_warning: Some("不要攻击布莱泽或伊吉；在打败碎星之前若三姊妹塔卡住，先推进碎星祭典。".into()),
            content: "核心顺序：利耶尼亚卡利亚城寨后方魔法师塔见菈妮并依次与楼下三人对话 → 盖利德击败碎星拉塔恩开启永恒之城诺克隆恩 → 拿猎杀指头刀交还菈妮得颠倒沙漏 → 经蕾娜魔法师塔传至安瑟尔河拾取娇小菈妮并与赐福对话 → 击败灾厄影子与艾丝缇，进满月女王宝箱拿暗月戒指，最终前往月光祭坛戴上戒指完成支线拿暗月大剑。".into(),
            source_tag: "内置法环百科 · 支线攻略".into(),
        },
        WikiEntry {
            id: "er-radahn-festival".into(),
            game_id: "elden_ring".into(),
            title: "碎星拉塔恩祭典触发条件".into(),
            aliases: vec!["红狮子城".into(), "亚坛高原".into(), "老将".into()],
            anti_trap_warning: Some("如果在祭典触发前直接去红狮子城，会遇到狮子混种+熔炉骑士双Boss战；先触发祭典可跳过并直接打碎星。".into()),
            content: "触发碎星祭典只需满足其一：1) 激活任意一座亚坛高原赐福点；2) 推进菈妮支线并让布莱泽提示去参加祭典。触发后传送到红狮子城直接与城主对话开战。".into(),
            source_tag: "内置法环百科 · Boss前置".into(),
        },
        WikiEntry {
            id: "er-hoarfrost-stomp".into(),
            game_id: "elden_ring".into(),
            title: "战灰：冻霜踏地（俗称：老寒腿）".into(),
            aliases: vec!["老寒腿".into(), "隐形粪金龟".into(), "卡利亚城寨".into()],
            anti_trap_warning: None,
            content: "位于湖之利耶尼亚的卡利亚城寨正门东侧（城墙外浅水池），地上会有一只隐形粪金龟绕着圈跑出白色脚印，站在脚印路径上提前挥刀或释放范围攻击击杀即可获得战灰冻霜踏地。".into(),
            source_tag: "内置法环百科 · 战灰".into(),
        },
        WikiEntry {
            id: "er-moonveil".into(),
            game_id: "elden_ring".into(),
            title: "名刀月隐（智敏武士刀）".into(),
            aliases: vec!["月隐".into(), "盖尔坑道".into(), "熔岩土龙".into()],
            anti_trap_warning: None,
            content: "位于盖利德与宁姆格福交界处的「盖尔坑道」深处，击败坑道尽头的 Boss 熔岩土龙即可直接掉落名刀月隐，需要 12 力气、18 灵巧、23 智力，战技隙间月影削韧和出手速度极佳。".into(),
            source_tag: "内置法环百科 · 武器".into(),
        },
        WikiEntry {
            id: "er-mimic-tear".into(),
            game_id: "elden_ring".into(),
            title: "骨灰：仿身泪滴（俗称：大哥）".into(),
            aliases: vec!["大哥".into(), "永恒之城".into(), "黑夜神域".into()],
            anti_trap_warning: Some("需要石剑钥匙开启黑夜神域内的小恶魔封印门，且召唤时消耗的是血量（HP）而非专注值（FP）。".into()),
            content: "击败碎星拉塔恩后，从雾林陨石坑进入永恒之城诺克隆恩，一路推到「黑夜神域」，跳过屋顶进入教堂上层并用 1 把石剑钥匙打开雾门，箱子里就是仿身泪滴的骨灰。".into(),
            source_tag: "内置法环百科 · 骨灰".into(),
        },
        WikiEntry {
            id: "er-dragon-burnt-chest".into(),
            game_id: "elden_ring".into(),
            title: "龙息废墟陷阱宝箱（瑟利亚结晶坑道）".into(),
            aliases: vec!["矿洞".into(), "前期被抓".into(), "盖利德".into()],
            anti_trap_warning: Some("在地下室最里面开错门会直接被传到高等级瑟利亚结晶坑道，且未坐火逃出坑道前无法使用地图传送。".into()),
            content: "若开局不小心被传进瑟利亚结晶坑道，不要跟虫丝虾怪硬拼，直接从木屋下坡一路向右下钻进洞口就能摸到赐福，走出洞口来到沼泽外面即可恢复自由传送。".into(),
            source_tag: "内置法环百科 · 区域与陷阱".into(),
        },
        WikiEntry {
            id: "er-malenia".into(),
            game_id: "elden_ring".into(),
            title: "米凯拉的锋刃玛莲妮亚（女武神）".into(),
            aliases: vec!["女武神".into(), "圣树".into(), "水鸟乱舞".into(), "冻伤".into()],
            anti_trap_warning: None,
            content: "弱火与异常状态（冻伤、出血），冻伤触发可强行打断她的「水鸟乱舞」起跳。携带大盾或猎犬步法/冰壶可大幅降低一阶段水鸟乱舞翻车率。".into(),
            source_tag: "内置法环百科 · Boss打法".into(),
        },
        WikiEntry {
            id: "er-sote-dlc-entry".into(),
            game_id: "elden_ring".into(),
            title: "黄金树幽影 DLC 进入条件（无 Steam 新增成就）".into(),
            aliases: vec!["幽影地".into(), "鲜血君王".into(), "蒙格".into(), "干枯手臂".into()],
            anti_trap_warning: Some("进入 DLC 必须同时击败「碎星拉塔恩」与鲜血君王「蒙格」，且 DLC 在 Steam 上没有新增成就。".into()),
            content: "在利耶尼亚推进白面具梵雷支线（或从雪原传送门进入蒙格温王朝）击败蒙格，并确保盖利德的碎星拉塔恩已死，随后触碰蒙格场地尽头茧里伸出的干枯手臂即可进入幽影地。".into(),
            source_tag: "内置法环百科 · DLC前置".into(),
        },
        // ---------- 艾尔登法环本体：补充高频防踩坑 ----------
        WikiEntry {
            id: "er-caelid-dragon".into(),
            game_id: "elden_ring".into(),
            title: "盖利德老龙（桂奥尔）无限刷卢恩卡点提醒".into(),
            aliases: vec!["桂奥尔".into(), "白龙".into(), "刷卢恩".into(), "法罗斯要塞".into()],
            anti_trap_warning: Some("切勿在没有出血武器或不想永久少一个刷新点的情况下彻底打死桂奥尔！若想重复刷 5 万卢恩，残血秒死后立刻骑马坐法罗斯要塞赐福可卡刷新。".into()),
            content: "桂奥尔位于盖利德法罗斯要塞旁，不会还手。前期可用打刀/鸡腿等出血武器修脚迅速积累前期启动等级；若打死后想留种，必须在死亡动画消失前冲回赐福休息。".into(),
            source_tag: "内置法环百科 · 开荒技巧".into(),
        },
        WikiEntry {
            id: "er-morgott-shackle".into(),
            game_id: "elden_ring".into(),
            title: "帕奇与玛尔基特/蒙葛特的囚具（双倍机关触发器）".into(),
            aliases: vec!["蒙葛特的囚具".into(), "玛尔基特的囚具".into(), "帕奇".into(), "蒙流洞窟".into()],
            anti_trap_warning: Some("打蒙流洞窟帕奇时残血别贪刀直接砍死！停手让他投降才能开商店买「玛尔基特的囚具」和金鸡爪配方。".into()),
            content: "玛尔基特/蒙葛特的囚具不仅能压制 Boss 两次，在野外地牢大范围震地还能直接远距离触发隐藏墙壁与喷火柱机关，是最实用的防阴间机关神器。".into(),
            source_tag: "内置法环百科 · 支线与机关".into(),
        },
        WikiEntry {
            id: "er-ranni-frenzied-lock".into(),
            game_id: "elden_ring".into(),
            title: "癫火三指锁定结局与米凯拉的金针解除法".into(),
            aliases: vec!["癫火".into(), "三指".into(), "金针".into(), "米莉森".into(), "龙王".into()],
            anti_trap_warning: Some("在王城下水道最底层脱光衣服推开红门拥抱三指后，会强制锁定癫火结局且梅琳娜永久离队！若后悔必须走完米莉森支线拿金针，在天空城龙王场地使用才能解除。".into()),
            content: "如果在烧树前自己烧了自己（癫火线），虽然能保住梅琳娜不死，但她也会与你彻底决裂；普通一周目做群星结局务必注意不要误摸王城地下红门。".into(),
            source_tag: "内置法环百科 · 结局锁死警告".into(),
        },
        WikiEntry {
            id: "er-rold-medallion".into(),
            game_id: "elden_ring".into(),
            title: "洛德符节与前往巨人山顶的主线路线".into(),
            aliases: vec!["洛德符节".into(), "洛德大升降机".into(), "黄金树入口荆棘".into(), "去巨人山顶".into()],
            anti_trap_warning: None,
            content: "击败蒙葛特后，查看黄金树入口的荆棘，再回艾尔登宝座赐福休息。梅琳娜会给你完整的洛德符节。经王城东侧穿过禁域，在洛德大升降机举起这枚符节可前往巨人山顶。圣树秘密符节才分左右两半，用于同一座升降机的另一条路线，前往化圣雪原。".into(),
            source_tag: "内置法环百科 · 主线".into(),
        },
        WikiEntry {
            id: "er-snowfield-albus".into(),
            game_id: "elden_ring".into(),
            title: "化圣雪原圣树秘密符节（白金村老头防漏）".into(),
            aliases: vec!["圣树秘密符节".into(), "化圣雪原".into(), "艾尔布斯".into(), "白金村".into()],
            anti_trap_warning: Some("右符节在白金村伪装成大罐子的 NPC 艾尔布斯身上，翻滚打破罐子即可对话领取，切勿用重击误伤。".into()),
            content: "右符节在利耶尼亚西南山脚下的白金村石桥附近伪装罐子里，左符节在巨人山顶索尔城顶层；集齐后在洛德大升降机切换「举起秘密符节」即可进入化圣雪原并通往圣树与蒙格温王朝传送门。".into(),
            source_tag: "内置法环百科 · 隐藏区域".into(),
        },
        WikiEntry {
            id: "er-goldmask-law-of-regression".into(),
            game_id: "elden_ring".into(),
            title: "金面具支线与王城雕像「回归性原理」解密".into(),
            aliases: vec!["金面具".into(), "柯林".into(), "回归性原理".into(), "拉达冈".into()],
            anti_trap_warning: Some("烧树进入灰城前必须在王城罗德尔「黄金树大教堂」上层捡取祷告书并把智力堆到 37（可戴双贤辉石头罩+护符+大卢恩凑够）对着拉达冈雕像使用「回归性原理」。".into()),
            content: "先在亚坛高原通往风车村的断桥找到金面具，通知圆桌/亚坛的柯林；进入王城二楼捡取《黄金律法原本》学回归性原理，对着电梯下去后的雕像施放即可揭示拉达冈=玛莉卡，继续推进完美律法结局。".into(),
            source_tag: "内置法环百科 · 支线防断".into(),
        },
        WikiEntry {
            id: "er-diallos-jarburg".into(),
            game_id: "elden_ring".into(),
            title: "壶村小壶与狄亚罗斯支线奖励提醒".into(),
            aliases: vec!["壶村".into(), "小壶".into(), "狄亚罗斯".into(), "亚历山大".into()],
            anti_trap_warning: Some("壶村禁止在未完成亚历山大天空城结局前误杀任何温顺活壶！打死大壶战士亚历山大的前提是到天空城完成他的决斗。".into()),
            content: "火山官邸完成狄亚罗斯对话后他会去壶村当维壶师，多次坐火推进剧情可触发偷猎者事件并获得霍斯劳花瓣鞭与战友的壶护符。".into(),
            source_tag: "内置法环百科 · 支线防断".into(),
        },
        WikiEntry {
            id: "er-malenia-waterfowl".into(),
            game_id: "elden_ring".into(),
            title: "玛莲妮亚（女武神）水鸟乱舞与冻伤打断".into(),
            aliases: vec!["水鸟乱舞".into(), "女武神".into(), "大冰壶".into(), "冰冻壶".into()],
            anti_trap_warning: Some("女武神约 70% 血量起手升空准备「水鸟乱舞」时，向她扔一颗大冰冻壶可直接触发冻伤硬直把她从空中打断！二阶段开局「猩红艾奥尼亚」必须跑开不能贪刀。".into()),
            content: "常规翻滚应对水鸟：第一段迅速后跑拉远，第二段向前贴身翻滚穿过，第三段向相反方向走位或轻滚；带大冰壶是最稳定的容错保险。".into(),
            source_tag: "内置法环百科 · Boss对策".into(),
        },
        // ---------- 黄金树幽影 DLC 专题 ----------
        WikiEntry {
            id: "er-dlc-scadutree-blessing".into(),
            game_id: "elden_ring".into(),
            title: "黄金树幽影 DLC 数值机制：幽影树庇护优先于人物等级".into(),
            aliases: vec!["幽影树庇护".into(), "幽影树碎片".into(), "灵灰庇护".into(), "脆皮".into()],
            anti_trap_warning: Some("幽影地是独立倍率缩放！人物就算 250 级，幽影树庇护 0 级进去小兵也能两刀秒你；进图第一件事是先沿大道与教堂收集幽影树碎片把庇护堆高。".into()),
            content: "幽影树庇护只影响角色在幽影地内的攻防倍率，灵灰庇护影响骨灰与灵马。12 级前每级提升巨大，建议推蕾拉娜前至少 4 级、推梅瑟莫前至少 10 级、打米塔恩前尽量 16~20 级。".into(),
            source_tag: "内置幽影地百科 · 核心机制".into(),
        },
        WikiEntry {
            id: "er-dlc-great-rune-shatter".into(),
            game_id: "elden_ring".into(),
            title: "DLC 巨坑：靠近幽影城「大卢恩破碎」全局支线临界点".into(),
            aliases: vec!["大卢恩破碎".into(), "魅惑".into(), "休里耶".into(), "穆尔".into(), "蕾妲".into()],
            anti_trap_warning: Some("千万注意！只要走过大道十字或靠近幽影城正门（或高地），就会强制触发「某个大卢恩已破碎」并解除米凯拉对全员的魅惑，此前没买齐穆尔物品、没拿休里耶秘药或没推进对话会部分锁死！".into()),
            content: "触发破碎前请先找红狮子弗蕾雅、角人、休里耶、穆尔、丹恩全部对话一遍；破碎后立刻回去和每位 NPC 重新对话，才能把休里耶的「黑色浓浆」、穆尔「虫丝圣徒」、蕾妲「内斗选择」正确接上。".into(),
            source_tag: "内置幽影地百科 · 不可逆预警".into(),
        },
        WikiEntry {
            id: "er-dlc-messmer-and-burning".into(),
            game_id: "elden_ring".into(),
            title: "穿刺者梅瑟莫与幽影树封存树「烧树」结局断档点".into(),
            aliases: vec!["梅瑟莫".into(), "物种保藏库".into(), "烧封存树".into(), "花蕾圣女".into(), "蕾妲大混战".into()],
            anti_trap_warning: Some("在打完幽影城「穿刺者梅瑟莫」和劳弗古遗迹「花蕾圣女萝米娜」后，用梅瑟莫的火种在「劳弗古遗迹高台」烧掉封存树，会直接锁定最后地图艾尼尔·伊利姆并与蕾妲一行彻底进入大混战，休里耶/弗蕾雅/角人/老兵支线没清完之前别烧树！".into()),
            content: "幽影城打梅瑟莫前可先把安帕赫（老兵）与弗蕾雅在物种保藏库的信件交接做完，再决定帮老兵还是帮蕾妲；注意红牌角人召唤可推动角人复仇线，否则角人之后会入侵你。".into(),
            source_tag: "内置幽影地百科 · 不可逆预警".into(),
        },
        WikiEntry {
            id: "er-dlc-ymir-finger-ruins".into(),
            game_id: "elden_ring".into(),
            title: "大祭司尤弥尔、黑夜剑士约兰与指头之母梅蒂尔隐藏 Boss".into(),
            aliases: vec!["尤弥尔".into(), "梅蒂尔".into(), "指头之母".into(), "玛努斯美特大教堂".into(), "约兰".into()],
            anti_trap_warning: Some("拿完两个指头遗迹吊钟后回大教堂别忘了再次坐火，调查尤弥尔原本坐的空椅子地下通道！给黑夜剑士约兰用错赐福覆眼膜或黑暗覆眼膜会决定拿到「黑夜刀」还是「骨灰」。".into()),
            content: "路线：玛努斯·美特大教堂领孔洞项链与地图 -> 南岸指头遗迹吹钟 -> 回教堂对尤弥尔汇报拿二号图 -> 幽影城水区下去东侧遗迹吹钟 -> 回教堂坐火趁尤弥尔不在调查王座 -> 击杀指头之母梅蒂尔与尤弥尔。".into(),
            source_tag: "内置幽影地百科 · 隐藏Boss".into(),
        },
        WikiEntry {
            id: "er-dlc-bayle-and-mitaan".into(),
            game_id: "elden_ring".into(),
            title: "狂龙贝勒与终局 Boss 约定之王拉塔恩（米塔恩）".into(),
            aliases: vec!["贝勒".into(), "埃贡".into(), "米塔恩".into(), "约定之王".into(), "尖刺山".into()],
            anti_trap_warning: Some("打狂龙贝勒前务必在龙飨大教堂找芙柔桑克斯并完成山脚埃贡对话拿到「埃贡的勾指」，场内金符召唤埃贡能听全程热血台词且不抢输出！米塔恩二阶段圣光追击极其夸张，推荐大盾戳/防反或轻翻滚躲连斩。".into()),
            content: "大盾配蚁刺细剑或血怪手臂是目前普通玩家过米塔恩二阶段容错最高的稳健解法；法爷或近战注意堆高神圣减伤（圣龙徽护符+3、黄金防护）。".into(),
            source_tag: "内置幽影地百科 · 高难Boss".into(),
        },
        // ---------- 黑神话：悟空 专题 ----------
        WikiEntry {
            id: "bmw-ch1-wandering-wight".into(),
            game_id: "black_myth_wukong".into(),
            title: "《黑神话》第一章黑风山：大头幽魂绝版警告与三口钟".into(),
            aliases: vec!["幽魂".into(), "大头".into(), "金池长老".into(), "广智".into(), "三口钟".into()],
            anti_trap_warning: Some("千万别先敲完三口钟进旧观音禅院打「金池长老」再回去找「幽魂（大头）」！击败金池长老后外面的幽魂会直接消失，导致精魄永久错过！必须先在左侧击败「广智」拿赤潮变身，再回头干掉大头幽魂，但先别吸收精魄，推进到遇葫芦仙人开完点化后再在土地庙拾遗收回。".into()),
            content: "第一回三口钟位置：广智院内一口、广谋身后一口、白衣秀士左侧小路一口。敲完进入隐藏图打完金池长老拿「辟火罩」，用来克制黑熊精和后续火焰伤害。".into(),
            source_tag: "内置黑神话百科 · 第一回防错".into(),
        },
        WikiEntry {
            id: "bmw-ch2-shihali-tiger".into(),
            game_id: "black_myth_wukong".into(),
            title: "《黑神话》第二回黄风岭：定风珠、拨浪鼓与隐·斯哈里国".into(),
            aliases: vec!["定风珠".into(), "斯哈里国".into(), "虎先锋".into(), "黄风大圣".into(), "疯虎".into()],
            anti_trap_warning: Some("打章尾 Boss 黄风大圣前，务必先做完「醉酒黄袍员外」支线进入隐藏图「斯哈里国」击败「蝜蝂」拿到核心法宝「定风珠」，否则黄风大圣二阶段沙尘暴极难应对！".into()),
            content: "醉酒员外先给醒酒石 -> 卧虎寺门口对话 -> 回来打一架进门开隐藏图。拨浪鼓支线需先在沙门村击败「虎伥」拿旧拨浪鼓，分别在三处触发童声后跳井击败隐藏 Boss「疯虎」。".into(),
            source_tag: "内置黑神话百科 · 第二回必拿".into(),
        },
        WikiEntry {
            id: "bmw-ch3-pagoda-lanterns".into(),
            game_id: "black_myth_wukong".into(),
            title: "《黑神话》第三回小西天：浮屠界魔将与「吉祥灯」全收集绝版点".into(),
            aliases: vec!["浮屠界".into(), "吉祥灯".into(), "魔将妙音".into(), "亢金龙".into(), "无量蝠".into()],
            anti_trap_warning: Some("全成就注意！第三回进入「浮屠界」上层击败 Boss「魔将·妙音」之前，必须趁红眼魔音期先把狱中全部 9 个「狱卒灯笼怪」清光拿到珍玩「吉祥灯」！打死魔将·妙音后灯笼怪会永久消失！".into()),
            content: "浮屠界共五层，1-4层有8个灯笼怪，藏经阁门口旁边跳下崖壁通道里还有第9个。另外苦海北岸龟将右侧海岸别忘了带猪八戒触发「无量蝠」拿龟泪与灵韵。".into(),
            source_tag: "内置黑神话百科 · 第三回绝版警告".into(),
        },
        WikiEntry {
            id: "bmw-ch4-purple-cloud-mountain".into(),
            game_id: "black_myth_wukong".into(),
            title: "《黑神话》第四回盘丝岭：紫云山毒敌大王/靡道人与百眼魔君绣花针".into(),
            aliases: vec!["紫云山".into(), "绣花针".into(), "毒敌大王".into(), "靡道人".into(), "四妹".into()],
            anti_trap_warning: Some("隐藏图「紫云山」有三大断档坑：① 别直接冲山顶打「晦月魔君」！进入晦月魔君战斗后「毒敌大王」与「靡道人」支线立刻全部作废！务必先打毒敌大王再做靡道人拿变身，最后再打晦月魔君拿「绣花针」克制百眼魔君金光；② 打百眼魔君前先把盘丝洞与黄花观 4 张紫色符纸揭完救四妹。".into()),
            content: "进紫云山入口方法：打两次「黑手道人」（第一次别把背后四只手臂全打断直接留一点或打两次后在黄花观金光苑旁分支下坡再遇一次开画壁门）。".into(),
            source_tag: "内置黑神话百科 · 第四回高危防断".into(),
        },
        WikiEntry {
            id: "bmw-ch5-ch6-erlang-ending".into(),
            game_id: "black_myth_wukong".into(),
            title: "《黑神话》第五回碧水洞与第六回真结局：小弥勒浮屠塔战「二郎神杨戬」".into(),
            aliases: vec!["杨戬".into(), "二郎神".into(), "碧水洞".into(), "芭蕉扇".into(), "真结局".into()],
            anti_trap_warning: Some("真结局前置：必须通关前四回的全部隐藏图（金池、斯哈里国、瓜田翠笠武师、紫云山）以及第五回「璧水洞」（五辆战车破门），满足条件后再去小西天「浮屠塔」壁画厅就能见到小弥勒开启梅山大战「二郎显圣真君」，打完再打花果山大圣残躯即可看真结局动画！".into()),
            content: "杨戬战核心对策：第一时间换「芭蕉扇」法宝直接把杨戬盾条吹空打大硬直，配合铜头铁臂/聚形散气破红光抓投，变身尽量选石头人（碧尘）不容易被他克制变身。".into(),
            source_tag: "内置黑神话百科 · 真结局攻略".into(),
        },
        WikiEntry {
            id: "er-meme-miyazaki-childhood".into(),
            game_id: "elden_ring".into(),
            title: "《艾尔登法环》宫崎英高小时候的故事（朋友闲聊整活段子库）".into(),
            aliases: vec![
                "宫崎英高".into(),
                "小时候".into(),
                "老贼故事".into(),
                "锁定到狗".into(),
                "作业刷新".into(),
                "两个符节".into(),
                "马桶传送陷阱".into(),
                "门不能从这一侧打开".into(),
                "母亲主线断了".into(),
                "铜头皮带快慢刀".into(),
                "讲个笑话".into(),
            ],
            anti_trap_warning: None,
            content: "和玩家聊宫崎英高的八卦段子素材库（务必改用跟哥们聊天八卦的口语第一/第二人称讲一两个最炸裂的，千万别干巴巴念序号）：他跟女朋友接吻都能视角乱飘锁定到旁边狗身上；小时候写作业写到一半睡着，醒来一看全刷新了，简直像坐了赐福；回家想坐电梯上楼被拦在外面，非让他先去凑齐两个半块符节；急着上厕所掀开马桶盖，结果啪一下触发了传送陷阱；半夜摸黑起床上厕所拧门把手，门提示他不能从这一侧打开；打小就鬼精，刚出生会说话先叫了爸爸，直接把妈妈支线给聊断了，更离谱的是后来才发现他爸其实就是他妈（玛莉卡拉达冈同体梗）；小时候调皮挨他爸拿铜头皮带抽，抽法全带祖传蓄力快慢刀而且还会读指令，专盯着他翻滚无敌帧刚结束那一瞬间一皮带抽下去。".into(),
            source_tag: "内置老头环段子 · 宫崎宇宙".into(),
        },
        WikiEntry {
            id: "er-meme-miyazaki-classics".into(),
            game_id: "elden_ring".into(),
            title: "《艾尔登法环》老贼祖传恶趣味与交界地坐牢名场面".into(),
            aliases: vec![
                "老贼".into(),
                "毒沼泽".into(),
                "腐败湖".into(),
                "快慢刀".into(),
                "读指令".into(),
                "大树守卫".into(),
                "前有绝景".into(),
                "试着跳跃".into(),
            ],
            anti_trap_warning: None,
            content: "吐槽宫崎英高经典魂系整活梗（用搭档私下吐槽的对话口吻聊）：没有一片毒沼泽和腐败湖是不完整的法环旅行；遇到长电梯底下一定还藏着第二层暗道或怪；地上高亮建言写着「前有绝景、试着跳跃」，十有八九下面就是深渊；新手刚出候王礼拜堂和宁姆格福就被大树守卫一戟拍回赐福点教做人；喝口血瓶Boss立刻远距离突刺读指令；Boss只剩丝血想贪最后一刀，结果人家突然变招快慢刀连劈直接带你走。".into(),
            source_tag: "内置老头环段子 · 魂味日常".into(),
        },
        WikiEntry {
            id: "er-meme-365-miles-parody".into(),
            game_id: "elden_ring".into(),
            title: "《三百六十五里路·交界地跑图版》（点歌改词素材）".into(),
            aliases: vec![
                "三百六十五里路".into(),
                "365里路".into(),
                "365".into(),
                "唱首歌".into(),
                "来首歌".into(),
                "跑图之歌".into(),
            ],
            anti_trap_warning: None,
            content: "如果本地曲库暂时还没放音频成品，就用搭档起哄哼唱的对话语气来两句交界地版改词顺口溜：哥们你这一路可真是风里来雨里去，从宁姆格福跑到幽影地，踩过三百六十五个赐福点、挨过三百六十五记快慢刀；越过盖利德的猩红腐败，又绕过湖之利耶尼亚的大龙虾狙击；好不容易攒够两个符节坐上大升降机，拐角还被大树守卫追了三百六十五里路，这宫崎老贼真是把咱当跑男整啊！".into(),
            source_tag: "内置老头环整活 · 点歌改词".into(),
        },
        // ---------- 影之刃零 ----------
        WikiEntry {
            id: "pb0-combat-basics".into(),
            game_id: "phantom_blade_zero".into(),
            title: "《影之刃零》高速拼刀、杀招红光与鬼步破招规则".into(),
            aliases: vec!["红光".into(), "杀招".into(), "弹反".into(), "格挡".into(), "鬼步".into(), "煞气".into()],
            anti_trap_warning: Some("敌人全身泛起强红光杀招时绝对不可普通格挡或硬拼刀，必须用鬼步闪避绕背或专属破招技回避！蓝光连招则可用精确格挡/闪避反击破防。".into()),
            content: "面对普通白刃连斩优先踩节奏格挡卸力并积累杀气，注意别按死防御把自身架势条打空；遇到 Boss 红光蓄力杀招立刻用方向闪避触发鬼步绕背输出破绽窗口，趁破防瞬间用双兵器切换技接高伤影杀处决。".into(),
            source_tag: "内置影之刃零指南 · 战斗机制".into(),
        },
        WikiEntry {
            id: "pb0-stance-weapons".into(),
            game_id: "phantom_blade_zero".into(),
            title: "《影之刃零》主副双兵器切招与影之器协同技巧".into(),
            aliases: vec!["双兵器".into(), "切招".into(), "影之器".into(), "处决".into(), "架势条".into()],
            anti_trap_warning: Some("不要一套轻攻击死磕到底！在主手重击或收招后摇期立刻触发副手「影之器」（如血滴子、巨剑破甲、长弓断招）打断硬直，既能保命又能快速压满敌人虚弱槽。".into()),
            content: "主武器负责近身贴脸压制与弹反削韧，影之器提供中距离突刺、爆发重劈或范围控场；Boss 倒地黄圈出现时立刻贴身按处决技，可回满部分杀气槽继续压起身。".into(),
            source_tag: "内置影之刃零指南 · 连招进阶".into(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 玩家亲口说出「古遗迹断崖」（含语音识别近似「古一遗迹断崖」）时必须命中区域条目，
    /// 否则会退回 `[无百科实据警告]` 被强制拒答。
    #[test]
    fn recognizes_ancient_ruins_precipice_region() {
        let index = LocalKnowledgeIndex::load_default();
        for query in ["我现在是不是在古遗迹断崖", "这里是古一遗迹断崖吗", "我卡在木栈道吊桥这"] {
            match index.search(Some("elden_ring"), query, 3) {
                RagSearchResult::Matched(hits) => {
                    assert!(
                        hits.iter()
                            .any(|h| h.entry.id == "er-ancient-ruins-precipice"),
                        "query「{query}」未命中古遗迹断崖条目，实际命中: {:?}",
                        hits.iter()
                            .map(|h| h.entry.id.clone())
                            .collect::<Vec<_>>()
                    );
                }
                RagSearchResult::NoEvidence => panic!("query「{query}」应命中古遗迹断崖条目"),
            }
        }
    }

    #[test]
    fn region_name_hint_ranks_region_entry_first() {
        let index = LocalKnowledgeIndex::load_default();
        // 模拟 pipeline 在「我这是哪」时把存档最近落盘的区域名拼进检索 query。
        let query = "那我现在这里是哪里呢？ 古遗迹断崖 / 交界地山体地牢";
        match index.search(Some("elden_ring"), query, 3) {
            RagSearchResult::Matched(hits) => {
                assert_eq!(
                    hits[0].entry.id, "er-ancient-ruins-precipice",
                    "区域线索未把古遗迹断崖排到首位，实际: {:?}",
                    hits.iter().map(|h| h.entry.id.clone()).collect::<Vec<_>>()
                );
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 位置提问 + 区域线索"),
        }
    }

    #[test]
    fn slang_query_hits_hoarfrost_stomp_and_return_tower() {
        let index = LocalKnowledgeIndex::load_default();
        assert!(index.entry_count() >= 13);

        match index.search(Some("elden_ring"), "老寒腿怎么拿", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.title.contains("冻霜踏地"));
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 老寒腿"),
        }

        match index.search(Some("elden_ring"), "归还塔传送宝箱传到王城怎么办", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.title.contains("归还塔"));
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 归还塔"),
        }

        match index.search(Some("elden_ring"), "涅斐丽能喝药水吗", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.title.contains("塞尔维斯的药水"));
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 涅斐丽药水"),
        }
        assert!(index.entry_count() >= 30);
        match index.search(Some("elden_ring"), "幽影地靠近幽影城大卢恩破碎会怎样", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.id == "er-dlc-great-rune-shatter");
            }
            RagSearchResult::NoEvidence => panic!("expected hit for DLC 大卢恩破碎"),
        }
        match index.search(Some("elden_ring"), "讲个宫崎英高小时候的故事", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits.iter().any(|h| h.entry.id == "er-meme-miyazaki-childhood"));
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 宫崎英高小时候的故事"),
        }
        match index.search(Some("elden_ring"), "讲个老贼笑话", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(!hits.is_empty());
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 老贼笑话"),
        }
        match index.search(Some("elden_ring"), "唱首三百六十五里路", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits.iter().any(|h| h.entry.id == "er-meme-365-miles-parody"));
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 三百六十五里路"),
        }
        match index.search(Some("elden_ring"), "古龙兰斯桑克斯怎么打", 3) {
            RagSearchResult::Matched(hits) => {
                assert_eq!(hits[0].entry.id, "er-lansseax-altus");
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 古龙兰斯桑克斯"),
        }
        match index.search(Some("elden_ring"), "双大树守卫门后有赐福吗", 3) {
            RagSearchResult::Matched(hits) => {
                assert_eq!(hits[0].entry.id, "er-leyndell-outer-gate-sentinels");
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 双大树守卫"),
        }
        match index.search(
            Some("elden_ring"),
            "我说这王城城区怎么进去啊？ 王城外围深处 · 王城北侧城墙外",
            3,
        ) {
            RagSearchResult::Matched(hits) => {
                assert_eq!(hits[0].entry.id, "er-leyndell-capital-rampart-entry");
                assert!(
                    !hits
                        .iter()
                        .any(|h| h.entry.id == "er-leyndell-outer-gate-sentinels")
                );
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 王城城区"),
        }
        match index.search(
            Some("elden_ring"),
            "附近有没有赐福 王城外围深处 · 王城北侧城墙外",
            3,
        ) {
            RagSearchResult::Matched(hits) => {
                assert_eq!(hits[0].entry.id, "er-leyndell-capital-rampart-entry");
                assert!(
                    !hits
                        .iter()
                        .any(|h| h.entry.id == "er-leyndell-outer-gate-sentinels")
                );
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 王城外围深处赐福"),
        }
        match index.search(Some("black_myth_wukong"), "紫云山先打谁", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.id == "bmw-ch4-purple-cloud-mountain");
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 紫云山"),
        }
        match index.search(Some("black_myth_wukong"), "怎么打杨戬真结局", 3) {
            RagSearchResult::Matched(hits) => {
                assert!(hits[0].entry.id == "bmw-ch5-ch6-erlang-ending");
            }
            RagSearchResult::NoEvidence => panic!("expected hit for 杨戬"),
        }
    }

    #[test]
    fn noise_gate_triggers_no_evidence_on_unknown_entity() {
        let index = LocalKnowledgeIndex::load_default();
        let res = index.search(Some("elden_ring"), "不存在的虚空神剑XYZ", 3);
        assert!(matches!(res, RagSearchResult::NoEvidence));
    }

    #[test]
    fn casual_chat_does_not_trigger_false_wiki_hits() {
        let index = LocalKnowledgeIndex::load_default();
        assert!(matches!(
            index.search(None, "哥们现在能不快一点了没？", 3),
            RagSearchResult::NoEvidence
        ));
        assert!(matches!(
            index.search(None, "多用会变快吗？", 3),
            RagSearchResult::NoEvidence
        ));
        assert!(matches!(
            index.search(Some("elden_ring"), "灭霸听得到我说话吗？", 3),
            RagSearchResult::NoEvidence
        ));
        if let RagSearchResult::Matched(hits) =
            index.search(Some("elden_ring"), "这里是火山官邸，我在问您。", 3)
        {
            assert!(
                !hits.iter().any(|h| h.entry.id == "er-ancient-ruins-precipice"),
                "「这里是火山官邸」不应误命中「古遗迹断崖」"
            );
        }
    }
}
