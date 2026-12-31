//! Offline decision aid. Rules: nod.wiki dice/score, CN badge panels ali213 1846843.
//! Positions are kept throughout. A mask denotes an exact selection, never a bag of values.
mod strategy;
pub mod auto;

use super::*;
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;
use strategy::{
    Decision, evaluate_board, render_spoken, render_text,
};
#[cfg(test)]
use strategy::{distribution, distribution_pool, group, scores};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Board {
    pub faces: String,
    pub bank: Option<u32>,
    pub enemy: Option<u32>,
    pub own: Option<u32>,
    pub outside: Option<u32>,
    pub mode: String,
    pub laurel: Option<u32>,
    pub star: Option<u32>,
    pub weights: Vec<u32>,
    pub capture: bool,
    pub settle: bool,
    pub full_stop: Option<bool>,
    pub disabled: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Report {
    pub board: Board,
    pub text: String,
    #[serde(default)]
    pub spoken: String,
    pub at: u64,
    pub preview: bool,
}

#[cfg(test)]
fn solve(b: &Board) -> Result<String, &'static str> {
    solve_with_spoken(b).map(|(text, _)| text)
}
fn solve_decision(b: &Board) -> Result<(Decision, String, String), &'static str> {
    let d = evaluate_board(b)?;
    let text = render_text(&d);
    let spoken = render_spoken(&d);
    Ok((d, text, spoken))
}
fn solve_with_spoken(b: &Board) -> Result<(String, String), &'static str> {
    solve_decision(b).map(|(_, text, spoken)| (text, spoken))
}
pub(super) fn wuwa(s: &SnapshotStatus) -> bool {
    matches!(&s.game_status,GameAttachStatus::Attached{game_id,..} if matches!(game_id.as_str(),"wuthering_waves"|"steam:3513350"))
}
#[cfg(windows)]
fn read_frame(pid: u32) -> Result<Board, &'static str> {
    let (w, h, rgba) =
        crate::vision::dice_pixels(pid).map_err(|_| "请保持鸣潮游戏窗口在前台，黑屏时请手填")?;
    let (text, dots) = crate::vision::dice_frame::recognize(w, h, &rgba)?;
    let mut b = parse(&text, Board::default(), false);
    b.faces = crate::vision::dice_frame::reconcile(&b.faces, &dots, b.outside)?;
    Ok(b)
}
#[cfg(not(windows))]
fn read_frame(_: u32) -> Result<Board, &'static str> {
    Err("此平台请手填")
}
#[cfg(test)]
use crate::vision::dice_frame::pips;
#[derive(Debug, Default)]
struct ParseMeta {
    conflict: Option<&'static str>,
    bad_slot: Option<(usize, usize)>,
    has_faces_in_query: bool,
}

fn parse(q: &str, b: Board, manual: bool) -> Board {
    parse_with_meta(q, b, manual).0
}

