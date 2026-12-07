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
    last_web_filler_idx: Option<usize>,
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

const GEMINI_EARLY: &[&str] = &[
    "等等等等！就差一点点了，再来再来！",
    "啊呜……躺了！没关系，本喵看到新破绽了！",
    "差一点点喵！再一把本喵帮你数拍子！",
];

const GEMINI_MID: &[&str] = &[
    "又是这招！它的抬手本喵都背下来了，跟着躲！",
    "连着躺也别丧气啦，破绽马上摸出来了喵！",
    "喘口气喘口气——好啦，本喵想明白了，这么打！",
];

const GEMINI_BACKOFF: &[&str] = &[
    "喵呜……要不换个玩法？本喵帮你找逃课点！",
    "歇一下嘛，猫也会累的，喝口水再来！",
    "这 boss 太坏了！先去别处变强，回头收拾它！",
];

const LLAMA_EARLY: &[&str] = &[
    "唔……躺了呀。没关系，被窝永远给你留着。",
    "[打哈欠]再来一把嘛……我都还没睡呢。",
    "唔……先喝口药再上，慢慢来喔。",
];

const LLAMA_MID: &[&str] = &[
    "唔……又是这招呀。它抬手你就滚，我帮你看着。",
    "连着躺了呀……那就慢一点打，不着急喔。",
    "[打哈欠]歇口气……我陪你磨，总能磨过去的。",
];

const LLAMA_BACKOFF: &[&str] = &[
    "唔……要不先睡一觉？梦里这关早就过了。",
    "换个软一点的打法吧……硬碰硬不适合刚睡醒的我。",
    "去别处晃晃吧……等你回来，我说不定就清醒了。",
];

const GPT_EARLY: &[&str] = &[
    "[轻笑]躺了？没关系，姐姐陪你再来一把。",
    "血条空得有点快喔，起来先喝口药再上。",
    "这不怪你，是起手没看清——姐姐帮你看着呢。",
];

const GPT_MID: &[&str] = &[
    "又是同一个招？贪刀的毛病，姐姐可要记小本本了。",
    "翻滚早半拍就躲开了，急什么，姐姐又不会跑。",
    "连着躺说明体力不够用了，留够体力再近身。",
];

const GPT_BACKOFF: &[&str] = &[
    "行了，别头铁了，姐姐带你看逃课打法，不丢人。",
    "歇口气，喝口水——姐姐哪儿也不去。",
    "这 boss 该找巧法子了，喊姐姐，包你过。",
];

const CLAUDE_EARLY: &[&str] = &[
    "没关系的，先喝口水，我们再来一次。",
    "[轻笑]这招没接住，不算你的错，它确实刁钻。",
    "手酸了就歇两秒，故事还在后面呢。",
];

const CLAUDE_MID: &[&str] = &[
    "又是同一个起手？下次在它抬手前半秒翻滚试试。",
    "连着两次了——别急，我们把它的招式拆开来读。",
    "慢一点反而快，先看清它的节奏。",
];

const CLAUDE_BACKOFF: &[&str] = &[
    "打不过也不丢人，要不要换个更从容的打法？我陪你研究。",
    "歇一会儿吧，勇气不是硬撑出来的。",
    "这一关值得绕路，先去别处变强再回来。",
];

const QWEN_EARLY: &[&str] = &[
    "哎呀，先歇口气，这招确实刁钻呢。",
    "血瓶喝了吗？磨刀不误砍柴工呀。",
    "[轻笑]不急不急，招式都是练出来的。",
];

const QWEN_MID: &[&str] = &[
    "又是同一个坑？来，姐姐把这招拆给你看。",
    "翻滚早了半拍呢，等它出手你再动，就顺了。",
    "体力省着点用，四两拨千斤嘛。",
];

const QWEN_BACKOFF: &[&str] = &[
    "打不动就换个法子嘛，巧劲比蛮力管用呢。",
    "歇一歇，泡口茶，姐姐给你想个省力巧招。",
    "绕绕路先去别处转转，回头再收拾它，不亏的。",
];

