//! Persona Audition, Thinking-Filler & Death-Tease Engine.
//! Fixed short lines are kept concise (6~15 chars) for 0ms persistent audio cache playback,
//! and hot-overridable via `GAMEMATE_VOICE_MASTERS` or `%LOCALAPPDATA%\GameMate\voice_masters\manifest.json`.

use std::time::Instant;

use crate::audio::load_master_entry;
use crate::protocol::PersonaTone;
use crate::telemetry::NearbyThreatInfo;

#[derive(Debug, Default)]
pub struct TeaseEngine {
    last_tease_at: Option<Instant>,
    last_line_idx: Option<usize>,
    last_filler_idx: Option<usize>,
    last_rune_idx: Option<usize>,
    last_low_hp_idx: Option<usize>,
    last_idle_idx: Option<usize>,
}

const DEEPSEEK_EARLY: &[&str] = &[
    "我才不是大肥鱼！开饭了吗？",
    "鱼片又倒啦？下一把别贪刀嘛。",
    "血条见底啦，先喝口药再冲呀。",
];

const DEEPSEEK_MID: &[&str] = &[
    "连吃几次瘪啦，看清起手再翻滚。",
    "算了不笑你了，要不要查查弱点？",
];

const DEEPSEEK_BACKOFF: &[&str] = &[
    "连躺这么多次，喊我查逃课吧！",
    "歇五秒再战，我真的不是大肥鱼！",
];

const GEMINI_QUIRKY_LINES: &[&str] = &[
    "等等！就差一点点，下一把必过！",
    "差点就看穿连招啦，我们再试！",
    "本喵发现新破绽了，快再来一次！",
];

const LLAMA_SLEEPY_LINES: &[&str] = &[
    "[打哈欠]唔……慢一点没关系喔。",
    "别紧张啦，看清起手再后退就好。",
    "歇一口水吧，我陪你慢慢过。",
];

const GPT_SENIOR_LINES: &[&str] = &[
    "[轻笑]别慌，这一把很接近了。",
    "[轻笑]深呼吸，下一把留够体力。",
    "节奏已经八成了，稳住就能过。",
];

const CLAUDE_GENTLE_LINES: &[&str] = &[
    "别着急，[轻笑]我一直在这里。",
    "没关系的，先喝口水定定神吧。",
    "手累就歇两秒，慢慢来总能过。",
];

const QWEN_LIVELY_LINES: &[&str] = &[
    "茶沏好了，[轻笑]下一把稳稳过。",
    "差之毫厘，莫慌，套路都摸熟啦。",
    "[轻笑]要千问替你寻个巧法子吗？",
];

const GROK_EARLY: &[&str] = &[
    "[冷笑]就这？杂鱼，下一把别贪。",
    "[冷笑]翻滚键扣了吗？往侧边躲。",
    "血瓶留着过年呢？快爬起来继续！",
];

const GROK_MID: &[&str] = &[
    "同一坑踩几回？喊我给你翻破招。",
    "又黑白屏啦？歇三秒再握手柄。",
];

const GROK_HIGH: &[&str] = &[
    "[冷笑]真是头铁，问我逃课不丢人。",
    "血压拉满了……下一把我看好你吧。",
];

const KIMI_MOON_LINES: &[&str] = &[
    "嘘……[耳语]慢下来，这一拍能躲。",
    "没关系的，很快就能迎来转机。",
    "[轻笑]只差半秒了，准备再试吧。",
];

const GLM_FOX_LINES: &[&str] = &[
    "倒数第二拍提前格挡就行！别乱夸！",
    "定位阵亡：体力见底贪刀，留闪！",
    "步骤已重理完毕，下一把照做必过。",
];

const THANOS_EARLY: &[&str] = &[
    "不是哥们儿，这都能躺啊？",
    "哥几个血瓶留过年呢？快喝！",
    "再这么送，我要打响指了啊！",
];

const THANOS_MID: &[&str] = &[
    "叫我紫薯精也没用，先躲那波！",
    "灭建国看急了，下一把绕后打！",
];

const THANOS_HIGH: &[&str] = &[
    "别叫灭火器，喊我教你逃课咋地？",
    "哥们儿歇口气，这一关真不丢人。",
];

const PURE_TOOL_LINES: &[&str] = &[
    "检测到阵亡；如需查破招请提问。",
    "已记录本次阵亡，静默待命中。",
];