fn parse_with_meta(q: &str, mut b: Board, manual: bool) -> (Board, ParseMeta) {
    let mut meta = ParseMeta::default();
    // Preserve clause boundaries before stripping separators so quantities like 「一颗偏心骰」 or 「剩3颗」 never glue onto faces.
    let map_digit = |c: char| match c {
        '一' | '幺' => '1',
        '二' | '两' => '2',
        '三' => '3',
        '四' => '4',
        '五' => '5',
        '六' => '6',
        '七' => '7',
        '八' => '8',
        '九' => '9',
        '零' => '0',
        _ => c,
    };
    let t: String = q
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '：' | ':' | '、' | '，' | ','))
        .map(map_digit)
        .collect();
    // Strip non-index, non-outside classifier phrases (keep 「第X颗」 and 「场外X颗」 intact).
    let classifier_re =
        regex::Regex::new(r"(第|场外)?(?:[一二两三四五六七八九0-9]+)(?:颗|个)").unwrap();
    let face_re = regex::Regex::new(
        r"(?:剩余点数|普通骰子|普通骰|方块对决|点数|场内|骰子|重投|续投|下[一1]把|新回合|下回合|这把)[：:\s]*(?:是|为|改成)?([1-60-9\s、]+)",
    )
    .unwrap();
    let alt_rem_re =
        regex::Regex::new(r"(?:^|[\s，,。；;])(?:还)?剩[：:\s]*([1-60-9\s、]+)").unwrap();
    for raw_clause in q.split(['，', ',', '。', '；', ';', '！', '!']) {
        let cleaned = classifier_re.replace_all(raw_clause, |cap: &regex::Captures<'_>| {
            if cap.get(1).is_some() {
                cap[0].to_string()
            } else {
                " ".to_string()
            }
        });
        let mapped: String = cleaned.chars().map(map_digit).collect();
        let captured = face_re
            .captures(&mapped)
            .or_else(|| alt_rem_re.captures(&mapped))
            .map(|cap| {
                cap[1]
                    .chars()
                    .filter(|c| c.is_ascii_digit())
                    .collect::<String>()
            })
            .filter(|s| !s.is_empty());
        if let Some(f) = captured {
            b.faces = f;
            b.outside = None;
            meta.has_faces_in_query = true;
            break;
        }
    }
    // ASR may emit 七百五十 instead of 750. Never use a partial prefix as HP.
    let amounts = regex::Regex::new(r"[0-9十百千]+").unwrap();
    let t = amounts.replace_all(&t, |cap: &regex::Captures<'_>| {
        let raw = &cap[0];
        if !raw.contains(['十', '百', '千']) {
            return raw.to_string();
        }
        let (mut n, mut d, mut prev) = (0u32, None, 10000);
        for c in raw.chars() {
            if let Some(v) = c.to_digit(10) {
                if d.is_some_and(|x| x != 0) {
                    return "?".into();
                }
                d = Some(v);
                continue;
            }
            let unit = match c {
                '十' => 10,
                '百' => 100,
                _ => 1000,
            };
            if unit >= prev {
                return "?".into();
            }
            n += unit * d.take().unwrap_or(1);
            prev = unit;
        }
        (n + d.unwrap_or(0)).to_string()
    });
    let find = |k: &str| {
        regex::Regex::new(&format!("(?:{k})(?:是|为|改成)?([0-9]+)"))
            .unwrap()
            .captures(&t)
            .map(|cap| cap[1].to_owned())
    };
    let num = |k: &str| find(k).and_then(|s| s.parse::<u32>().ok());
    if let Some(c) = regex::Regex::new("第([1-6])颗(?:改成|改为|是)([1-6])")
        .unwrap()
        .captures(&t)
    {
        let n = c[1].parse::<usize>().unwrap();
        b.faces.retain(|v| v != ' ' && v != ',');
        if b.faces.is_ascii() && n <= b.faces.len() {
            b.faces.replace_range(n - 1..n, &c[2]);
            if b.star == Some(n as u32) && &c[2] != "1" {
                b.star = None;
            }
        } else {
            meta.bad_slot = Some((n, b.faces.len()));
            b.faces.clear();
        }
    }
    b.bank = num("回合累分|回合分数|回合分|已攒|累计").or(b.bank);
    b.enemy = num("敌方血量|对手血量|对方血量|对手剩余|对手").or(b.enemy);
    b.own = num("我方血量|我的血量").or(b.own);
    b.outside = num("场外").or(b.outside);

    let clear_laurel = ["取消桂冠", "没有桂冠", "没桂冠", "无桂冠"]
        .iter()
        .any(|k| t.contains(k));
    let clear_star = ["取消星痕", "没有星痕", "没星痕", "无星痕"]
        .iter()
        .any(|k| t.contains(k));
    if clear_laurel {
        b.laurel = None;
    }
    if clear_star {
        b.star = None;
    }
    let slot = |k: &str| {
        regex::Regex::new(&format!(
            r"(?:{k}(?:方块)?(?:在)?第?([1-6])颗?|第([1-6])颗?(?:是|为){k})"
        ))
        .unwrap()
        .captures(&t)
        .and_then(|c| c.get(1).or_else(|| c.get(2)))
        .and_then(|m| m.as_str().parse::<u32>().ok())
    };
    if !clear_laurel {
        b.laurel = slot("桂冠").or(b.laurel);
    }
    if !clear_star {
        b.star = slot("星痕").or(b.star);
    }
    if manual && t.contains("普通骰") {
        b.mode = "normal".into();
    }

    let laurel_unpositioned = t.contains("桂冠") && !clear_laurel && b.laurel.is_none();
    let star_unpositioned = t.contains("星痕") && !clear_star && b.star.is_none();
    let both_special = b.laurel.is_some() && b.star.is_some();
    if both_special {
        b.laurel = None;
        b.star = None;
        b.mode = "unknown".into();
        b.disabled = false;
        b.settle = false;
        meta.conflict = Some("同时出现桂冠和星痕，复合特效请先核对界面");
    }
    if manual
        && b.star.is_some_and(|i| {
            i as usize <= b.faces.len() && b.faces.as_bytes()[i as usize - 1] != b'1'
        })
    {
        meta.conflict = Some("星痕只能放在1点位置，请核对点数或星痕位置");
    }

    if t.contains("不是普通骰")
        || t.contains("深岩")
        || t.contains("聚响")
        || t.contains("特殊")
        || t.contains("偏心")
        || t.contains("混合")
        || t.contains("异种")
        || t.contains("权重")
        || t.contains("混搭")
        || t.contains("禁效")
        || laurel_unpositioned
        || star_unpositioned
    {
        b.mode = "unknown".into();
        b.disabled = false;
        b.settle = false;
    }

    let has_rock = t.contains("深岩");
    let has_pairs = t.contains("聚响");
    let mut activation = t.to_string();
    for phrase in ["未完全禁用", "没有完全禁用", "没完全禁用", "并非完全禁用", "不是完全禁用"] {
        activation = activation.replace(phrase, " ");
    }
    let pos_disabled = activation.contains("完全禁用")
        || t.contains("已禁效")
        || t.contains("聚响禁效")
        || t.contains("深岩禁效")
        || t.contains("徽记禁效");
    let neg_disabled = activation != t || ["未禁效", "没有禁效", "没禁效"]
        .iter()
        .any(|k| t.contains(k));
    if has_rock && has_pairs && pos_disabled {
        b.mode = "unknown".into();
        b.disabled = false;
        b.settle = false;
        meta.conflict = Some("同时提到深岩和聚响，请确认是否全部徽记已禁用");
    } else if pos_disabled && neg_disabled {
        b.mode = "unknown".into();
        b.disabled = false;
        b.settle = false;
        meta.conflict = Some("徽记是否禁效表述冲突，请确认是否完全禁用");
    } else if manual
        && (has_pairs ^ has_rock)
        && pos_disabled
        && !neg_disabled
        && !["不是", "混合", "异种", "权重", "混搭"]
            .iter()
            .any(|k| t.contains(k))
        && !t.contains("偏心")
        && !t.contains("特殊")
    {
        b.disabled = true;
        b.mode = if has_rock { "rock" } else { "pairs" }.into();
    }

    let fs_false_phrases = [
        "全选后不能结算",
        "全选后不可结算",
        "全选不能结算",
        "全选不可结算",
        "全选不能停",
    ];
    let fs_true_phrases = [
        "全选后可以结算",
        "全选后可结算",
        "全选可以结算",
        "全选可结算",
        "全选能停",
    ];
    let fs_false = fs_false_phrases.iter().any(|p| t.contains(p));
    let fs_true = fs_true_phrases.iter().any(|p| t.contains(p));
    if fs_false && fs_true {
        b.full_stop = None;
        meta.conflict = Some("全选能否结算表述冲突，请明确全选后能不能结算");
    } else if fs_false {
        b.full_stop = Some(false);
    } else if fs_true {
        b.full_stop = Some(true);
    }

    let unqualified = fs_false_phrases
        .iter()
        .chain(fs_true_phrases.iter())
        .fold(t.to_string(), |s, p| s.replace(p, ""));
    let neg_settle = unqualified.contains("不可结算")
        || unqualified.contains("不能结算")
        || unqualified.contains("有减伤");
    // 不可结算 contains 可结算. Remove only the negated token, keeping
    // any independent positive clause so genuine conflicts still fail closed.
    let pos_settle = unqualified.replace("不可结算", " ").contains("可结算")
        && unqualified.contains("无减伤");
    if neg_settle && pos_settle {
        b.settle = false;
        meta.conflict = Some("是否可结算或减伤表述冲突，请确认当前能否直接结算");
    } else if neg_settle {
        b.settle = false;
    } else if manual && b.mode != "unknown" && pos_settle {
        b.settle = true;
    }
    (b, meta)
}
fn guide(q: &str, now: i64) -> Option<String> {
    if ["骰子", "方块对决", "命运博弈"]
        .iter()
        .any(|s| q.contains(s))
        && ["对手", "配装", "徽记", "入门", "怎么玩"]
            .iter()
            .any(|s| q.contains(s))
    {
        return Some("先选不重叠的得分组合，单1得100，单5得50。留骰续投若空掷会清空本回合分数，全选连击可恢复六颗。挑战艾莉盖特（简单）可查深岩，布里吉特（简单）可查聚响，暗金复制后按实际点数输入。对决失败注意旧瓶盖，挑战奖励另看局内说明。来源 https://nod.wiki/zh-cn/wuthering-waves/wiki/dice".into());
    }
    static DATA: OnceLock<Vec<serde_json::Value>> = OnceLock::new();
    let rows = DATA.get_or_init(|| {
        serde_json::from_str(include_str!(
            "../../../jarvis-tauri/src/wuwa40/catalog.json"
        ))
        .unwrap()
    });
    let mut hits = vec![];
    for r in rows {
        let title = r["title"].as_str()?;
        let matches = std::iter::once(title)
            .chain(r["aliases"].as_array()?.iter().filter_map(|v| v.as_str()))
            .filter(|a| a.chars().count() > 1 && q.contains(a))
            .map(str::len)
            .max()
            .unwrap_or(0);
        let dice = ["骰子", "方块对决", "命运博弈"]
            .iter()
            .any(|k| q.contains(k))
            && r["id"].as_str()?.starts_with("dice");
        let photos = q.contains("旧照片") && matches!(title, "昔影寻踪" | "新邦旧痕");
        if matches == 0 && !dice && !photos {
            continue;
        }
        let date = |key: &str| {
            r[key]
                .as_str()
                .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                .map(|d| d.timestamp())
        };
        let phase = if date("end").is_some_and(|end| now >= end + 60) {
            "已结束"
        } else if date("start").is_some_and(|d| now < d) {
            "未开始"
        } else if r["permanent"] == true {
            "常驻"
        } else if r["id"] == "matrix" {
            "第一阶段至4.1维护前，具体时刻以游戏内为准"
        } else if r["verified"] == "official"
            && r["requirements"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|v| v.as_str().is_some_and(|s| s.contains("更新后开放")))
        {
            "4.0更新后开放"
        } else if date("start").is_none() {
            "开放时刻待核"
        } else {
            "已开放"
        };
        let list = |k: &str| {
            r[k].as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str())
                .take(3)
                .collect::<Vec<_>>()
                .join("，")
        };
        hits.push((
            matches,
            format!(
                "{title} · {phase}{}\n{} {} {} {} {}\n{}",
                if r["verified"] == "official" {
                    ""
                } else {
                    " · 社区/待核"
                },
                r["summary"].as_str()?,
                list("requirements"),
                list("steps"),
                list("pitfalls"),
                r["end"].as_str().unwrap_or(""),
                r["sources"][0].as_str().unwrap_or("")
            ),
        ));
    }
    hits.sort_by_key(|h| std::cmp::Reverse(h.0));
    (!hits.is_empty()).then(|| {
        hits.into_iter()
            .take(2)
            .map(|h| h.1)
            .collect::<Vec<_>>()
            .join("\n")
    })
}
fn preview_is_empty(board: &Board) -> bool {
    board.faces.is_empty()
        && board.bank.is_none()
        && board.enemy.is_none()
        && board.own.is_none()
        && board.outside.is_none()
}
fn merge_preview_board(mut board: Board, prev: &Board) -> Board {
    if board.mode.is_empty() || board.mode == "unknown" {
        if !prev.mode.is_empty() {
            board.mode = prev.mode.clone();
        }
        board.disabled = prev.disabled;
        board.full_stop = prev.full_stop;
        board.settle = prev.settle;
        board.weights = prev.weights.clone();
    }
    board.enemy = board.enemy.or(prev.enemy);
    board.own = board.own.or(prev.own);
    board.laurel = None;
    board.star = None;
    board.capture = false;
    board
}
fn preview_output(board: &Board) -> (String, String) {
    let base_msg = "本机单帧候选 · 标签与红底浅色点阵仅供核对。请确认场内外、点数和效果；识别不到时手填。";
    if board.faces.is_empty() {
        return (
            base_msg.to_owned(),
            "没看清点数，直接报给我或看界面核对".to_owned(),
        );
    }
    if let Ok((decision, detail, _)) = solve_decision(board) {
        if let Some(pos_hint) = decision.preview_pick_positions() {
            return (
                format!("{base_msg}\n参考估算：{detail}"),
                format!("看到{}，先参考选第{}颗，不对喊我改", board.faces, pos_hint),
            );
        }
        return (
            format!("{base_msg}\n参考估算：{detail}"),
            format!("看到{}，没找到基础组合，不对喊我改", board.faces),
        );
    }
    (
        base_msg.to_owned(),
        format!("看到{}，没找到基础组合，不对喊我改", board.faces),
    )
}
fn should_capture_dice(screen: bool, is_wuwa: bool, q: &str, faces: &str) -> bool {
    screen && is_wuwa && (q.contains("看屏") || faces.is_empty())
}
impl JarvisRuntime {
    pub(super) async fn dice_command(
        &self,
        mut board: Board,
        gen_id: Option<u64>,
    ) -> Result<SnapshotStatus, &'static str> {
        let epoch = self.vault_epoch.load(Ordering::SeqCst);
        let start = std::time::Instant::now();
        let preview = board.capture;
        let prev_sticky = preview.then(|| board.clone());
        let mut captured = None;
        let (text, spoken) = if preview {
            let s = self.state.read().await.clone();
            if !wuwa(&s) {
                return Err("未绑定鸣潮客户端，请手动输入");
            }
            let pid = self.attached_pid.read().await.ok_or("鸣潮进程不可用")?;
            if !pbz::foreground(pid) {
                return Err("仅在鸣潮前台读取，请切回游戏");
            }
            board = tokio::task::spawn_blocking(move || read_frame(pid))
                .await
                .map_err(|_| "本机识别失败")??;
            captured = Some(pid);
            if preview_is_empty(&board) {
                return Err("未识别到可靠数字，已保留输入，请手动纠错");
            }
            if let Some(ref prev) = prev_sticky {
                board = merge_preview_board(board, prev);
            }
            preview_output(&board)
        } else {
            solve_with_spoken(&board)?
        };
        if let Some(pid) = captured
            && (!pbz::foreground(pid) || *self.attached_pid.read().await != Some(pid))
        {
            return Err("窗口已切换，识别已丢弃");
        }
        let mut s = self.state.write().await;
        if epoch != self.vault_epoch.load(Ordering::SeqCst)
            || start.elapsed().as_secs() >= 6
            || gen_id.is_some_and(|g| g != self.speech_generation.load(Ordering::SeqCst))
        {
            return Err("局面已过期，请重新确认");
        }
        let report = Report {
            board,
            text,
            spoken,
            at: now_epoch_ms(),
            preview,
        };
        s.dice = Some(report.clone());
        let _ = self.events_tx.send(CoreEvent::DiceChanged(report));
        Ok(s.clone())
    }
    pub(super) async fn dice_input(
        &self,
        q: &str,
        s: &SnapshotStatus,
        screen: bool,
        generation: u64,
    ) -> bool {
        let last = s
            .dice
            .as_ref()
            .filter(|r| now_epoch_ms().saturating_sub(r.at) < 90000);
        let has_expired_dice = last.is_none() && s.dice.is_some();
        let explicit = ["鸣潮骰子", "方块对决", "命运博弈", "普通骰"]
            .iter()
            .any(|v| q.contains(v));
        let new_match = ["新开一局", "换对手", "重开", "新局"]
            .iter()
            .any(|v| q.contains(v));
        let base_follow = [
            "这把怎么选",
            "这把选什么",
            "这把",
            "下一把",
            "新回合",
            "下回合",
            "重投吗",
            "重投",
            "续投",
            "还剩",
            "剩",
            "新开一局",
            "换对手",
            "该结算吗",
            "第",
            "回合分",
            "对手血量",
            "点数",
        ]
        .iter()
        .any(|v| q.starts_with(v))
            && (!q.starts_with('第') || q.contains("颗"));
        let active_follow = [
            "已攒",
            "累计",
            "对手",
            "我方血量",
            "我的血量",
            "不可结算",
            "不能结算",
            "可结算",
            "有减伤",
            "无减伤",
            "全选",
            "桂冠",
            "星痕",
            "取消桂冠",
            "取消星痕",
            "没有桂冠",
            "没有星痕",
            "没桂冠",
            "没星痕",
            "无桂冠",
            "无星痕",
            "聚响",
            "深岩",
            "场外",
            "不是普通骰",
            "偏心",
            "混合",
        ]
        .iter()
        .any(|v| q.starts_with(v));
        let follow = base_follow
            || ((last.is_some() || has_expired_dice || s.dice_auto.enabled) && active_follow);
        let ask = explicit
            || new_match
            || ((last.is_some() || wuwa(s) || has_expired_dice || s.dice_auto.enabled) && follow);
        let info = [
            "入门",
            "奖励",
            "怎么开",
            "活动",
            "地图",
            "路线",
            "配装",
            "徽记",
            "对手是谁",
            "怎么玩",
        ]
        .iter()
        .any(|v| q.contains(v));
        let live_dice_hint = parse_with_meta(q, Board::default(), true).1.has_faces_in_query
            || [
                "禁效", "全选", "重投", "续投", "这把", "下一把", "新回合", "下回合", "改成",
                "已攒", "点数", "场内", "桂冠", "星痕",
            ]
            .iter()
            .any(|k| q.contains(k));
        let epoch = self.vault_epoch.load(Ordering::SeqCst);
        let (answer, spoken, report_at) = if (q.contains("鸣潮") || wuwa(s) || explicit)
            && (!ask || (info && !live_dice_hint))
            && let Some(text) = guide(q, chrono::Utc::now().timestamp())
        {
            let short = "已查到资料，详细内容请看界面".to_owned();
            (text, short, None)
        } else if ask {
            if new_match {
                let mut state = self.state.write().await;
                if epoch != self.vault_epoch.load(Ordering::SeqCst)
                    || generation != self.speech_generation.load(Ordering::SeqCst) {
                    return true;
                }
                self.reset_auto_dice(&mut state);
            }
            let explicit_new_round = ["下一把", "新回合", "下回合"]
                .iter()
                .any(|k| q.contains(k));
            let is_reroll = ["重投", "续投", "还剩", "剩"].iter().any(|k| q.contains(k));
            let new_turn = explicit_new_round || (q.contains("这把") && !is_reroll);
            let base = if new_match {
                Board::default()
            } else if new_turn {
                last.map(|r| Board {
                    faces: String::new(),
                    bank: None,
                    outside: None,
                    laurel: None,
                    star: None,
                    capture: false,
                    ..r.board.clone()
                })
                .unwrap_or_default()
            } else if is_reroll || q.contains("点数") || q.contains("场内") {
                last.map(|r| Board {
                    faces: String::new(),
                    outside: None,
                    laurel: None,
                    star: None,
                    capture: false,
                    ..r.board.clone()
                })
                .unwrap_or_default()
            } else if follow {
                last.map(|r| r.board.clone()).unwrap_or_default()
            } else {
                Board::default()
            };
            let (mut b, meta) = parse_with_meta(q, base, true);
            if has_expired_dice
                && !explicit
                && !new_match
                && !q.contains("看屏")
                && !meta.has_faces_in_query
            {
                let msg = "上一手局面已超过 90 秒过期，请重报当前点数和规则。".to_owned();
                (msg, "上一手已过期，重报点数和规则就行".into(), None)
            } else if let Some((n, len)) = meta.bad_slot {
                if len == 0 {
                    (
                        "当前没有可修改的点数，请先报当前点数。".to_owned(),
                        "当前没有点数可改，先报这一把点数".into(),
                        None,
                    )
                } else {
                    (
                        format!("当前场上只有 {len} 颗，改不了第 {n} 颗，请重报点数。"),
                        format!("场上只有{len}颗，改不了第{n}颗，重报点数"),
                        None,
                    )
                }
            } else if let Some(reason) = meta.conflict {
                (
                    format!("检测到条件冲突：{reason}。未改动当前局面，请确认后再报。"),
                    format!("条件冲突，{reason}"),
                    None,
                )
            } else {
                b.capture = should_capture_dice(screen, wuwa(s), q, &b.faces);
                if new_match && b.faces.is_empty() && !b.capture {
                    let msg = "已重开新局，请报点数或切回鸣潮继续自动指导。".to_owned();
                    let mut ns = self.state.write().await;
                    if epoch != self.vault_epoch.load(Ordering::SeqCst)
                        || generation != self.speech_generation.load(Ordering::SeqCst)
                    {
                        return true;
                    }
                    let at = now_epoch_ms();
                    let reset_report = Report {
                        board: Board::default(),
                        text: msg.clone(),
                        spoken: "已重开新局，报新点数就行".into(),
                        at,
                        preview: false,
                    };
                    ns.dice = Some(reset_report.clone());
                    let _ = self.events_tx.send(CoreEvent::DiceChanged(reset_report));
                    (msg, "已重开新局，报新点数就行".into(), Some(at))
                } else if b.faces.is_empty()
                    && s.dice_auto.enabled
                    && !q.contains("看屏")
                    && (b.disabled
                        || b.full_stop.is_some()
                        || matches!(
                            b.mode.as_str(),
                            "normal" | "rock" | "rock1" | "rock2" | "pairs" | "balance" | "pearl" | "fire"
                        ))
                {
                    let mut ov = self.dice_auto.snapshot_voice_override().unwrap_or_default();
                    if matches!(
                        b.mode.as_str(),
                        "normal" | "rock" | "rock1" | "rock2" | "pairs" | "balance" | "pearl" | "fire"
                    ) {
                        ov.mode = Some(b.mode.clone());
                    }
                    if b.disabled {
                        ov.disabled = Some(true);
                    }
                    if let Some(fs) = b.full_stop {
                        ov.full_stop = Some(fs);
                    }
                    if b.settle {
                        ov.settle = Some(true);
                    }
                    self.dice_auto.set_voice_override(Some(ov));
                    let msg = "已记下本局规则修正，后续自动看屏将直接按新规则播报。".to_owned();
                    (msg, "已记住本局规则，下一手按新规则报".into(), None)
                } else if b.faces.is_empty() && !b.capture {
                    let msg = "请说「鸣潮普通骰 1153，已攒500，对手血量750」，或在鸣潮骰子中手填。"
                        .to_owned();
                    (msg, "没听清点数，报给我或看界面手填".into(), None)
                } else {
                    match self.dice_command(b, Some(generation)).await {
                        Ok(s) => {
                            let r = s.dice.unwrap();
                            if r.preview {
                                let full = format!(
                                    "{} 点数{}，回合分{}，对手血量{}。可在鸣潮骰子页纠错。",
                                    r.text,
                                    if r.board.faces.is_empty() {
                                        "待核"
                                    } else {
                                        &r.board.faces
                                    },
                                    r.board.bank.map_or("待核".into(), |n| n.to_string()),
                                    r.board.enemy.map_or("待核".into(), |n| n.to_string())
                                );
                                (full, r.spoken, Some(r.at))
                            } else {
                                (r.text, r.spoken, Some(r.at))
                            }
                        }
                        Err(e) => (e.to_owned(), e.to_owned(), None),
                    }
                }
            }
        } else {
            return false;
        };
        if epoch == self.vault_epoch.load(Ordering::SeqCst)
            && generation == self.speech_generation.load(Ordering::SeqCst)
        {
            self.push_qa_record(QaEvidenceRecord {
                id: format!("dice-{}", now_epoch_ms()),
                timestamp_ms: now_epoch_ms(),
                question: q.to_owned(),
                answer,
                screenshot_thumb_path: None,
                evidence_sources: vec!["鸣潮 4.0 · 本地规则与资料".into()],
                first_token_ms: 0,
                refused: false,
                failure: None,
                news_references: vec![],
                persona_tone: None,
                latency: None,
            })
            .await;
            // Real TTS only outside synthetic test runtimes; re-check generation to honor F9 cancel.
            if !self.synthetic
                && !spoken.is_empty()
                && epoch == self.vault_epoch.load(Ordering::SeqCst)
                && generation == self.speech_generation.load(Ordering::SeqCst)
            {
                // Short corrections without a board must share the turn fence, too.
                self.speak_dice(&spoken, report_at, generation, epoch).await;
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn board(f: &str) -> Board {
        Board {
            faces: f.into(),
            mode: "normal".into(),
            ..Default::default()
        }
    }
    #[test]
    fn exact_selections() {
        for (s, n) in [
            ("111222", 1200),
            ("123455", 550),
            ("123456", 1500),
            ("23456", 750),
            ("112233", 1000),
            ("222244", 400),
            ("111111", 8000),
        ] {
            assert!(
                solve(&board(s)).unwrap().contains(&format!("+{n} 分")),
                "{s}"
            );
        }
        assert_eq!(scores(&[2, 2, 2, 2, 4, 4], "normal", None)[63], None);
    }
    #[test]
    fn bust_counts() {
        for (i, b) in [4, 16, 60, 204, 600, 1080].into_iter().enumerate() {
            let d = distribution(i + 1, &[1; 6]);
            assert_eq!((d.total, d.bust), (6u64.pow(i as u32 + 1), b));
        }
        assert_eq!(distribution(2, &[0, 1, 0, 0, 0, 0]).bust, 1);
        assert_eq!(distribution(2, &[4, 0, 0, 0, 0, 0]).bust, 0)
    }
    #[test]
    fn lethal_requires_confirmation() {
        let mut b = Board {
            bank: Some(500),
            enemy: Some(750),
            ..board("1153")
        };
        assert!(!solve(&b).unwrap().contains("可斩杀"));
        b.settle = true;
        assert!(solve(&b).unwrap().contains("累计 750 分。结算可斩杀"));
        b.faces = "15".into();
        b.bank = Some(1400);
        b.enemy = Some(1500);
        assert!(solve(&b).unwrap().contains("累计 1500"));
        b.enemy = Some(1550);
        assert!(solve(&b).unwrap().contains("结算能点就收手"));
        b.full_stop = Some(false);
        assert!(solve(&b).unwrap().contains("全选后无法结算"));
        b.full_stop = Some(true);
        assert!(solve(&b).unwrap().contains("结算可斩杀"));
        b.mode = "rock".into();
        b.enemy = Some(1650);
        assert!(!solve(&b).unwrap().contains("结算可斩杀"));
        b.mode = "unknown".into();
        assert!(!solve(&b).unwrap().contains('%'));
    }
    #[test]
    fn effects() {
        let mut b = board("2222");
        b.mode = "rock".into();
        assert!(solve(&b).unwrap().contains("另加450"));
        b.mode = "pairs".into();
        assert!(solve(&b).unwrap().contains("第3、4颗"));
        b.disabled = true;
        assert!(solve(&b).unwrap().contains("+400"));
        assert_eq!(scores(&[2, 2, 2, 2], "normal", Some(4))[7].unwrap().0, 200);
        assert_eq!(scores(&[2, 2, 2, 2], "normal", Some(4))[11].unwrap().0, 300);
        assert_eq!(group(&[1, 2, 3, 4, 5], 31, "pearl"), 650);
        assert_eq!(group(&[1], 1, "balance"), 200);
    }
    #[test]
    fn red_faces() {
        let mut px = vec![0; 200 * 80 * 4];
        let mut rect = |x: usize, y: usize, w: usize, color: &[u8]| {
            for j in y..y + w {
                for i in x..x + w {
                    let k: usize = 4 * (j * 200 + i);
                    px[k..k + 4].copy_from_slice(color)
                }
            }
        };
        for x in [20usize, 85] {
            rect(x, 20, 40, &[190, 14, 18, 255]);
            rect(x + 18, 38, 5, &[255; 4])
        }
        for x in [91, 114] {
            for y in [26, 49] {
                rect(x, y, 5, &[255; 4])
            }
        }
        assert_eq!(pips(&px, 200, 80), "15");
        assert!(pips(&vec![0; px.len()], 200, 80).is_empty());
    }
    #[test]
    fn tied_special_and_fallback() {
        for (special, expected) in [(1, "第2颗"), (2, "第1颗")] {
            let b = Board {
                star: Some(special),
                bank: Some(0),
                enemy: Some(2000),
                settle: true,
                ..board("11")
            };
            let t = solve(&b).unwrap();
            assert!(t.contains(&format!("备选：选{expected}，+100")), "{t}");
            let b = Board {
                laurel: Some(special),
                ..board("552344")
            };
            assert!(solve(&b).unwrap().contains("+100"));
        }
        let t = solve(&Board {
            bank: Some(30000),
            enemy: Some(50000),
            settle: true,
            ..board("15")
        })
        .unwrap();
        assert!(t.contains("备选结算 30100"), "{t}");
        assert_eq!(t.matches("空掷").count(), 1);
        assert_eq!(solve(&board("15")).unwrap().matches("空掷").count(), 1);
    }
    #[tokio::test]
    async fn spoken_conditions() {
        for q in ["聚响未完全禁用", "深岩没有完全禁用", "聚响未禁效"] {
            let (b, meta) = parse_with_meta(q, board("2222"), true);
            assert!(!b.disabled && b.mode == "unknown" && meta.conflict.is_none(), "{q}");
        }
        assert!(parse_with_meta("聚响已禁效，聚响未完全禁用", board("2222"), true).1.conflict.is_some());
        for q in ["不可结算，无减伤", "无减伤，不可结算"] {
            let (parsed, meta) = parse_with_meta(q, Board { settle: true, ..board("15") }, true);
            assert!(!parsed.settle && meta.conflict.is_none(), "{q}");
        }
        for q in ["不可结算，可结算无减伤", "可结算无减伤，不可结算"] {
            let (parsed, meta) = parse_with_meta(q, board("15"), true);
            assert!(!parsed.settle && meta.conflict.is_some(), "{q}");
        }
        let rt = JarvisRuntime::new_synthetic();
        for (q, disabled, settle, full) in [
            (
                "鸣潮普通骰15，已攒1400，对手1550，全选后不能结算，可结算无减伤",
                false,
                true,
                Some(false),
            ),
            (
                "鸣潮普通骰15，可结算无减伤，全选后不能结算，已攒1400，对手1550",
                false,
                true,
                Some(false),
            ),
            (
                "鸣潮方块对决2222，聚响禁效，已攒500，对手血量900，可结算无减伤",
                true,
                true,
                None,
            ),
            (
                "鸣潮方块对决2222，聚响未禁效，已攒500，对手血量900",
                false,
                false,
                None,
            ),
            ("鸣潮普通骰15，混合权重", false, false, None),
        ] {
            let g = rt.speech_generation.load(Ordering::SeqCst);
            let wake = rt.state.read().await.audio_config.wake_name.clone();
            rt.execute_owned_qa_pipeline(
                format!("{wake}，{q}"),
                false,
                None,
                Some(("offline".into(), 0, g)),
                std::time::Instant::now(),
                None,
            )
            .await;
            let r = rt.state.read().await.dice.clone().expect(q);
            assert_eq!(
                (r.board.disabled, r.board.settle, r.board.full_stop),
                (disabled, settle, full),
                "{q}"
            );
            if q.contains("混合") {
                assert!(!r.text.contains('%'))
            }
            if disabled {
                assert!(r.text.contains("累计 900 分") && r.text.contains("结算能点就收手"),"{}",r.text)
            }
        }
    }
    #[test]
    fn counterexamples() {
        let b = Board {
            bank: Some(1400),
            enemy: Some(1550),
            settle: true,
            ..board("15")
        };
        let t = solve(&b).unwrap();
        assert!(t.contains("空掷 2.31%") && t.contains("累计1500分"));
        let b = Board {
            bank: Some(0),
            enemy: Some(50),
            settle: true,
            laurel: Some(1),
            ..board("552344")
        };
        assert!(solve(&b).unwrap().starts_with("选第2颗"));
        let t = solve(&Board {
            mode: "pairs".into(),
            ..board("222115")
        })
        .unwrap();
        assert!(t.contains("第1、3颗") && t.contains("第6颗 +50"));
        let t = solve(&Board {
            mode: "pairs".into(),
            ..board("123456")
        })
        .unwrap();
        assert!(t.contains("+1500"));
        let b = parse("鸣潮骰子，点数2222，聚响已完全禁用", Board::default(), true);
        assert!(b.disabled && solve(&b).unwrap().contains("+400"));
    }
    #[test]
    fn variations() {
        assert!(
            solve(&Board {
                star: Some(1),
                ..board("122")
            })
            .unwrap()
            .contains("星痕按2")
        );
        for (mode, amount) in [("rock1", 400), ("rock2", 480), ("rock", 480)] {
            assert!(
                solve(&Board {
                    mode: mode.into(),
                    ..board("2222")
                })
                .unwrap()
                .contains(&format!("+{amount}"))
            )
        }
        assert!(
            solve(&Board {
                mode: "fire".into(),
                bank: Some(0),
                enemy: Some(50),
                settle: true,
                ..board("15")
            })
            .unwrap()
            .contains("清零")
        );
        assert!(guide("鸣潮旧照片", 0).unwrap().contains("昔影寻踪"));
        assert!(guide("鸣潮大盐瑚泉", 0).unwrap().contains("社区"));
    }
    #[test]
    fn invalid() {
        for s in ["", "0", "7", "1234561", "-1", "一"] {
            assert!(solve(&board(s)).is_err())
        }
        assert!(
            solve(&Board {
                outside: Some(2),
                ..board("1")
            })
            .is_err()
        );
        assert!(
            solve(&Board {
                weights: vec![0; 6],
                ..board("15")
            })
            .is_err()
        );
    }
    #[test]
    fn correction() {
        let b = parse(
            "鸣潮普通骰一一五三，已攒五百，对手血量七百五十",
            Board::default(),
            true,
        );
        assert_eq!(b.faces, "1153");
        assert_eq!(b.enemy, Some(750));
        assert_eq!(parse("第二颗改成五", b, true).faces, "1553");
        let b = parse(
            "场内：1 2 3，场外3 回合分数50 我方血量300",
            Board::default(),
            false,
        );
        assert_eq!((b.own, b.bank, b.outside), (Some(300), Some(50), Some(3)));
        assert!(b.mode.is_empty());
    }
    #[test]
    fn inclusive_time() {
        let t = chrono::DateTime::parse_from_rfc3339("2027-02-01T12:00:00+08:00")
            .unwrap()
            .timestamp();
        assert!(!guide("鸣潮骰子奖励", t - 1).unwrap().contains("· 已结束"));
        let s = guide("鸣潮骰子奖励", t).unwrap();
        assert!(s.contains("已结束") && s.contains("常驻"));
    }
    #[tokio::test]
    async fn spoken_followup_and_guide() {
        let r = JarvisRuntime::new_synthetic();
        let g = r.speech_generation.load(Ordering::SeqCst);
        for q in [
            "鸣潮普通骰一一五三，已攒五百，对手血量七百五十",
            "第二颗改成五",
            "鸣潮大盐瑚泉怎么走",
        ] {
            let s = r.state.read().await.clone();
            assert!(r.dice_input(q, &s, false, g).await);
        }
        let s = r.state.read().await.clone();
        assert_eq!(s.dice.unwrap().board.faces, "1553");
        assert!(s.recent_qa.iter().any(|r| r.answer.contains("社区")));
    }
    #[tokio::test]
    async fn no_desktop() {
        let r = JarvisRuntime::new_synthetic();
        assert!(
            r.dice_command(
                Board {
                    capture: true,
                    ..Default::default()
                },
                None
            )
            .await
            .is_err()
        );
        assert!(r.dice_command(board("15"), Some(777)).await.is_err());
    }
    #[test]
    fn e1_voice_classifier_no_gluing() {
        let a = parse("鸣潮普通骰 552344，一颗偏心骰", Board::default(), true);
        assert_eq!(a.faces, "552344");
        assert_eq!(a.mode, "unknown");
        let b = parse("鸣潮普通骰 15，一颗偏心骰", Board::default(), true);
        assert_eq!(b.faces, "15");
        assert_eq!(b.mode, "unknown");
        let c = parse("鸣潮普通骰 15 一颗偏心骰", Board::default(), true);
        assert_eq!(c.faces, "15");
        assert_eq!(c.mode, "unknown");
        let d = parse("第二颗改成五", board("1153"), true);
        assert_eq!(d.faces, "1553");
        let e = parse("鸣潮普通骰 1 1 5 3，已攒五百", Board::default(), true);
        assert_eq!(e.faces, "1153");
        assert_eq!(e.bank, Some(500));
    }
    #[test]
    fn spoken_command_bounds_and_safety() {
        let lethal = Board {
            bank: Some(500),
            enemy: Some(750),
            settle: true,
            ..board("1153")
        };
        let (_, sp) = solve_with_spoken(&lethal).unwrap();
        assert!(sp.contains("直接结算拿下"), "{sp}");
        assert!(sp.chars().count() <= 28, "{sp}");

        let unconfirmed = Board {
            bank: Some(500),
            enemy: Some(750),
            settle: false,
            ..board("1153")
        };
        let (_, sp_u) = solve_with_spoken(&unconfirmed).unwrap();
        assert!(!sp_u.contains("直接结算拿下") && !sp_u.contains("斩杀") && sp_u.contains("能点结算就收手"), "{sp_u}");
        assert!(sp_u.chars().count() <= 28, "{sp_u}");

        let unknown = Board {
            mode: "unknown".into(),
            bank: Some(500),
            enemy: Some(600),
            settle: true,
            ..board("1153")
        };
        let (_, sp_unk) = solve_with_spoken(&unknown).unwrap();
        assert!(!sp_unk.contains("拿下") && !sp_unk.contains("斩杀") && sp_unk.contains("核对"), "{sp_unk}");
        assert!(sp_unk.chars().count() <= 28, "{sp_unk}");
    }
    #[tokio::test]
    async fn same_match_stickiness_and_reset() {
        let r = JarvisRuntime::new_synthetic();
        let g = r.speech_generation.load(Ordering::SeqCst);
        {
            let mut s = r.state.write().await;
            s.dice = Some(Report {
                board: Board {
                    faces: "552344".into(),
                    bank: Some(500),
                    enemy: Some(1200),
                    own: Some(800),
                    outside: Some(0),
                    mode: "normal".into(),
                    laurel: Some(2),
                    star: None,
                    weights: vec![1; 6],
                    capture: false,
                    settle: true,
                    full_stop: Some(true),
                    disabled: false,
                },
                text: "init".into(),
                spoken: "init".into(),
                at: now_epoch_ms(),
                preview: false,
            });
        }
        // New turn ("这把"): keeps rules/enemy/own/weights, clears faces/bank/outside/laurel/star
        let s = r.state.read().await.clone();
        assert!(r.dice_input("这把 1153", &s, false, g).await);
        let after_turn = r.state.read().await.dice.clone().unwrap();
        assert_eq!(after_turn.board.faces, "1153");
        assert_eq!(after_turn.board.bank, None);
        assert_eq!(after_turn.board.laurel, None);
        assert_eq!(after_turn.board.star, None);
        assert_eq!(after_turn.board.enemy, Some(1200));
        assert_eq!(after_turn.board.mode, "normal");
        assert!(after_turn.board.settle);
        assert_eq!(after_turn.board.full_stop, Some(true));
        assert!(!after_turn.spoken.is_empty() && after_turn.spoken.chars().count() <= 28);

        // Give bank=500, then reroll ("重投 15"): keeps rules/bank/enemy/own, clears faces/outside/laurel/star
        {
            let mut s = r.state.write().await;
            let d = s.dice.as_mut().unwrap();
            d.board.bank = Some(500);
            d.board.laurel = Some(1);
        }
        let s = r.state.read().await.clone();
        assert!(r.dice_input("重投 15", &s, false, g).await);
        let after_reroll = r.state.read().await.dice.clone().unwrap();
        assert_eq!(after_reroll.board.faces, "15");
        assert_eq!(after_reroll.board.bank, Some(500));
        assert_eq!(after_reroll.board.laurel, None);
        assert_eq!(after_reroll.board.enemy, Some(1200));

        // New match ("新开一局"): resets to Board::default()
        let s = r.state.read().await.clone();
        assert!(r.dice_input("新开一局", &s, false, g).await);
        let after_reset = r.state.read().await.dice.clone().unwrap();
        assert!(after_reset.board.faces.is_empty());
        assert_eq!(after_reset.board.bank, None);
        assert_eq!(after_reset.board.enemy, None);
        assert!(!after_reset.board.settle);
        assert_eq!(after_reset.board.full_stop, None);
    }
    #[test]
    fn wave25_boundaries_and_preview_merge() {
        // 1. Ideographic comma (顿号) inside spoken digits + classifier phrases
        let p1 = parse("鸣潮普通骰 1、1、5、3", Board::default(), true);
        assert_eq!(p1.faces, "1153");
        let p2 = parse("鸣潮普通骰 552344、一颗偏心骰", Board::default(), true);
        assert_eq!(p2.faces, "552344");
        assert_eq!(p2.mode, "unknown");
        let p3 = parse("鸣潮普通骰 1、5、一颗偏心骰", Board::default(), true);
        assert_eq!(p3.faces, "15");
        assert_eq!(p3.mode, "unknown");

        // 2. Spoken "这把 1153" with screen+wuwa does not force capture
        assert!(!should_capture_dice(true, true, "这把 1153", "1153"));
        assert!(should_capture_dice(true, true, "这把怎么选", ""));
        assert!(should_capture_dice(true, true, "看屏 1153", "1153"));

        // 3. Preview sticky merge preserves rules/enemy/own while clearing laurel/star
        let prev = Board {
            faces: "15".into(),
            bank: Some(300),
            enemy: Some(900),
            own: Some(600),
            mode: "normal".into(),
            laurel: Some(1),
            star: None,
            weights: vec![1, 1, 1, 1, 1, 1],
            settle: true,
            full_stop: Some(true),
            disabled: false,
            ..Default::default()
        };
        let ocr_empty = Board::default();
        assert!(preview_is_empty(&ocr_empty));
        let ocr_frame = Board {
            faces: "123456".into(),
            bank: Some(500),
            outside: Some(0),
            mode: "unknown".into(),
            ..Default::default()
        };
        let merged = merge_preview_board(ocr_frame, &prev);
        assert_eq!(merged.faces, "123456");
        assert_eq!(merged.bank, Some(500));
        assert_eq!(merged.outside, Some(0));
        assert_eq!(merged.enemy, Some(900));
        assert_eq!(merged.own, Some(600));
        assert_eq!(merged.mode, "normal");
        assert!(merged.settle);
        assert_eq!(merged.full_stop, Some(true));
        assert_eq!(merged.laurel, None);
        assert_eq!(merged.star, None);

        // 4. Preview spoken UTF-8 char length handles 5-dice and 6-dice straights + no-combo + empty
        let (_, sp5) = preview_output(&merged);
        assert_eq!(sp5, "看到123456，先参考选第2、3、4、5、6颗，不对喊我改");
        let six_non_lethal = Board {
            bank: Some(500),
            enemy: Some(9000),
            settle: true,
            full_stop: Some(true),
            ..board("123456")
        };
        let (_, sp6) = preview_output(&six_non_lethal);
        assert_eq!(sp6, "看到123456，先参考选第1、2、3、4、5、6颗，不对喊我改");
        let (_, sp_none) = preview_output(&board("2346"));
        assert_eq!(sp_none, "看到2346，没找到基础组合，不对喊我改");
        let (_, sp_empty) = preview_output(&Board::default());
        assert_eq!(sp_empty, "没看清点数，直接报给我或看界面核对");

        // 4b. Full-select blocked settle names concrete die slot instead of vague "选备选"
        let full_blocked = Board {
            bank: Some(30_000),
            enemy: Some(50_000),
            settle: true,
            full_stop: Some(false),
            ..board("15")
        };
        let (_, sp_fb) = solve_with_spoken(&full_blocked).unwrap();
        assert_eq!(sp_fb, "全选不能停，只选第1颗直接结算");
        assert!(!sp_fb.contains("备选"), "{sp_fb}");
    }
    #[test]
    fn laurel_and_star_voice_slots() {
        let a = parse("鸣潮普通骰 552344，桂冠在第1颗", Board::default(), true);
        assert_eq!(
            (a.faces.as_str(), a.mode.as_str(), a.laurel),
            ("552344", "normal", Some(1))
        );
        let b = parse("鸣潮普通骰 1153，第2颗是星痕", Board::default(), true);
        assert_eq!(
            (b.faces.as_str(), b.mode.as_str(), b.star),
            ("1153", "normal", Some(2))
        );
        let c = parse("鸣潮普通骰 552344，有桂冠", Board::default(), true);
        assert_eq!(
            (c.faces.as_str(), c.mode.as_str(), c.laurel),
            ("552344", "unknown", None)
        );
        let d = parse(
            "鸣潮普通骰 1153，有星痕，可结算无减伤",
            Board::default(),
            true,
        );
        assert_eq!(
            (d.faces.as_str(), d.mode.as_str(), d.star, d.settle),
            ("1153", "unknown", None, false)
        );
    }
    #[test]
    fn no_vague_spoken_and_single_source_consistency() {
        let cases = vec![
            board("1153"),
            board("2346"),
            Board {
                bank: Some(500),
                enemy: Some(750),
                settle: true,
                ..board("1153")
            },
            Board {
                bank: Some(500),
                enemy: Some(750),
                settle: false,
                ..board("1153")
            },
            Board {
                bank: Some(1400),
                enemy: Some(1550),
                settle: true,
                full_stop: None,
                ..board("15")
            },
            Board {
                bank: Some(1400),
                enemy: Some(1550),
                settle: true,
                full_stop: Some(false),
                ..board("15")
            },
            Board {
                bank: Some(30_000),
                enemy: Some(50_000),
                settle: true,
                full_stop: Some(false),
                ..board("15")
            },
            Board {
                bank: Some(30_000),
                enemy: Some(50_000),
                settle: true,
                full_stop: None,
                ..board("15")
            },
            Board {
                bank: Some(5000),
                enemy: Some(5150),
                settle: true,
                full_stop: Some(false),
                ..board("15")
            },
            Board {
                bank: Some(600),
                enemy: Some(3000),
                own: Some(250),
                settle: true,
                ..board("12346")
            },
            Board {
                mode: "unknown".into(),
                bank: Some(1400),
                enemy: Some(1500),
                settle: true,
                ..board("15")
            },
            Board {
                mode: "pairs".into(),
                ..board("222115")
            },
            Board {
                mode: "pairs".into(),
                ..board("123456")
            },
            Board {
                mode: "rock".into(),
                ..board("2222")
            },
            Board {
                mode: "fire".into(),
                bank: Some(0),
                enemy: Some(50),
                settle: true,
                ..board("15")
            },
            Board {
                star: Some(1),
                ..board("122")
            },
        ];
        for b in cases {
            let (d, text, spoken) = solve_decision(&b).unwrap();
            assert!(!spoken.is_empty() && !spoken.contains('\n'), "{spoken}");
            assert!(!spoken.contains("选备选") && !spoken.contains("备选"), "vague spoken: {spoken}");
            if spoken.contains("拿下") || spoken.contains("斩杀") {
                assert!(
                    d.known
                        && d.bank.is_some()
                        && d.enemy.is_some()
                        && d.settle
                        && (d.pick_mask != d.full_mask || d.full_stop == Some(true)),
                    "unconfirmed lethal spoken: {spoken} | text={text}"
                );
            }
            if text.contains("建议结算") || text.contains("直接结算") {
                assert!(
                    !spoken.contains("接着重投"),
                    "text/spoken mismatch: text={text} | spoken={spoken}"
                );
            }
        }
    }
    #[test]
    fn high_score_endgame_enemy_cap_and_low_hp_guard() {
        // 1. Overkill cap: 700 + 100 = 800 vs enemy 850 -> uncapped 4-die EV is 817.7 > 800,
        // but enemy-capped EV is 716.2 < 800 -> STOP instead of risking 15.74% bust for at most +50.
        let near_kill = Board {
            bank: Some(700),
            enemy: Some(850),
            settle: true,
            ..board("12346")
        };
        let (t_stop, sp_stop) = solve_with_spoken(&near_kill).unwrap();
        assert!(t_stop.contains("按敌血封顶有效均分") && t_stop.contains("建议结算"), "{t_stop}");
        assert_eq!(sp_stop, "选第1颗，建议结算");

        // Control: same faces & bank (700), but high enemy HP (5000) -> full 4-die upside EV 817.7 > 800 -> REROLL.
        let far_enemy = Board {
            enemy: Some(5000),
            ..near_kill
        };
        let (t_roll, sp_roll) = solve_with_spoken(&far_enemy).unwrap();
        assert!(t_roll.contains("追求均分可重投"), "{t_roll}");
        assert_eq!(sp_roll, "选第1颗，接着重投");

        // 2. Blocked full-select endgame: 5000 + 150 vs enemy 5150, full_stop=false -> partial stop 5100 > capped 6-die EV 5030.8.
        let blocked_high = Board {
            bank: Some(5000),
            enemy: Some(5150),
            settle: true,
            full_stop: Some(false),
            ..board("15")
        };
        let (t_bh, sp_bh) = solve_with_spoken(&blocked_high).unwrap();
        assert!(t_bh.contains("全选后无法结算") && t_bh.contains("改选第1颗直接结算"), "{t_bh}");
        assert_eq!(sp_bh, "全选不能停，只选第1颗直接结算更稳");

        // Control: 1400 + 150 vs enemy 1550, full_stop=false -> capped 6-die EV 1514.1 > partial stop 1500 -> reroll 1、2.
        let blocked_mid = Board {
            bank: Some(1400),
            enemy: Some(1550),
            ..blocked_high
        };
        let (_, sp_bm) = solve_with_spoken(&blocked_mid).unwrap();
        assert_eq!(sp_bm, "全选不能停，选第1、2颗接着重投");

        // 3. Low own HP guard: bank 500, faces 12346 (+100 -> 600), 4-die reroll EV ~649.1, bust 15.74%.
        // Healthy own HP (2000) -> reroll; critical own HP (250) -> conservative settle!
        let healthy = Board {
            bank: Some(500),
            enemy: Some(3000),
            own: Some(2000),
            settle: true,
            ..board("12346")
        };
        let (t_h, sp_h) = solve_with_spoken(&healthy).unwrap();
        assert!(t_h.contains("追求均分可重投"), "{t_h}");
        assert_eq!(sp_h, "选第1颗，接着重投");

        let low_hp = Board {
            own: Some(250),
            ..healthy
        };
        let (t_l, sp_l) = solve_with_spoken(&low_hp).unwrap();
        assert!(t_l.contains("我方血量偏低") && t_l.contains("稳妥结算"), "{t_l}");
        assert_eq!(sp_l, "血量偏低，选第1颗先稳妥结算");
    }
    #[test]
    fn exact_heterogeneous_pool_math_and_unquantified_guard() {
        let fair = [1, 1, 1, 1, 1, 1];
        let biased = [4, 1, 1, 1, 2, 1]; // heavy on 1 & 5
        let pool = [fair, fair, biased];
        let got = distribution_pool(&pool).unwrap();
        // Direct brute-force 6^3 enumeration check.
        let (mut total, mut bust, mut sum) = (0u64, 0u64, 0u64);
        for a in 1..=6u8 {
            for b in 1..=6u8 {
                for c in 1..=6u8 {
                    let w = fair[a as usize - 1] as u64
                        * fair[b as usize - 1] as u64
                        * biased[c as usize - 1] as u64;
                    let max = scores(&[a, b, c], "", None)
                        .into_iter()
                        .flatten()
                        .map(|v| v.0)
                        .max()
                        .unwrap();
                    total += w;
                    if max == 0 {
                        bust += w;
                    }
                    sum += w * max as u64;
                }
            }
        }
        assert_eq!((got.total, got.bust, got.sum), (total, bust, sum));
        assert!(distribution_pool(&[]).is_err());
        assert!(distribution_pool(&[[0; 6]]).is_err());
        assert!(distribution_pool(&[[101, 1, 1, 1, 1, 1]]).is_err());
    }
    #[test]
    fn pairs_concrete_positions_and_star_wildcard_spoken() {
        let (_, sp_st) = solve_with_spoken(&Board {
            mode: "pairs".into(),
            ..board("123456")
        })
        .unwrap();
        assert!(sp_st.contains("第1、2、3、4、5、6颗") && !sp_st.contains("拿下"), "{sp_st}");

        let (_, sp_pr) = solve_with_spoken(&Board {
            mode: "pairs".into(),
            ..board("2246")
        })
        .unwrap();
        assert!(sp_pr.contains("第1、2颗") && !sp_pr.contains("拿下"), "{sp_pr}");

        let (_, sp_sg) = solve_with_spoken(&Board {
            mode: "pairs".into(),
            ..board("1346")
        })
        .unwrap();
        assert!(sp_sg.contains("第1颗") && !sp_sg.contains("拿下"), "{sp_sg}");

        let (_, sp_star) = solve_with_spoken(&Board {
            star: Some(1),
            ..board("122")
        })
        .unwrap();
        assert!(sp_star.contains("选第1、2、3颗") && sp_star.contains("星痕按2点"), "{sp_star}");
    }
    #[tokio::test]
    async fn voice_edge_cases_reroll_turn_correction_expired_and_conflicts() {
        // 1. Classifier stripping on 剩3颗 / 还剩 / 重投3颗
        assert_eq!(parse("剩3颗 115", Board::default(), true).faces, "115");
        assert_eq!(parse("还剩 115", Board::default(), true).faces, "115");
        assert_eq!(parse("重投3颗 115", Board::default(), true).faces, "115");

        let r = JarvisRuntime::new_synthetic();
        let g = r.speech_generation.load(Ordering::SeqCst);

        // 2. Guide must NOT hijack live dice turn mentioning "徽记禁效"
        let s = r.state.read().await.clone();
        assert!(r.dice_input("鸣潮方块对决 2222，深岩徽记禁效", &s, false, g).await);
        let d_rock = r.state.read().await.dice.clone().unwrap();
        assert!(d_rock.board.disabled && d_rock.board.mode == "rock", "{:?}", d_rock.board);
        assert!(d_rock.text.contains("+400 分"), "{}", d_rock.text);

        // 3. Active match: "这把重投 15" preserves bank; "下一把 1153" clears bank/laurel/star; follow-ups work
        let s = r.state.read().await.clone();
        assert!(
            r.dice_input(
                "鸣潮普通骰 1153，已攒500，对手血量1500，可结算无减伤，桂冠在第1颗",
                &s,
                false,
                g
            )
            .await
        );
        let s = r.state.read().await.clone();
        assert!(r.dice_input("这把重投 15", &s, false, g).await);
        let after_rr = r.state.read().await.dice.clone().unwrap();
        assert_eq!((after_rr.board.faces.as_str(), after_rr.board.bank, after_rr.board.laurel), ("15", Some(500), None));

        // Follow-up rule updates without repeating faces
        let s = r.state.read().await.clone();
        assert!(r.dice_input("不可结算", &s, false, g).await);
        let after_ns = r.state.read().await.dice.clone().unwrap();
        assert!(!after_ns.board.settle && !after_ns.spoken.contains("拿下"));

        // Out-of-range slot correction does NOT wipe board silently or claim success
        let s = r.state.read().await.clone();
        assert!(r.dice_input("第5颗改成5", &s, false, g).await);
        let qa_bad = r.state.read().await.recent_qa.first().unwrap().answer.clone();
        assert!(qa_bad.contains("只有 2 颗") && qa_bad.contains("改不了第 5 颗"), "{qa_bad}");

        // "下一把 1153" clears bank while preserving mode/enemy
        let s = r.state.read().await.clone();
        assert!(r.dice_input("下一把 1153", &s, false, g).await);
        let after_nt = r.state.read().await.dice.clone().unwrap();
        assert_eq!(
            (after_nt.board.faces.as_str(), after_nt.board.bank, after_nt.board.enemy),
            ("1153", None, Some(1500))
        );

        // Star slot auto-cleared when face 1 is corrected to 5
        let s = r.state.read().await.clone();
        assert!(r.dice_input("第2颗是星痕", &s, false, g).await);
        assert_eq!(r.state.read().await.dice.clone().unwrap().board.star, Some(2));
        let s = r.state.read().await.clone();
        assert!(r.dice_input("第2颗改成5", &s, false, g).await);
        let after_fix = r.state.read().await.dice.clone().unwrap();
        assert_eq!((after_fix.board.faces.as_str(), after_fix.board.star), ("1553", None));

        // 4. Conflicting utterances never overwrite board with opposite command
        for conflict_q in [
            "鸣潮普通骰 15，已攒1400，对手1550，全选后不能结算，全选后可结算",
            "鸣潮普通骰 15，已攒1400，对手1500，可结算无减伤，有减伤",
            "鸣潮方块对决 2222，聚响禁效，但还有深岩",
            "鸣潮普通骰 1153，桂冠在第1颗，星痕在第2颗",
        ] {
            let s = r.state.read().await.clone();
            assert!(r.dice_input(conflict_q, &s, false, g).await);
            let ans = r.state.read().await.recent_qa.first().unwrap().answer.clone();
            assert!(ans.contains("条件冲突"), "{conflict_q} => {ans}");
        }

        // 5. Expired (>90s) context: follow-up refuses stale state; new faces start clean without leaking stale settle/enemy
        {
            let mut st = r.state.write().await;
            let d = st.dice.as_mut().unwrap();
            d.at = now_epoch_ms().saturating_sub(120_000);
            d.board.settle = true;
            d.board.enemy = Some(1500);
        }
        let s = r.state.read().await.clone();
        assert!(r.dice_input("第2颗改成1", &s, false, g).await);
        let expired_ans = r.state.read().await.recent_qa.first().unwrap().answer.clone();
        assert!(expired_ans.contains("超过 90 秒过期"), "{expired_ans}");

        let s = r.state.read().await.clone();
        assert!(r.dice_input("这把 15", &s, false, g).await);
        let fresh_after_exp = r.state.read().await.dice.clone().unwrap();
        assert_eq!(
            (
                fresh_after_exp.board.faces.as_str(),
                fresh_after_exp.board.enemy,
                fresh_after_exp.board.settle
            ),
            ("15", None, false)
        );
    }
    #[tokio::test]
    async fn integrated_auto_defaults_voice_override_and_single_source_strategy() {
        // 1. Persisted default turns on auto WuWa dice guidance automatically.
        assert!(PersonaConfig::default().auto_wuwa_dice_enabled);

        // 2. Single-source auto_advice supports low-HP guard, near-enemy cap, and full_stop=false partial stop.
        let low_hp_board = Board {
            faces: "12346".into(),
            bank: Some(300),
            enemy: Some(3000),
            own: Some(250),
            mode: "unknown".into(),
            ..Default::default()
        };
        assert_eq!(strategy::auto_advice(&low_hp_board), "按基础分，选第一颗，能停就收");

        let blocked_partial = Board {
            faces: "15".into(),
            bank: Some(5000),
            enemy: Some(5150),
            full_stop: Some(false),
            mode: "unknown".into(),
            ..Default::default()
        };
        assert_eq!(strategy::auto_advice(&blocked_partial), "按基础分，选第一颗，能停就收");

        // 3. Voice rule override merges into active auto-watch session and resets on "新开一局".
        let rt = JarvisRuntime::new_synthetic();
        let g = rt.speech_generation.load(Ordering::SeqCst);
        let _ = rt.handle_command(CoreCommand::DiceAuto(true)).await.unwrap();
        let s = rt.state.read().await.clone();
        assert!(rt.dice_input("全选后不能结算", &s, false, g).await);
        let ov = rt.dice_auto.snapshot_voice_override().expect("voice override stored");
        assert_eq!(ov.full_stop, Some(false));

        let s = rt.state.read().await.clone();
        assert!(rt.dice_input("新开一局", &s, false, g).await);
        assert!(rt.dice_auto.snapshot_voice_override().is_none());
    }
}