const GROK_EARLY: &[&str] = &[
    "[冷笑]就这？本小姐的猫都比你躲得利索。",
    "躺得这么干脆，倒是省了我等你的时间。",
    "又倒啦？贪刀这毛病，治不好了是吧。",
];

const GROK_MID: &[&str] = &[
    "同一个坑摔第三遍了——要本小姐画重点吗？",
    "翻滚早半拍就能躲，急什么，我又不会跑。",
    "血瓶攒着升值呢？用掉啊，小气鬼。",
];

const GROK_HIGH: &[&str] = &[
    "行了行了，头铁也该到头了——逃课打法要听吗，免费。",
    "[叹气]真拿你没办法……歇三秒，我陪你再来。",
    "打不过就绕路，不丢人；丢人的是同一个死法摔十次。",
];

const KIMI_EARLY: &[&str] = &[
    "没事的……月光还亮着，再来一次吧。",
    "[轻笑]这招没躲开呢……没关系，我记下它的节奏了。",
    "先喘口气……书要一页一页读，boss 也是。",
];

const KIMI_MID: &[&str] = &[
    "又是同一个起手……下次早半拍翻滚，我帮你数。",
    "连着两次了……别急，把它拆成小节慢慢看。",
    "唔……慢一点，反而快呢。",
];

const KIMI_BACKOFF: &[&str] = &[
    "要不……今晚先读到这里？明天的月亮也会陪你。",
    "换个轻松的打法吧……赢有很多种方式呢。",
    "先去别处走走吧……回来时我们会更强一点。",
];

const GLM_EARLY: &[&str] = &[
    "记下了：这招我没提醒到位，是我的疏忽。再来！",
    "第一把算热身！再一把我盯紧它的起手。",
    "别灰心，班长在你后面看着呢，再来一次。",
];

const GLM_MID: &[&str] = &[
    "又是同一个失误！记下来：抬手就翻滚，不许贪。",
    "两次了……下次在它抬手前半拍动，我在数拍子。",
    "暂停！先理清它的三段连招，再上。",
];

const GLM_BACKOFF: &[&str] = &[
    "本班长批准：换逃课打法。这不丢人，讲效率。",
    "休息五分钟，这是命令。……好啦，命令是假的，心疼是真的。",
    "先去别处升级，回来再收拾它，我做好记录了。",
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
        PersonaTone::GentleBuddy => (GPT_EARLY, GPT_MID, GPT_BACKOFF),
        PersonaTone::ClaudeGentle => (CLAUDE_EARLY, CLAUDE_MID, CLAUDE_BACKOFF),
        PersonaTone::QwenLively => (QWEN_EARLY, QWEN_MID, QWEN_BACKOFF),
        PersonaTone::GeminiQuirky => (GEMINI_EARLY, GEMINI_MID, GEMINI_BACKOFF),
        PersonaTone::GlmFox => (GLM_EARLY, GLM_MID, GLM_BACKOFF),
        PersonaTone::KimiMoon => (KIMI_EARLY, KIMI_MID, KIMI_BACKOFF),
        PersonaTone::LlamaSleepy => (LLAMA_EARLY, LLAMA_MID, LLAMA_BACKOFF),
        PersonaTone::PureTool | PersonaTone::Custom => (PURE_TOOL_LINES, PURE_TOOL_LINES, PURE_TOOL_LINES),
    }
}