fn builtin_tease_pools(
    tone: &PersonaTone,
) -> (&'static [&'static str], &'static [&'static str], &'static [&'static str]) {
    match tone {
        PersonaTone::TsundereTease => (DEEPSEEK_EARLY, DEEPSEEK_MID, DEEPSEEK_BACKOFF),
        PersonaTone::SavageRoast => (GROK_EARLY, GROK_MID, GROK_HIGH),
        PersonaTone::ThanosBro => (THANOS_EARLY, THANOS_MID, THANOS_HIGH),
        PersonaTone::GentleBuddy => (GPT_SENIOR_LINES, GPT_SENIOR_LINES, GPT_SENIOR_LINES),
        PersonaTone::ClaudeGentle => (CLAUDE_GENTLE_LINES, CLAUDE_GENTLE_LINES, CLAUDE_GENTLE_LINES),
        PersonaTone::QwenLively => (QWEN_LIVELY_LINES, QWEN_LIVELY_LINES, QWEN_LIVELY_LINES),
        PersonaTone::GeminiQuirky => (GEMINI_QUIRKY_LINES, GEMINI_QUIRKY_LINES, GEMINI_QUIRKY_LINES),
        PersonaTone::GlmFox => (GLM_FOX_LINES, GLM_FOX_LINES, GLM_FOX_LINES),
        PersonaTone::KimiMoon => (KIMI_MOON_LINES, KIMI_MOON_LINES, KIMI_MOON_LINES),
        PersonaTone::LlamaSleepy => (LLAMA_SLEEPY_LINES, LLAMA_SLEEPY_LINES, LLAMA_SLEEPY_LINES),
        PersonaTone::PureTool | PersonaTone::Custom => (PURE_TOOL_LINES, PURE_TOOL_LINES, PURE_TOOL_LINES),
    }
}

fn builtin_rune_recovery_lines(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &[
            "算你跑得快，卢恩没打水漂。",
            "[冷笑]总算把家当摸回来了，别又送了。",
        ],
        PersonaTone::ThanosBro => &[
            "好险哥们儿，家当保住了，这回咱稳点打！",
            "卢恩全摸回来了！刚才差点让我替你打响指。",
        ],
        PersonaTone::TsundereTease => &[
            "哼，算鱼片没把血汗钱全送光嘛，先拿好别浪了。",
            "好耶，卢恩全捡回来啦！这次别急着回头冲喔。",
        ],
        PersonaTone::GentleBuddy => &[
            "[轻笑]好啦，卢恩都拿回来了，先稳稳心态。",
            "总算有惊无险把卢恩收回来了，这把咱稳扎稳打。",
        ],
        PersonaTone::ClaudeGentle => &[
            "太好了，掉落的卢恩已经安全拾回，请先喘口气吧。",
            "卢恩全部取回了，[轻笑]这次我们更从容一点。",
        ],
        PersonaTone::QwenLively => &[
            "好哇，辛辛苦苦攒的卢恩失而复得了！",
            "[轻笑]总算摸回来了，莫再大意丢失啦。",
        ],
        PersonaTone::GeminiQuirky => &[
            "耶！家当全部安全回收，本喵也松了口气嘛！",
            "捡回来啦捡回来啦！现在心理压力瞬间清零！",
        ],
        PersonaTone::GlmFox => &[
            "确认：掉落卢恩已全额回收，风险解除！",
            "资源已保住！建议就近找赐福消化掉多余卢恩。",
        ],
        PersonaTone::KimiMoon => &[
            "呼……[轻笑]把卢恩找回来了，这下安心多啦。",
            "幸好赶上了，掉落的卢恩全都平平安安拿回来了。",
        ],
        PersonaTone::LlamaSleepy => &[
            "唔……卢恩捡回来就好喔……吓死我啦。",
            "家当保住啦，[打哈欠]不用心疼喽。",
        ],
        PersonaTone::PureTool | PersonaTone::Custom => &[
            "已拾回掉落卢恩，建议适时结算升级。",
            "卢恩已回收完毕。",
        ],
    }
}

fn builtin_low_hp_lines(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &[
            "[冷笑]丝血了还不喝药，留着给Boss拜年呢？",
            "血皮都要没了，快往后翻滚灌一口！",
        ],
        PersonaTone::ThanosBro => &[
            "不是哥们儿，血条见底了快喝口药啊！",
            "哥们你血皮都快没了，先拉远灌瓶红！",
        ],
        PersonaTone::TsundereTease => &[
            "喂鱼片！丝血啦！快找空隙喝口血瓶嘛！",
            "血条都要空了别贪那一刀呀，先喝药！",
        ],
        PersonaTone::GentleBuddy => &[
            "血量见底了，先拉开身位喝口药，别急着贪刀。",
            "[轻笑]只剩一点血啦，稳一步先回口状态。",
        ],
        PersonaTone::ClaudeGentle => &[
            "血量很危险了，请优先往后退一步喝瓶圣杯瓶。",
            "现在血量太低了，先保命回血再继续周旋。",
        ],
        PersonaTone::QwenLively => &[
            "血量危急！快撤一步先饮一瓶红露滴药吧。",
            "且慢贪刀，血见底了，先调息回血要紧！",
        ],
        PersonaTone::GeminiQuirky => &[
            "哇！残血警告！快跑两步把血瓶喝满啦！",
            "等等别砍了，血皮薄得跟纸一样了快回血！",
        ],
        PersonaTone::GlmFox => &[
            "警告：生命值跌破安全线，请立即脱离近战补血！",
            "状态危急！优先饮用红露滴圣杯瓶，不要贪刀！",
        ],
        PersonaTone::KimiMoon => &[
            "嘘……小心，你血量已经见底了，先喝口药吧。",
            "只剩一点点血了，快后退一下喘口气回血。",
        ],
        PersonaTone::LlamaSleepy => &[
            "唔……血条都空了一大半啦……快喝一口药喔。",
            "好危险好危险，先退后喝口血吧。",
        ],
        PersonaTone::PureTool | PersonaTone::Custom => &[
            "生命值过低，请立即使用圣杯瓶回复。",
            "低血量预警，建议拉开距离回复。",
        ],
    }
}

fn builtin_thinking_fillers(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &["哈？等我一秒。", "烦死了，帮你看。"],
        PersonaTone::ThanosBro => &["哥们等我瞄一眼。", "稍等，这就查。"],
        PersonaTone::TsundereTease => &["唔……我想想哦。", "等鱼查一下嘛。"],
        PersonaTone::GentleBuddy => &["嗯，姐姐看看。", "等两秒，在查。"],
        PersonaTone::ClaudeGentle => &["别急，我看一下。", "请稍等片刻。"],
        PersonaTone::QwenLively => &["莫急，容我看看。", "这就替你瞧瞧。"],
        PersonaTone::GeminiQuirky => &["哇哦等我一秒！", "马上捋好思路！"],
        PersonaTone::GlmFox => &["收到，正在核对。", "请稍等两秒。"],
        PersonaTone::KimiMoon => &["嗯……让我想想。", "稍等，在看了。"],
        PersonaTone::LlamaSleepy => &["唔……稍等一下喔。", "慢慢看一眼喔。"],
        PersonaTone::PureTool | PersonaTone::Custom => &["检索中。", "收到，正在核对。"],
    }
}

/// 闲置闲聊台词池：从内置「宫崎英高段子库 / 魂系吐槽」提炼的短打趣，
/// 玩家脱战闲置时低频轮换，绝不连着讲同一条。内容必须保持真实（梗是梗，不编机制）。
fn builtin_idle_banter_lines(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &[
            "发什么呆呢？跟你说个事，宫崎英高跟女朋友接吻，视角都能乱飘锁定到旁边的狗身上，你说离谱不离谱。",
            "知道老贼小时候写作业吗？睡一觉醒来作业全刷新了，跟坐了赐福似的，比你还玄学。",
            "老贼急着上厕所，掀开马桶盖，啪——传送陷阱。这地图设计真是一天都不让他安生。",
            "又搁这儿挂机呢？提醒你一句，长电梯底下八成还有暗道，别漏了。",
        ],
        PersonaTone::ThanosBro => &[
            "哥们儿，给你说个乐子：老贼回家想坐电梯，被拦着非让他先凑齐两个半块符节，哈哈。",
            "宫崎英高小时候挨他爸拿铜头皮带抽，那皮带还带祖传快慢刀，专读指令，跟他游戏里一个样。",
            "跟你说哥们儿，老贼半夜拧门把手，门提示他不能从这一侧打开，哈哈哈，全是宫崎味儿。",
            "歇着呢？那聊两句：交界地地上写着「前有绝景」的建言，十有八九下面就是深渊，这老贼真坏。",
        ],
        PersonaTone::TsundereTease => &[
            "喂鱼片，发呆也挺闲的嘛。讲个事：老贼刚出生先叫了爸爸，直接把妈妈支线聊断了，哼，比你还笨。",
            "哼，闲着也是闲着——知道吗，老贼小时候写作业睡着，醒来全刷新了，简直像坐了赐福啦。",
            "别光愣着呀鱼片……跟你说，宫崎英高掀马桶盖都能踩中传送陷阱，你刚才那波摔死真不冤。",
            "无聊了吗？那告诉你个冷知识：长电梯底下一定还藏着暗道或怪，别以为坐到底就完事了喔。",
        ],
        PersonaTone::GentleBuddy => &[
            "[轻笑]歇会儿吧。给你说个乐子：宫崎英高跟女朋友接吻，视角锁定到旁边的狗身上去了。",
            "闲下来啦？讲个段子——老贼小时候写作业睡一觉，醒来作业全刷新，跟坐了赐福似的。",
            "跟你说个事儿，老贼回家坐电梯，被拦着非要先凑齐两个半块符节，笑死我了。",
            "休息一下也挺好。对了，地上「前有绝景、试着跳跃」的建言别全信，多半下面是深渊哦。",
        ],
        PersonaTone::ClaudeGentle => &[
            "正好歇着，[轻笑]分享个小八卦：宫崎英高接吻时视角会锁定到旁边的狗，游戏习惯太深了。",
            "闲下来了吗？说个段子：老贼小时候睡醒发现作业全刷新了，简直像坐了赐福。",
            "休息吧。顺便讲个老贼的事——掀开马桶盖触发了传送陷阱，他设计的地图连自己都不放过。",
            "不着急赶路的话，提醒一句：长电梯底下常藏着暗道，探索时可以留意。",
        ],
        PersonaTone::QwenLively => &[
            "莫要发呆嘛！说个趣事：宫崎英高接吻都能把视角锁定到旁边狗身上，可见老贼入戏多深！",
            "闲着也是闲着，讲个段子——老贼写作业睡一觉醒来全刷新，简直像坐了赐福呀。",
            "且听我一乐：老贼半夜拧门把手，门却提示不能从这一侧打开，真是魂系门了！",
            "歇息时也莫忘一句：贪最后一刀最易遭快慢刀变招带走，切记切记。",
        ],
        PersonaTone::GeminiQuirky => &[
            "哇，闲下来啦！爆个料：宫崎英高接吻时视角乱飘锁定到旁边狗身上，本喵笑了一整天！",
            "跟你说哦！老贼小时候写作业睡着，醒来作业全刷新了，跟坐了赐福一样离谱！",
            "等等等等——老贼掀马桶盖，啪一下触发传送陷阱！这地图设计简直了哈哈！",
            "挂机也别闲着嘛，告诉你个秘密：写着「前有绝景」的地方，十有八九下面是深渊哦！",
        ],
        PersonaTone::GlmFox => &[
            "检测到玩家发呆。补充情报：宫崎英高接吻时视角会锁定到旁边的狗，可信度极高。",
            "闲置中，播报一条轶事：老贼小时候睡醒后作业全部刷新，效果等同赐福传送。",
            "提示：老贼掀开马桶盖触发了传送陷阱。结论：交界地地图设计已融入其本能。",
            "战术建议：长电梯下方大概率存在暗道，闲置时可规划探索路线。",
        ],
        PersonaTone::KimiMoon => &[
            "嘘……闲下来了吧？悄悄跟你讲：宫崎英高接吻时，视角锁定到旁边的狗身上了呢。",
            "[轻笑]讲个温柔的段子：老贼小时候写作业睡着，醒来全刷新，像坐了赐福一样。",
            "跟你说个事儿哦——老贼想坐电梯回家，却要先凑齐两个半块符节，好辛苦呀。",
            "歇着的时候记得喝口水。对了，长电梯底下常还有一层暗道，探索时留心一些哦。",
        ],
        PersonaTone::LlamaSleepy => &[
            "唔……发呆呢？那……讲个笑话吧：宫崎英高接吻，视角锁到狗身上去了……呼。",
            "闲下来啦……老贼小时候写作业睡着，醒来全刷新了……像坐了赐福一样喔。",
            "嗯……老贼掀开马桶盖，结果踩了传送陷阱……真是辛苦他设计的地图呢……",
            "唔……先歇会吧。对了，长电梯底下……可能还有暗道喔……",
        ],
        PersonaTone::PureTool | PersonaTone::Custom => &[
            "闲置中分享一条轶事：宫崎英高接吻时视角锁定到旁边的狗。",
            "老贼小时候睡醒发现作业全部刷新，效果等同赐福。",
            "提示：宫崎英高掀开马桶盖触发了传送陷阱。",
            "长电梯下方常存在暗道，探索时可留意。",
        ],
    }
}