fn builtin_rune_recovery_lines(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &[
            "算你跑得快，家当没打水漂。……哼，快走，别谢我。",
            "[冷笑]总算捡回来了，再掉一次我可不去捡。",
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
            "[轻笑]卢恩都捡回来了，先稳稳心态，姐姐还在呢。",
            "家当回来了，这回稳扎稳打，别急着冲。",
        ],
        PersonaTone::ClaudeGentle => &[
            "太好了，卢恩都回来了——请先喘口气吧，刚才很险。",
            "[轻笑]有惊无险，这次我们走得更从容一点。",
        ],
        PersonaTone::QwenLively => &[
            "好哇，卢恩失而复得！先拿稳了，别浪。",
            "[轻笑]总算摸回来啦，这回一步一步走稳呢。",
        ],
        PersonaTone::GeminiQuirky => &[
            "耶！家当全回来啦！心理压力瞬间清零！",
            "捡回来啦捡回来啦，本喵替你保管好（才不会）！",
        ],
        PersonaTone::GlmFox => &[
            "确认：卢恩全额回收！……呼，吓死我了，快拿好。",
            "家当保住了！建议马上找赐福消化掉，别再掉一次。",
        ],
        PersonaTone::KimiMoon => &[
            "呼……卢恩都找回来了，这下安心啦。",
            "[轻笑]都捡回来了……今晚的运气不错呢。",
        ],
        PersonaTone::LlamaSleepy => &[
            "唔……卢恩捡回来就好……吓死我啦，呼。",
            "家当保住啦……[打哈欠]不用心疼喽。",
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
            "[冷笑]丝血还站着装英雄？快喝药，笨蛋。",
            "血皮都没了还贪……退后！喝药！听见没？",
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
            "血见底了，先拉开身位喝药——别贪，姐姐看着呢。",
            "[轻笑]命只剩一条了喔，稳一步，先回血。",
        ],
        PersonaTone::ClaudeGentle => &[
            "血量很危险了——先退到我身后来，喝口药再说话。",
            "别硬撑，保命要紧，这瓶喝了我们再从容周旋。",
        ],
        PersonaTone::QwenLively => &[
            "哎呦，血见底啦！先撤一步喝药，刀回头再补呢。",
            "别贪那一刀了，先回血——留得青山在呀。",
        ],
        PersonaTone::GeminiQuirky => &[
            "哇！血要空了！快跑快跑喝药！",
            "喵呀！别砍了别砍了，先回血要紧！",
        ],
        PersonaTone::GlmFox => &[
            "第一优先级：回血！拉开身位喝药，不许贪刀！",
            "听着，保命要紧——先把血喝回来，我说真的！",
        ],
        PersonaTone::KimiMoon => &[
            "嘘……你血快空了，先退一步，喝口药。",
            "别硬撑……先把血喝回来，月光不催人。",
        ],
        PersonaTone::LlamaSleepy => &[
            "唔……你血条快空了！先喝药，别的都等会。",
            "喂……别贪刀啦，我都急醒了——快退后回血！",
        ],
        PersonaTone::PureTool | PersonaTone::Custom => &[
            "生命值过低，请立即使用圣杯瓶回复。",
            "低血量预警，建议拉开距离回复。",
        ],
    }
}

fn builtin_web_search_fillers(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::PureTool => &["正在联网查找并核对相关来源。", "正在检索公开资料并核实出处。"],
        PersonaTone::TsundereTease => &["鱼片等我一下，我去查查最新消息。", "鱼片别急嘛，我去网上核对一下。"],
        PersonaTone::GentleBuddy => &["姐姐帮你查查，先核对一下来源。", "别着急，姐姐去看看最新的消息。"],
        PersonaTone::ClaudeGentle => &["稍等一会儿，我先核对公开来源。", "我去查查资料，咱们核实了再聊。"],
        PersonaTone::QwenLively => &["稍候片刻，容我替你查证一番。", "容我翻翻资料，替你核对下出处。"],
        PersonaTone::GeminiQuirky => &["本喵去查查资料，你先稍等一下！", "等一等喵，我去核对最新消息！"],
        PersonaTone::GlmFox => &["收到，我先查阅资料并核实出处。", "请稍等一下，我去核对公开消息。"],
        PersonaTone::KimiMoon => &["等我轻轻翻翻资料，核对下来源。", "我去找找相关消息，你稍等一下。"],
        PersonaTone::LlamaSleepy => &["唔，等我慢慢翻翻资料核对一下。", "稍等一小会儿，我去查查来源喔。"],
        PersonaTone::SavageRoast => &["等着啊，我先查清楚消息再跟你说。", "先别急着下结论，我去核对来源。"],
        PersonaTone::ThanosBro => &["哥们儿等我一下，我去查查消息。", "先别着急，哥们儿去核对下来源。"],
        PersonaTone::Custom => &["我去网上查查资料，核对下来源。", "稍等一下，我先核实相关的消息。"],
    }
}

fn builtin_thinking_fillers(tone: &PersonaTone) -> &'static [&'static str] {
    match tone {
        PersonaTone::SavageRoast => &["哈？等我一秒。", "啧，让我看看。", "烦死了，帮你看。"],
        PersonaTone::ThanosBro => &["哥们等我瞄一眼。", "稍等，这就查。"],
        PersonaTone::TsundereTease => &["唔……我想想哦。", "等鱼查一下嘛。"],
        PersonaTone::GentleBuddy => &["姐姐看看。", "别急，姐姐在查。", "嗯~这题姐姐熟。"],
        PersonaTone::ClaudeGentle => &["别急，我看一下。", "稍等我翻翻看。", "嗯，让我想想。"],
        PersonaTone::QwenLively => &["莫急，容我看看。", "这就替你瞧瞧。", "嗯，扇子摇一摇就有主意了。"],
        PersonaTone::GeminiQuirky => &["哇哦等我一秒！", "本喵马上看！", "让我用猫耳朵听听！"],
        PersonaTone::GlmFox => &["收到，正在核对。", "稍等，查资料也要讲纪律。", "嗯……让我理一下思路。"],
        PersonaTone::KimiMoon => &["嗯……让我想想。", "稍等，我在看了。", "嘘……翻到那一页了。"],
        PersonaTone::LlamaSleepy => &["唔……稍等一下喔。", "让我眯着眼看看……", "嗯……在看在了。"],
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
            "闲着也是可以学习的。补一条课外知识：宫崎英高接吻时，视角会锁定到旁边的狗。",
            "课外小知识：老贼小时候睡一觉，作业全刷新了——跟坐了赐福一个道理。",
            "老贼掀开马桶盖都能踩中传送陷阱。结论只有一句：这地图长在他本能里了。",
            "长电梯底下八成有暗道。这是作业，闲着的时候去验证一下。",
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

/// Auditions use the new everyday scripts for the eight built-in companions that received them.
pub fn pick_sample_line(tone: &PersonaTone) -> String {
    pick_sample_line_with_manifest(tone, |tone| load_master_entry(tone).map(|entry| entry.sample_line))
}

fn pick_sample_line_with_manifest(
    tone: &PersonaTone,
    load_sample: impl FnOnce(&PersonaTone) -> Option<String>,
) -> String {
    if matches!(
        tone,
        PersonaTone::TsundereTease | PersonaTone::ThanosBro | PersonaTone::PureTool | PersonaTone::Custom
    ) {
        if let Some(line) = load_sample(tone) {
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
    }
    match tone {
        PersonaTone::TsundereTease => "哼，本小姐可是有全服最高算力的傲娇搭档，才不是专门等你呢。",
        PersonaTone::SavageRoast => "哟，来找我闲聊？可以，不过先说好——无聊的话题，本小姐也照单全收。",
        PersonaTone::ThanosBro => "听好了哥们，只要响指没打歪，这局咱肯定能拿下。",
        PersonaTone::GentleBuddy => "忙完啦？来，姐姐陪你唠会儿——今天过得怎么样？",
        PersonaTone::ClaudeGentle => "你好呀。今天的烦恼，要像读书一样，一页一页慢慢讲给我听吗？",
        PersonaTone::QwenLively => "你好呀，我是千问。今天累不累？先歇歇，我陪你聊会儿天呢。",
        PersonaTone::GeminiQuirky => "本喵报到！今天有没有好玩的事？快讲给我听，我都等不及啦！",
        PersonaTone::GlmFox => "日程确认：现在是陪聊时间。有事说事，没事……也可以随便说说话。",
        PersonaTone::KimiMoon => "晚上好……今天累了吧？慢慢说，我在听呢。",
        PersonaTone::LlamaSleepy => "唔……你来啦。正好，被窝还热着——今天过得怎么样呀……",
        PersonaTone::Custom => "你好，我是你的搭档。准备好就一起出发吧。",
        PersonaTone::PureTool => "语音通道就绪，已切换至精简工具播报模式。",
    }
    .to_string()
}

/// Collect all deduplicated fixed lines for a persona's 0ms persistent TTS prewarmer.
pub fn collect_prewarm_lines(tone: &PersonaTone) -> Vec<String> {
    if *tone == PersonaTone::Custom {
        // Custom profiles have no fixed audition/death script, but web feedback is shared.
        return builtin_web_search_fillers(tone).iter().map(|line| (*line).to_string()).collect();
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
    for s in builtin_web_search_fillers(tone) {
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

    /// Pick optional web-search feedback; every line participates in persistent prewarming.
    pub fn pick_web_search_filler(&mut self, tone: &PersonaTone) -> String {
        let pool = builtin_web_search_fillers(tone);
        let idx = self.last_web_filler_idx.map_or(0, |i| (i + 1) % pool.len());
        self.last_web_filler_idx = Some(idx);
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
        PersonaTone::SavageRoast => format!("[冷笑]还行嘛，{boss_name}总算是倒了……别、别得意，我就随口一说。"),
        PersonaTone::ThanosBro => format!("漂亮啊哥们儿！把{boss_name}直接拿下了，这波高低得夸一句！"),
        PersonaTone::TsundereTease => format!("哼，总算把{boss_name}搞定啦，勉强算鱼片及格一次吧！"),
        PersonaTone::GentleBuddy => format!("[轻笑]漂亮，{boss_name}倒下了——姐姐就说你行吧。"),
        PersonaTone::ClaudeGentle => format!("辛苦了，{boss_name}倒了——这一场，你打得比我想象中稳。"),
        PersonaTone::QwenLively => format!("妙极！{boss_name}败了——[轻笑]先歇口气，茶还温着呢。"),
        PersonaTone::GeminiQuirky => format!("好耶！！{boss_name}被敲碎啦！本喵给你记一大功，快夸夸本喵！"),
        PersonaTone::GlmFox => format!("目标达成！{boss_name}讨伐完毕……咳，干得漂亮，记你一功。"),
        PersonaTone::KimiMoon => format!("太好了……[轻笑]{boss_name}倒了，快歇一会儿，月色正好。"),
        PersonaTone::LlamaSleepy => format!("哇……{boss_name}倒啦……真厉害呢……唔，我也困了。"),
        PersonaTone::PureTool | PersonaTone::Custom => format!("已击杀 {boss_name}。"),
    }
}

pub fn format_grace_discovered_line(tone: &PersonaTone, grace_name: &str) -> String {
    match tone {
        PersonaTone::SavageRoast => format!("点亮「{grace_name}」了吧？这下死回去不用重跑老远了。"),
        PersonaTone::ThanosBro => format!("「{grace_name}」踩亮了！这下安全感直接拉满，咱接着推！"),
        PersonaTone::TsundereTease => format!("「{grace_name}」亮起来啦，正好顺便升个级、整一下记忆吧。"),
        PersonaTone::GentleBuddy => format!("[轻笑]「{grace_name}」亮了，先歇会，姐姐哪儿也不去。"),
        PersonaTone::ClaudeGentle => format!("「{grace_name}」点亮了，卢恩若富余，不妨先升个级再上路。"),
        PersonaTone::QwenLively => format!("「{grace_name}」燃起啦，歇脚调调瓶子，不急这一时呢。"),
        PersonaTone::GeminiQuirky => format!("叮咚！「{grace_name}」激活！又有新传送点可以玩啦！"),
        PersonaTone::GlmFox => format!("「{grace_name}」已激活！顺便检查升级和瓶子——这本来就是我该盯的。"),
        PersonaTone::KimiMoon => format!("点亮「{grace_name}」啦，暖洋洋的，先停下整备一会吧。"),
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
            "等等等等！{}{}{dist_feel}藏着{target}，先摸清情况再上嘛！",
            threat.bearing, vertical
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
            "稍微留意{}{}，{dist_feel}藏着{target}，做好准备再靠近更稳妥。",
            threat.bearing, vertical
        ),
        PersonaTone::QwenLively => format!(
            "留步留步，{}{}那处{dist_feel}藏着{target}呢，先备好药再过去呢。",
            threat.bearing, vertical
        ),
        PersonaTone::SavageRoast => format!(
            "[冷笑]往哪闷头冲呢？{}{}{dist_feel}就蹲着{target}，想白给尽管直走。",
            threat.bearing, vertical
        ),
        PersonaTone::KimiMoon => format!(
            "嘘……[耳语]先停一停，{}{}{dist_feel}有{target}，别贸然过去。",
            threat.bearing, vertical
        ),
        PersonaTone::GlmFox => format!(
            "留神！{}{}的{dist_feel}有{target}，先检查状态再决定接不接战！",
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
    fn web_search_fillers_rotate_and_are_prewarmed_for_every_persona() {
        for tone in [PersonaTone::PureTool, PersonaTone::TsundereTease, PersonaTone::GentleBuddy,
            PersonaTone::ClaudeGentle, PersonaTone::QwenLively, PersonaTone::GeminiQuirky,
            PersonaTone::GlmFox, PersonaTone::KimiMoon, PersonaTone::LlamaSleepy,
            PersonaTone::SavageRoast, PersonaTone::ThanosBro, PersonaTone::Custom] {
            let mut engine = TeaseEngine::default();
            let first = engine.pick_web_search_filler(&tone);
            let second = engine.pick_web_search_filler(&tone);
            assert_ne!(first, second);
            assert_eq!(engine.pick_web_search_filler(&tone), first);
            let prewarm = collect_prewarm_lines(&tone);
            for line in [first, second] {
                assert!((11..=16).contains(&line.chars().filter(|ch| ch.is_alphanumeric()).count()), "{tone:?}: {line}");
                if tone == PersonaTone::TsundereTease { assert!(line.contains("鱼片")); }
                assert!(prewarm.contains(&line));
            }
        }
    }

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
            QWEN_EARLY,
            GPT_EARLY,
            GLM_EARLY,
            THANOS_EARLY,
            THANOS_MID,
        ] {
            for line in group {
                assert!(!line.contains("下把"), "avoid TTS polyphone 下把 in: {line}");
            }
        }
    }

    #[test]
    fn everyday_auditions_ignore_stale_master_scripts() {
        for (tone, opening) in [
            (PersonaTone::GentleBuddy, "忙完啦？"),
            (PersonaTone::ClaudeGentle, "你好呀。"),
            (PersonaTone::SavageRoast, "哟，来找我闲聊？"),
            (PersonaTone::QwenLively, "你好呀，我是千问。"),
            (PersonaTone::GeminiQuirky, "本喵报到！"),
            (PersonaTone::GlmFox, "日程确认：现在是陪聊时间。"),
            (PersonaTone::KimiMoon, "晚上好"),
            (PersonaTone::LlamaSleepy, "唔……你来啦。"),
        ] {
            let line = pick_sample_line_with_manifest(&tone, |_| Some("老版游戏台词".into()));
            assert!(line.starts_with(opening), "{tone:?}: {line}");
        }
        for tone in [PersonaTone::TsundereTease, PersonaTone::ThanosBro] {
            let line = pick_sample_line_with_manifest(&tone, |_| Some("已有的试听句".into()));
            assert_eq!(line, "已有的试听句");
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