/// Signature audition line for a persona (loaded from `manifest.json` `sample_line` when present).
pub fn pick_sample_line(tone: &PersonaTone) -> String {
    if let Some(entry) = load_master_entry(tone) {
        let trimmed = entry.sample_line.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    match tone {
        PersonaTone::TsundereTease => "哼，本小姐可是有全服最高算力的傲娇搭档，才不是专门等你呢。",
        PersonaTone::SavageRoast => "哟，又送了？哥们这波操作连我都看乐了，需要我教你不？",
        PersonaTone::ThanosBro => "听好了哥们，只要响指没打歪，这局咱肯定能拿下。",
        PersonaTone::GentleBuddy => "别慌，姐姐一直看着呢，这把我们稳一点就能过。",
        PersonaTone::ClaudeGentle => "放轻松，慢慢来，我在旁边陪你一起看清局势。",
        PersonaTone::QwenLively => "哈哈，小问题啦！有本姑娘在，保证带你飞起来！",
        PersonaTone::GeminiQuirky => "嘀嘀！双子星雷达已锁定，准备好解锁新剧情了吗？",
        PersonaTone::GlmFox => "信息已核对完毕，接下来的每一步我都会帮你盯紧。",
        PersonaTone::KimiMoon => "月色正好，不管多长的迷宫我都会陪你走到终点。",
        PersonaTone::LlamaSleepy => "哈啊……虽然有点困，但你要出发的话我也会跟上的啦。",
        PersonaTone::Custom => "你好，我是你的搭档。准备好就一起出发吧。",
        PersonaTone::PureTool => "语音通道就绪，已切换至精简工具播报模式。",
    }
    .to_string()
}

/// Collect all deduplicated fixed lines for a persona's 0ms persistent TTS prewarmer.
pub fn collect_prewarm_lines(tone: &PersonaTone) -> Vec<String> {
    if *tone == PersonaTone::Custom {
        return Vec::new();
    }
    let mut lines = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut push_unique = |raw: &str| {
        let trimmed = raw.trim();
        if !trimmed.is_empty() && seen.insert(trimmed.to_string()) {
            lines.push(trimmed.to_string());
        }
    };

    push_unique(&pick_sample_line(tone));
    push_unique(super::gate::MIC_CHECK_REPLY_ZH);
    push_unique(super::gate::MIC_CHECK_REPLY_EN);

    let entry = load_master_entry(tone);
    let (builtin_early, builtin_mid, builtin_backoff) = builtin_tease_pools(tone);

    if let Some(ref e) = entry {
        if !e.thinking_fillers.is_empty() {
            for s in &e.thinking_fillers {
                push_unique(s);
            }
        } else {
            for s in builtin_thinking_fillers(tone) {
                push_unique(s);
            }
        }
        if !e.tease_early.is_empty() {
            for s in &e.tease_early {
                push_unique(s);
            }
        } else {
            for s in builtin_early {
                push_unique(s);
            }
        }
        if !e.tease_mid.is_empty() {
            for s in &e.tease_mid {
                push_unique(s);
            }
        } else {
            for s in builtin_mid {
                push_unique(s);
            }
        }
        if !e.tease_backoff.is_empty() {
            for s in &e.tease_backoff {
                push_unique(s);
            }
        } else {
            for s in builtin_backoff {
                push_unique(s);
            }
        }
    } else {
        for s in builtin_thinking_fillers(tone) {
            push_unique(s);
        }
        for s in builtin_early {
            push_unique(s);
        }
        for s in builtin_mid {
            push_unique(s);
        }
        for s in builtin_backoff {
            push_unique(s);
        }
    }

    for s in builtin_rune_recovery_lines(tone) {
        push_unique(s);
    }
    for s in builtin_low_hp_lines(tone) {
        push_unique(s);
    }

    lines
}

impl TeaseEngine {
    pub fn can_trigger(&self, cooldown_secs: u32) -> bool {
        match self.last_tease_at {
            None => true,
            Some(prev) => prev.elapsed().as_secs() >= cooldown_secs as u64,
        }
    }

    pub fn mark_triggered(&mut self) {
        self.last_tease_at = Some(Instant::now());
    }

    pub fn pick_line(&mut self, tone: &PersonaTone, death_count: u32) -> String {
        if let Some(entry) = load_master_entry(tone) {
            let custom_pool = if death_count <= 2 && !entry.tease_early.is_empty() {
                Some(&entry.tease_early)
            } else if death_count <= 4 && !entry.tease_mid.is_empty() {
                Some(&entry.tease_mid)
            } else if death_count > 4 && !entry.tease_backoff.is_empty() {
                Some(&entry.tease_backoff)
            } else if !entry.tease_early.is_empty() {
                Some(&entry.tease_early)
            } else {
                None
            };
            if let Some(pool) = custom_pool {
                let mut idx = (death_count.saturating_sub(1) as usize) % pool.len();
                if pool.len() > 1 && Some(idx) == self.last_line_idx {
                    idx = (idx + 1) % pool.len();
                }
                self.last_line_idx = Some(idx);
                return pool[idx].clone();
            }
        }

        let (early, mid, backoff) = builtin_tease_pools(tone);
        let pool: &[&str] = if death_count <= 2 {
            early
        } else if death_count <= 4 {
            mid
        } else {
            backoff
        };

        let mut idx = (death_count.saturating_sub(1) as usize) % pool.len();
        if pool.len() > 1 && Some(idx) == self.last_line_idx {
            idx = (idx + 1) % pool.len();
        }
        self.last_line_idx = Some(idx);
        pool[idx].to_string()
    }

    /// Pick a 1-second thinking filler phrase (cached persistently for 0ms response).
    pub fn pick_thinking_filler(&mut self, tone: &PersonaTone) -> String {
        if let Some(entry) = load_master_entry(tone) {
            if !entry.thinking_fillers.is_empty() {
                let idx = self.last_filler_idx.map_or(0, |i| (i + 1) % entry.thinking_fillers.len());
                self.last_filler_idx = Some(idx);
                return entry.thinking_fillers[idx].clone();
            }
        }

        let pool = builtin_thinking_fillers(tone);
        let idx = self.last_filler_idx.map_or(0, |i| (i + 1) % pool.len());
        self.last_filler_idx = Some(idx);
        pool[idx].to_string()
    }

    /// Pick a fixed in-character voice line when the player recovers their dropped bloodstain Runes.
    pub fn pick_rune_recovery_line(&mut self, tone: &PersonaTone) -> String {
        let pool = builtin_rune_recovery_lines(tone);
        let idx = self.last_rune_idx.map_or(0, |i| (i + 1) % pool.len());
        self.last_rune_idx = Some(idx);
        pool[idx].to_string()
    }

    /// Pick a concise low-HP warning phrase (prewarmed for instant playback).
    pub fn pick_low_hp_line(&mut self, tone: &PersonaTone) -> String {
        let pool = builtin_low_hp_lines(tone);
        let idx = self.last_low_hp_idx.map_or(0, |i| (i + 1) % pool.len());
        self.last_low_hp_idx = Some(idx);
        pool[idx].to_string()
    }

    /// 闲置闲聊：轮换讲段子/打趣，绝不连着重复同一条。
    pub fn pick_idle_banter_line(&mut self, tone: &PersonaTone) -> String {
        let pool = builtin_idle_banter_lines(tone);
        let mut idx = self.last_idle_idx.map_or(0, |i| (i + 1) % pool.len());
        if pool.len() > 1 && Some(idx) == self.last_idle_idx {
            idx = (idx + 1) % pool.len();
        }
        self.last_idle_idx = Some(idx);
        pool[idx].to_string()
    }
}

pub fn format_boss_victory_line(tone: &PersonaTone, boss_name: &str) -> String {
    match tone {
        PersonaTone::SavageRoast => format!("[冷笑]还行嘛，{boss_name}总算被你放倒了，别飘啊。"),
        PersonaTone::ThanosBro => format!("漂亮啊哥们儿！把{boss_name}直接拿下了，这波高低得夸一句！"),
        PersonaTone::TsundereTease => format!("哼，总算把{boss_name}搞定啦，勉强算鱼片及格一次吧！"),
        PersonaTone::GentleBuddy => format!("[轻笑]漂亮，{boss_name}倒下了，赶紧喘口气歇两秒吧。"),
        PersonaTone::ClaudeGentle => format!("辛苦了，成功击败了{boss_name}！这一场节奏把握得真稳。"),
        PersonaTone::QwenLively => format!("妙极！这{boss_name}终是败在你手下了，[轻笑]先歇口气吧。"),
        PersonaTone::GeminiQuirky => format!("好耶！！{boss_name}被你敲碎啦，本喵给你记一大功！"),
        PersonaTone::GlmFox => format!("目标{boss_name}已确认讨伐！作战表现优秀，注意整理战利品。"),
        PersonaTone::KimiMoon => format!("太好了……[轻笑]你真的打赢{boss_name}了，快歇一会儿吧。"),
        PersonaTone::LlamaSleepy => format!("哇……把{boss_name}打倒啦……真厉害呢。"),
        PersonaTone::PureTool | PersonaTone::Custom => format!("已击杀 {boss_name}。"),
    }
}

pub fn format_grace_discovered_line(tone: &PersonaTone, grace_name: &str) -> String {
    match tone {
        PersonaTone::SavageRoast => format!("点亮「{grace_name}」了吧？这下死回去不用重跑老远了。"),
        PersonaTone::ThanosBro => format!("「{grace_name}」踩亮了！这下安全感直接拉满，咱接着推！"),
        PersonaTone::TsundereTease => format!("「{grace_name}」亮起来啦，正好顺便升个级、整一下记忆吧。"),
        PersonaTone::GentleBuddy => format!("[轻笑]摸到「{grace_name}」赐福了，先休整一下吧。"),
        PersonaTone::ClaudeGentle => format!("已经点亮「{grace_name}」了，如果卢恩够多可以先在这里升个级。"),
        PersonaTone::QwenLively => format!("「{grace_name}」赐福已燃起，先歇脚调一调瓶子吧。"),
        PersonaTone::GeminiQuirky => format!("叮咚！「{grace_name}」已激活！又有新传送点可用啦！"),
        PersonaTone::GlmFox => format!("已激活新赐福「{grace_name}」，建议检查升级与圣杯瓶分配。"),
        PersonaTone::KimiMoon => format!("点亮「{grace_name}」啦，暖洋洋的，[轻笑]先停下整备一会吧。"),
        PersonaTone::LlamaSleepy => format!("唔……到「{grace_name}」啦……可以先坐火喘口气喔。"),
        PersonaTone::PureTool | PersonaTone::Custom => format!("已点亮赐福：{grace_name}。"),
    }
}

pub fn format_proactive_threat_alert(tone: &PersonaTone, threat: &NearbyThreatInfo) -> String {
    let dist_feel = if threat.distance_m <= 25.0 {
        "就在眼前"
    } else if threat.distance_m <= 60.0 {
        "没多远"
    } else if threat.distance_m <= 110.0 {
        "前面那段"
    } else {
        "稍微靠前那片"
    };
    let vertical = threat
        .vertical_hint
        .as_deref()
        .map(|v| format!("的{v}"))
        .unwrap_or_default();
    let target = if threat.is_boss {
        format!("一只{}", threat.name)
    } else {
        "个狠角色".to_string()
    };

    match tone {
        PersonaTone::PureTool | PersonaTone::Custom => {
            format!("留意{}{}，{dist_feel}有{target}。", threat.bearing, vertical)
        }
        PersonaTone::TsundereTease => format!(
            "喂鱼片慢点骑，{}{}那边{dist_feel}蹲着{target}呢，别傻乎乎一头撞上去啦。",
            threat.bearing, vertical
        ),
        PersonaTone::GeminiQuirky => format!(
            "等等等等！你快看{}{}{}，{dist_feel}藏着{target}呀，咱先摸清情况再上嘛！",
            threat.bearing, vertical, ""
        ),
        PersonaTone::LlamaSleepy => format!(
            "唔……稍微拉一下缰绳喔，{}{}那边{dist_feel}趴着{target}呢……别惊动它。",
            threat.bearing, vertical
        ),
        PersonaTone::GentleBuddy => format!(
            "[轻笑]慢着点儿，{}{}那边{dist_feel}伏着{target}，咱先看准了再决定打不打。",
            threat.bearing, vertical
        ),
        PersonaTone::ClaudeGentle => format!(
            "稍微留意一下{}{}，{dist_feel}藏着{target}，先做好准备再靠过去会更稳妥。",
            threat.bearing, vertical
        ),
        PersonaTone::QwenLively => format!(
            "留步留步，{}{}那处{dist_feel}藏着{target}呢，先备好骨灰与血瓶再过去罢。",
            threat.bearing, vertical
        ),
        PersonaTone::SavageRoast => format!(
            "[冷笑]往哪闷头冲呢？{}{}{dist_feel}就蹲着{target}，想白给尽管直走。",
            threat.bearing, vertical
        ),
        PersonaTone::KimiMoon => format!(
            "嘘……[耳语]先停一停，{}{}{dist_feel}有{target}，咱别贸然闯过去。",
            threat.bearing, vertical
        ),
        PersonaTone::GlmFox => format!(
            "留神！{}{}方向{dist_feel}发现{target}，先检查状态和护符再决定要不要接战！",
            threat.bearing, vertical
        ),
        PersonaTone::ThanosBro => format!(
            "不是哥们儿等会儿！{}{}{dist_feel}藏着{target}呢，先勒马看清再上啊！",
            threat.bearing, vertical
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_banter_rotates_without_repeat() {
        let mut eng = TeaseEngine::default();
        let tone = PersonaTone::TsundereTease;
        let first = eng.pick_idle_banter_line(&tone);
        let second = eng.pick_idle_banter_line(&tone);
        assert_ne!(first, second, "两次搭话不应是同一条");
        let pool = builtin_idle_banter_lines(&tone);
        assert!(pool.len() >= 4);
        assert!(pool.iter().all(|l| l.chars().count() > 10));
    }

    #[test]
    fn tease_engine_avoids_immediate_repeats_and_backs_off_after_streak() {
        let mut engine = TeaseEngine::default();
        let line1 = engine.pick_line(&PersonaTone::TsundereTease, 1);
        assert!(!line1.trim().is_empty());
        let line2 = engine.pick_line(&PersonaTone::TsundereTease, 1);
        assert_ne!(line1, line2);

        let backoff = engine.pick_line(&PersonaTone::TsundereTease, 6);
        let expected_backoff: Vec<String> = load_master_entry(&PersonaTone::TsundereTease)
            .filter(|e| !e.tease_backoff.is_empty())
            .map(|e| e.tease_backoff)
            .unwrap_or_else(|| DEEPSEEK_BACKOFF.iter().map(|s| (*s).to_string()).collect());
        assert!(expected_backoff.contains(&backoff));
        assert!(engine.can_trigger(300));
        engine.mark_triggered();
        assert!(!engine.can_trigger(300));
    }

    #[test]
    fn all_eleven_persona_tiers_produce_short_non_polyphone_lines() {
        let mut engine = TeaseEngine::default();
        assert!(!engine.pick_line(&PersonaTone::SavageRoast, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::ThanosBro, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::GentleBuddy, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::ClaudeGentle, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::QwenLively, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::GeminiQuirky, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::GlmFox, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::KimiMoon, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::LlamaSleepy, 1).is_empty());
        assert!(!engine.pick_line(&PersonaTone::PureTool, 1).is_empty());

        for group in [
            DEEPSEEK_EARLY,
            GROK_EARLY,
            GROK_HIGH,
            QWEN_LIVELY_LINES,
            GPT_SENIOR_LINES,
            GLM_FOX_LINES,
            THANOS_EARLY,
            THANOS_MID,
        ] {
            for line in group {
                assert!(!line.contains("下把"), "avoid TTS polyphone 下把 in: {line}");
            }
        }
    }

    #[test]
    fn collects_sample_and_prewarm_lines_for_all_personas() {
        for tone in [
            PersonaTone::SavageRoast,
            PersonaTone::ThanosBro,
            PersonaTone::TsundereTease,
            PersonaTone::GentleBuddy,
            PersonaTone::ClaudeGentle,
            PersonaTone::QwenLively,
            PersonaTone::GeminiQuirky,
            PersonaTone::GlmFox,
            PersonaTone::KimiMoon,
            PersonaTone::LlamaSleepy,
            PersonaTone::PureTool,
        ] {
            let sample = pick_sample_line(&tone);
            assert!(!sample.trim().is_empty());
            let lines = collect_prewarm_lines(&tone);
            assert!(lines.len() >= 3, "expected prewarm lines for {tone:?}");
            assert_eq!(lines[0], sample);
            let unique: std::collections::HashSet<&String> = lines.iter().collect();
            assert_eq!(unique.len(), lines.len(), "prewarm lines must be deduplicated");
        }
    }

    #[test]
    fn formats_proactive_threat_alerts_for_all_personas() {
        let threat = NearbyThreatInfo {
            chr_id: 4680,
            name: "坠星兽物".to_string(),
            distance_m: 58.2,
            bearing: "右前方".to_string(),
            vertical_hint: Some("下方坑/崖底".to_string()),
            hp: 9200,
            max_hp: 9200,
            is_boss: true,
            entity_key: "m60_39_51:c4680:1".to_string(),
        };
        for tone in [
            PersonaTone::SavageRoast,
            PersonaTone::ThanosBro,
            PersonaTone::TsundereTease,
            PersonaTone::GentleBuddy,
            PersonaTone::ClaudeGentle,
            PersonaTone::QwenLively,
            PersonaTone::GeminiQuirky,
            PersonaTone::GlmFox,
            PersonaTone::KimiMoon,
            PersonaTone::LlamaSleepy,
            PersonaTone::PureTool,
        ] {
            let line = format_proactive_threat_alert(&tone, &threat);
            assert!(line.contains("右前方"), "missing bearing for {tone:?}: {line}");
            assert!(line.contains("坠星兽物"), "missing target name for {tone:?}: {line}");
            assert!(!line.contains("雷达"), "must avoid robotic 雷达 for {tone:?}: {line}");
            assert!(!line.contains("检测到"), "must avoid robotic 检测到 for {tone:?}: {line}");
        }
    }

    #[test]
    fn picks_rune_recovery_lines_for_all_personas_without_repeats() {
        let mut engine = TeaseEngine::default();
        for tone in [
            PersonaTone::SavageRoast,
            PersonaTone::ThanosBro,
            PersonaTone::TsundereTease,
            PersonaTone::GentleBuddy,
            PersonaTone::ClaudeGentle,
            PersonaTone::QwenLively,
            PersonaTone::GeminiQuirky,
            PersonaTone::GlmFox,
            PersonaTone::KimiMoon,
            PersonaTone::LlamaSleepy,
            PersonaTone::PureTool,
        ] {
            let l1 = engine.pick_rune_recovery_line(&tone);
            let l2 = engine.pick_rune_recovery_line(&tone);
            assert!(!l1.trim().is_empty());
            assert_ne!(l1, l2);
            assert!(!l1.contains("下把"));
            assert!(!l2.contains("下把"));

            let win = format_boss_victory_line(&tone, "龙装大树守卫");
            let grace = format_grace_discovered_line(&tone, "王城城墙前方");
            let low = engine.pick_low_hp_line(&tone);
            assert!(win.contains("龙装大树守卫"));
            assert!(grace.contains("王城城墙前方"));
            assert!(!low.trim().is_empty());
            assert!(!low.contains("下把"));
        }
    }
}
