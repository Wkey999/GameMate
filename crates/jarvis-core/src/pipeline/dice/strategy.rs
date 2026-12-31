//! Single-source tactical decision engine for Wuthering Waves 4.0 Cube Duel ("方块对决·命运博弈").
//!
//! Design invariants:
//! 1. Positions are preserved throughout: every selection is an exact bitmask over left-to-right slots.
//! 2. Text (`render_text`) and spoken cue (`render_spoken`) are always rendered from the SAME `Decision`,
//!    so they never disagree on die positions, settle vs reroll direction, or lethal confirmation.
//! 3. Spoken cues never use vague placeholders like "选备选"; they always state concrete slot numbers
//!    and exact actions, and ask at most one missing condition when needed.
//! 4. Probability & EV math is exact over unordered outcomes; when enemy HP is known and settle is
//!    confirmed, next-roll value is capped at enemy HP so overkill never causes reckless endgame rerolls.
//! 5. No invented emblem effects, no fabricated win-rates, and no probability estimates for unquantified
//!    mixed dice pools.

use super::Board;
use std::collections::BTreeSet;
use std::sync::OnceLock;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Distribution {
    pub total: u64,
    pub bust: u64,
    pub sum: u64,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct RiskEval {
    pub reroll_count: usize,
    pub bust_pct: f64,
    /// Uncapped one-step-then-stop expected turn score.
    pub ev_raw: f64,
    /// Effective expected damage capped at enemy HP when enemy HP is known.
    pub ev_effective: f64,
}

#[derive(Debug, Clone)]
pub(super) struct PairsSummary {
    pub straight_masks: Vec<(usize, u32)>,
    pub pair_masks: Vec<usize>,
    pub single_masks: Vec<(usize, u32)>,
}

#[derive(Debug, Clone)]
pub(super) enum DecisionKind {
    Pairs(PairsSummary),
    NoCombo {
        known: bool,
    },
    FireUnder500,
    UnknownRef,
    LethalSettle,
    LethalConditional,
    LethalFullBlocked {
        reroll_mask: usize,
        reroll_risk: Option<RiskEval>,
        /// True when a legal partial settle outperforms forced reroll (e.g. high-score endgame).
        prefer_partial_stop: bool,
        low_hp_guard: bool,
    },
    SpecialEffect,
    NeedBank {
        pick_risk: RiskEval,
    },
    NormalCompare {
        reroll_mask: usize,
        reroll_risk: RiskEval,
        outcome: CompareOutcome,
        low_hp_guard: bool,
        /// When full-select stop ability is unknown, whether partial settle beats reroll EV.
        partial_beats_reroll: bool,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompareOutcome {
    /// Confirmed full-select cannot stop, and legal partial settle is better (or protected by low HP).
    FullBlockedUsePartialStop,
    /// Confirmed full-select cannot stop, and rerolling is better (or no legal partial exists).
    FullBlockedReroll,
    /// Cannot assume settle is allowed yet.
    NeedSettleConfirm,
    /// Rerolling `reroll_mask` has higher effective value than stopping.
    Reroll,
    /// Stopping on `pick` (which is full-select with unknown `full_stop`) is best if settle button works.
    StopIfFullAllowed,
    /// Stopping on `pick` is legally confirmed and optimal.
    StopNow,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(test), allow(dead_code))]
pub(super) struct Decision {
    pub mode: String,
    pub known: bool,
    pub disabled: bool,
    pub settle: bool,
    pub full_stop: Option<bool>,
    pub has_weights: bool,
    pub faces: Vec<u8>,
    pub outside: Option<u32>,
    pub bank: Option<u32>,
    pub enemy: Option<u32>,
    pub star: Option<u32>,
    pub full_mask: usize,
    pub pick_mask: usize,
    pub partial_mask: Option<usize>,
    pub six_die_bust_pct: Option<f64>,
    pub best: [Option<(u32, usize)>; 64],
    pub wildcard: [u8; 64],
    pub kind: DecisionKind,
}

impl Decision {
    pub(super) fn gain(&self, m: usize) -> u32 {
        self.best[m].map_or(0, |v| v.0)
    }

    pub(super) fn bank_val(&self) -> u32 {
        self.bank.unwrap_or(0)
    }

    pub(super) fn total_score(&self, m: usize) -> u32 {
        self.bank_val().saturating_add(self.gain(m))
    }

    pub(super) fn describe_mask(&self, m: usize) -> String {
        let partition = if let Some(i) = self.star {
            let mut trial = self.faces.clone();
            trial[i as usize - 1] = self.wildcard[m];
            scores(&trial, &self.mode, None)
        } else {
            self.best
        };
        let mut parts = vec![];
        let mut rest = m;
        while rest != 0 {
            let g = partition[rest].unwrap().1;
            parts.push(format!("第{}颗", positions(g)));
            rest ^= g;
        }
        parts.reverse();
        let star = if self.wildcard[m] == 1 {
            String::new()
        } else {
            format!("（星痕按{}点）", self.wildcard[m])
        };
        format!("选{}{star}，+{} 分", parts.join(" + "), self.gain(m))
    }

    /// Concise primary mask for preview / external callers without string-splitting `text`.
    pub(super) fn preview_pick_positions(&self) -> Option<String> {
        match &self.kind {
            DecisionKind::NoCombo { .. } => None,
            DecisionKind::Pairs(p) => p
                .straight_masks
                .first()
                .map(|(m, _)| positions(*m))
                .or_else(|| p.pair_masks.first().map(|m| positions(*m)))
                .or_else(|| p.single_masks.first().map(|(m, _)| positions(*m))),
            _ if self.pick_mask != 0 => Some(positions(self.pick_mask)),
            _ => None,
        }
    }
}

pub(super) fn group(f: &[u8], mask: usize, mode: &str) -> u32 {
    let n = mask.count_ones();
    let mut count = [0; 7];
    for (i, &v) in f.iter().enumerate() {
        if mask >> i & 1 == 1 {
            count[v as usize] += 1u32;
        }
    }
    let p = count.iter().position(|&x| x != 0).unwrap() as u32;
    let base = match n {
        1 if p == 1 => 100,
        1 if p == 5 => 50,
        3..=6 if count[p as usize] == n => (if p == 1 { 1000 } else { 100 * p }) << (n - 3),
        6 if count.iter().filter(|&&x| x == 2).count() == 3 => 1000,
        5 | 6 if p + n <= 7 && (p..p + n).all(|i| count[i as usize] == 1) => match (p, n) {
            (_, 6) => 1500,
            (1, _) => 500,
            _ => 750,
        },
        _ => 0,
    };
    match mode {
        "rock" | "rock1" | "rock2" if n == 1 => base * 3 / 2,
        "rock" | "rock2" if n >= 4 => base * 6 / 5,
        "balance" if n == 1 => base * 2,
        "balance" => base / 2,
        "pearl" if n >= 5 && count.iter().all(|&x| x <= 1) && base != 0 => base + 150,
        _ => base,
    }
}

pub(super) fn scores(f: &[u8], mode: &str, laurel: Option<u32>) -> [Option<(u32, usize)>; 64] {
    let mut best = [None; 64];
    best[0] = Some((0, 0));
    let mut value = [0; 64];
    for m in 1..1 << f.len() {
        value[m] = group(f, m, mode);
        let mut g = m;
        while g > 0 {
            if value[g] > 0
                && let Some((rest, _)) = best[m ^ g]
            {
                let sum = rest + value[g];
                if best[m].is_none_or(|(old, _)| old < sum) {
                    best[m] = Some((sum, g));
                }
            }
            g = (g - 1) & m;
        }
    }
    if let Some(i) = laurel {
        let j = (i - 1) as usize;
        if !matches!(f[j], 1 | 5) {
            for (m, b) in best.iter_mut().enumerate() {
                if m >> j & 1 == 1
                    && let Some(v) = b
                {
                    v.0 += 100;
                }
            }
        }
    }
    best
}

pub(super) fn positions(m: usize) -> String {
    (0..6)
        .filter(|i| m >> i & 1 == 1)
        .map(|i| (i + 1).to_string())
        .collect::<Vec<_>>()
        .join("、")
}

/// Exact homogeneous-pool outcome distribution (`n` i.i.d. dice sharing 6-face weights `w`).
pub(super) fn distribution(n: usize, w: &[u32]) -> Distribution {
    fn visit(f: &mut [u8], i: usize, start: u8, w: &[u32], mass: u64, d: &mut Distribution) {
        if i < f.len() {
            for v in start..=6 {
                f[i] = v;
                visit(f, i + 1, v, w, mass * w[v as usize - 1] as u64, d);
            }
            return;
        }
        let fact = [1, 1, 2, 6, 24, 120, 720];
        let mut freq = [0; 7];
        for &v in f.iter() {
            freq[v as usize] += 1;
        }
        let weight = mass * fact[f.len()] / freq.iter().map(|&x| fact[x]).product::<u64>();
        let max = scores(f, "", None)
            .into_iter()
            .flatten()
            .map(|v| v.0)
            .max()
            .unwrap();
        d.total += weight;
        if max == 0 {
            d.bust += weight;
        }
        d.sum += weight * max as u64;
    }
    let mut d = Distribution::default();
    visit(&mut vec![0; n], 0, 1, w, 1, &mut d);
    d
}

/// Exact heterogeneous-pool outcome distribution when each die's 6-face weight profile is explicitly known.
/// Groups identical weight profiles to keep evaluation fast while remaining 100% exact.
#[allow(dead_code)]
pub(super) fn distribution_pool(per_die_weights: &[[u32; 6]]) -> Result<Distribution, &'static str> {
    if !(1..=6).contains(&per_die_weights.len()) {
        return Err("混合权重池须为 1–6 颗骰子");
    }
    for w in per_die_weights {
        if w.iter().any(|&v| v > 100) || !w.iter().any(|&v| v > 0) {
            return Err("每颗骰子须提供六个 0–100 且非全零的整数权重");
        }
    }
    // Group identical weight profiles to collapse symmetric permutations.
    let mut groups: Vec<([u32; 6], usize)> = Vec::new();
    for &w in per_die_weights {
        if let Some((_, cnt)) = groups.iter_mut().find(|(gw, _)| *gw == w) {
            *cnt += 1;
        } else {
            groups.push((w, 1));
        }
    }
    if groups.len() == 1 {
        return Ok(distribution(groups[0].1, &groups[0].0));
    }

    fn visit_groups(
        groups: &[([u32; 6], usize)],
        g_idx: usize,
        in_group: usize,
        start_face: u8,
        group_freq: &mut [usize; 7],
        faces: &mut Vec<u8>,
        mass: u64,
        d: &mut Distribution,
    ) {
        let fact = [1u64, 1, 2, 6, 24, 120, 720];
        if g_idx == groups.len() {
            let max = scores(faces, "", None)
                .into_iter()
                .flatten()
                .map(|v| v.0)
                .max()
                .unwrap();
            d.total += mass;
            if max == 0 {
                d.bust += mass;
            }
            d.sum += mass * max as u64;
            return;
        }
        let (w, cnt) = groups[g_idx];
        if in_group == cnt {
            let mult = fact[cnt] / group_freq.iter().map(|&x| fact[x]).product::<u64>();
            let mut next_freq = [0usize; 7];
            visit_groups(
                groups,
                g_idx + 1,
                0,
                1,
                &mut next_freq,
                faces,
                mass * mult,
                d,
            );
            return;
        }
        for v in start_face..=6 {
            let wv = w[v as usize - 1] as u64;
            if wv == 0 {
                continue;
            }
            faces.push(v);
            group_freq[v as usize] += 1;
            visit_groups(
                groups,
                g_idx,
                in_group + 1,
                v,
                group_freq,
                faces,
                mass * wv,
                d,
            );
            group_freq[v as usize] -= 1;
            faces.pop();
        }
    }

    let mut d = Distribution::default();
    let mut faces = Vec::with_capacity(per_die_weights.len());
    let mut group_freq = [0usize; 7];
    visit_groups(&groups, 0, 0, 1, &mut group_freq, &mut faces, 1, &mut d);
    Ok(d)
}

/// Exact enemy-HP-capped one-step expected effective damage (overkill beyond `enemy_hp` yields 0 extra value).
fn capped_one_step_ev(n: usize, w: &[u32], bank_after_pick: u32, enemy_hp: u32) -> f64 {
    fn visit(
        f: &mut [u8],
        i: usize,
        start: u8,
        w: &[u32],
        mass: u64,
        bank_after_pick: u64,
        enemy_hp: u64,
        total: &mut u64,
        eff_sum: &mut u64,
    ) {
        if i < f.len() {
            for v in start..=6 {
                let wv = w[v as usize - 1] as u64;
                if wv == 0 {
                    continue;
                }
                f[i] = v;
                visit(
                    f,
                    i + 1,
                    v,
                    w,
                    mass * wv,
                    bank_after_pick,
                    enemy_hp,
                    total,
                    eff_sum,
                );
            }
            return;
        }
        let fact = [1u64, 1, 2, 6, 24, 120, 720];
        let mut freq = [0usize; 7];
        for &v in f.iter() {
            freq[v as usize] += 1;
        }
        let weight = mass * fact[f.len()] / freq.iter().map(|&x| fact[x]).product::<u64>();
        let max = scores(f, "", None)
            .into_iter()
            .flatten()
            .map(|v| v.0)
            .max()
            .unwrap() as u64;
        *total += weight;
        if max > 0 {
            let eff = (bank_after_pick + max).min(enemy_hp);
            *eff_sum += weight * eff;
        }
    }
    let mut total = 0u64;
    let mut eff_sum = 0u64;
    visit(
        &mut vec![0; n],
        0,
        1,
        w,
        1,
        bank_after_pick as u64,
        enemy_hp as u64,
        &mut total,
        &mut eff_sum,
    );
    if total == 0 {
        0.0
    } else {
        eff_sum as f64 / total as f64
    }
}

/// Conservative low-HP risk guard: when own HP is low and we already hold meaningful banked score,
/// avoid risking a high-bust reroll for a slim EV edge.
fn should_guard_low_hp(own: Option<u32>, stop_score: u32, reroll_risk: RiskEval) -> bool {
    let Some(hp) = own else {
        return false;
    };
    if stop_score < 300 {
        return false;
    }
    let stop = stop_score as f64;
    if hp <= 300 {
        reroll_risk.bust_pct >= 10.0 && reroll_risk.ev_effective <= stop * 1.25
    } else if hp <= 500 {
        reroll_risk.bust_pct >= 15.0 && reroll_risk.ev_effective <= stop * 1.15
    } else {
        false
    }
}

pub(super) fn evaluate_board(b: &Board) -> Result<Decision, &'static str> {
    let f_bytes: Vec<_> = b.faces.bytes().filter(|v| !b" ,".contains(v)).collect();
    if b.faces.len() > 30
        || !(1..=6).contains(&f_bytes.len())
        || !f_bytes.iter().all(|v| b"123456".contains(v))
    {
        return Err("按从左到右输入 1–6 颗，每颗 1–6 点");
    }
    let f: Vec<u8> = f_bytes.into_iter().map(|v| v - 48).collect();
    if b.outside.is_some_and(|x| x as usize != 6 - f.len())
        || [b.bank, b.enemy, b.own]
            .into_iter()
            .flatten()
            .any(|v| v > 999999)
        || b.enemy == Some(0)
        || b.own == Some(0)
    {
        return Err("请检查血量、累分与场外数，场内外合计六颗");
    }
    if b.laurel.is_some_and(|i| i == 0 || i as usize > f.len())
        || !matches!(
            b.mode.as_str(),
            "" | "normal"
                | "rock"
                | "balance"
                | "pearl"
                | "pairs"
                | "unknown"
                | "rock1"
                | "rock2"
                | "fire"
                | "copy"
        )
    {
        return Err("请核对效果和特殊方块位置");
    }
    if !b.weights.is_empty()
        && (b.weights.len() != 6
            || b.weights.iter().any(|v| *v > 100)
            || !b.weights.iter().any(|v| *v > 0))
    {
        return Err("请填写六个 0–100 的整数权重，不能全零");
    }
    if b.disabled && !matches!(b.mode.as_str(), "rock" | "rock1" | "rock2" | "pairs") {
        return Err("仅深岩或聚响徽记支持禁用，请核对规则");
    }
    if (b.laurel.is_some() || b.star.is_some())
        && (b.mode != "normal" || b.star.is_some() && b.laurel.is_some())
        || b.star
            .is_some_and(|i| i == 0 || i as usize > f.len() || f[i as usize - 1] != 1)
    {
        return Err("请核对特殊位置。星痕仅限首次投出1，复合效果请先按待确认核对");
    }

    let mode = if b.disabled {
        "normal"
    } else {
        b.mode.as_str()
    };
    let full = (1 << f.len()) - 1;
    let known = matches!(
        mode,
        "normal" | "rock" | "balance" | "pearl" | "rock1" | "rock2" | "copy" | "fire"
    );

    if mode == "pairs" {
        let mut pair_masks = vec![];
        let mut single_masks = vec![];
        let mut straight_masks = vec![];
        for m in 1usize..1 << f.len() {
            let n = m.count_ones();
            let value = group(&f, m, "normal");
            let same = f[m.trailing_zeros() as usize] == f[m.ilog2() as usize];
            if n == 2 && same {
                pair_masks.push(m);
            }
            if n == 1 && value > 0 {
                single_masks.push((m, value));
            }
            if n >= 5
                && value > 0
                && f.iter()
                    .enumerate()
                    .filter(|(i, _)| m >> i & 1 == 1)
                    .map(|(_, x)| *x)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == n as usize
            {
                straight_masks.push((m, value));
            }
        }
        straight_masks.sort_by_key(|&(m, v)| (std::cmp::Reverse(v), m));
        return Ok(Decision {
            mode: mode.into(),
            known: false,
            disabled: b.disabled,
            settle: b.settle,
            full_stop: b.full_stop,
            has_weights: !b.weights.is_empty(),
            faces: f,
            outside: b.outside,
            bank: b.bank,
            enemy: b.enemy,
            star: b.star,
            full_mask: full,
            pick_mask: 0,
            partial_mask: None,
            six_die_bust_pct: None,
            best: [None; 64],
            wildcard: [1; 64],
            kind: DecisionKind::Pairs(PairsSummary {
                straight_masks,
                pair_masks,
                single_masks,
            }),
        });
    }

    let mut best = scores(&f, mode, b.laurel);
    let mut wildcard = [1u8; 64];
    if let Some(i) = b.star {
        let mut trial = f.clone();
        for v in 2..=6 {
            trial[i as usize - 1] = v;
            for (m, candidate) in scores(&trial, mode, None).into_iter().enumerate() {
                if candidate.map(|x| x.0) > best[m].map(|x| x.0) {
                    best[m] = candidate;
                    wildcard[m] = v;
                }
            }
        }
    }

    let bank = b.bank.unwrap_or_default();
    let gain = |m: usize| best[m].unwrap().0;
    let damage = |m: usize| {
        if mode == "fire" && bank + gain(m) < 500 {
            0
        } else {
            bank + gain(m)
        }
    };
    let lethal = |m: usize| known && b.bank.is_some() && b.enemy.is_some_and(|hp| damage(m) >= hp);
    let allowed = || (1..=full).filter(|&m| best[m].is_some());
    let ordinary = |m: usize| !b.star.or(b.laurel).is_some_and(|i| m >> (i - 1) & 1 == 1);
    let partial = allowed()
        .filter(|&m| m != full)
        .max_by_key(|&m| (gain(m), ordinary(m), std::cmp::Reverse(m)));
    let Some(pick) = allowed().max_by_key(|&m| {
        (
            lethal(m),
            lethal(m) && m != full,
            std::cmp::Reverse(if lethal(m) { m.count_ones() } else { 0 }),
            gain(m),
            ordinary(m),
            std::cmp::Reverse(m),
        )
    }) else {
        return Ok(Decision {
            mode: mode.into(),
            known,
            disabled: b.disabled,
            settle: b.settle,
            full_stop: b.full_stop,
            has_weights: !b.weights.is_empty(),
            faces: f,
            outside: b.outside,
            bank: b.bank,
            enemy: b.enemy,
            star: b.star,
            full_mask: full,
            pick_mask: 0,
            partial_mask: None,
            six_die_bust_pct: None,
            best,
            wildcard,
            kind: DecisionKind::NoCombo { known },
        });
    };

    let normal_prob_ready = mode == "normal" && b.laurel.is_none() && b.star.is_none();
    let weights_slice: &[u32] = if b.weights.is_empty() {
        &[1; 6]
    } else {
        &b.weights
    };
    let ds = if normal_prob_ready {
        static FAIR: OnceLock<[Distribution; 7]> = OnceLock::new();
        let compute = || {
            let mut arr = [Distribution::default(); 7];
            for n in 1..=6 {
                arr[n] = distribution(n, weights_slice);
            }
            arr
        };
        Some(if b.weights.is_empty() {
            *FAIR.get_or_init(compute)
        } else {
            compute()
        })
    } else {
        None
    };
    let six_die_bust_pct = ds.map(|arr| 100.0 * arr[6].bust as f64 / arr[6].total as f64);

    let make = |kind: DecisionKind| Decision {
        mode: mode.into(),
        known,
        disabled: b.disabled,
        settle: b.settle,
        full_stop: b.full_stop,
        has_weights: !b.weights.is_empty(),
        faces: f.clone(),
        outside: b.outside,
        bank: b.bank,
        enemy: b.enemy,
        star: b.star,
        full_mask: full,
        pick_mask: pick,
        partial_mask: partial,
        six_die_bust_pct,
        best,
        wildcard,
        kind,
    };

    if mode == "fire" && b.bank.is_some() && damage(pick) == 0 {
        return Ok(make(DecisionKind::FireUnder500));
    }
    if !known {
        return Ok(make(DecisionKind::UnknownRef));
    }

    let eval_risk = |m: usize, ds_arr: &[Distribution; 7]| -> RiskEval {
        let n = if m == full {
            6
        } else {
            f.len() - m.count_ones() as usize
        };
        let d = ds_arr[n];
        let after = bank + gain(m);
        let ev_raw =
            (after as f64 * (d.total - d.bust) as f64 + d.sum as f64) / d.total as f64;
        let ev_effective = if let Some(hp) = b.enemy {
            capped_one_step_ev(n, weights_slice, after, hp)
        } else {
            ev_raw
        };
        RiskEval {
            reroll_count: n,
            bust_pct: 100.0 * d.bust as f64 / d.total as f64,
            ev_raw,
            ev_effective,
        }
    };

    if lethal(pick) {
        if pick == full && b.full_stop == Some(false) {
            // Full-select reaches enemy HP, but player confirmed full-select CANNOT settle.
            // Compare forced reroll (capped at enemy HP) against legal partial stop when computable.
            let (reroll_mask, reroll_risk, prefer_partial_stop, low_hp_guard) =
                if let Some(ds_arr) = ds {
                    let alt = allowed()
                        .max_by(|&x, &y| {
                            eval_risk(x, &ds_arr)
                                .ev_effective
                                .total_cmp(&eval_risk(y, &ds_arr).ev_effective)
                                .then_with(|| ordinary(x).cmp(&ordinary(y)))
                                .then_with(|| y.cmp(&x))
                        })
                        .unwrap();
                    let r = eval_risk(alt, &ds_arr);
                    let partial_score = partial.map(|m| bank + gain(m));
                    let guard = b.settle
                        && partial_score.is_some_and(|ps| should_guard_low_hp(b.own, ps, r));
                    let prefer_stop = b.settle
                        && partial_score
                            .is_some_and(|ps| ps as f64 >= r.ev_effective || guard);
                    (alt, Some(r), prefer_stop, guard)
                } else {
                    (pick, None, false, false)
                };
            return Ok(make(DecisionKind::LethalFullBlocked {
                reroll_mask,
                reroll_risk,
                prefer_partial_stop,
                low_hp_guard,
            }));
        }
        if !b.settle || (pick == full && b.full_stop.is_none()) {
            return Ok(make(DecisionKind::LethalConditional));
        }
        return Ok(make(DecisionKind::LethalSettle));
    }

    if !normal_prob_ready {
        return Ok(make(DecisionKind::SpecialEffect));
    }

    let ds_arr = ds.unwrap();
    if b.bank.is_none() {
        let pick_risk = eval_risk(pick, &ds_arr);
        return Ok(make(DecisionKind::NeedBank { pick_risk }));
    }

    let alt = allowed()
        .max_by(|&x, &y| {
            eval_risk(x, &ds_arr)
                .ev_effective
                .total_cmp(&eval_risk(y, &ds_arr).ev_effective)
                .then_with(|| ordinary(x).cmp(&ordinary(y)))
                .then_with(|| y.cmp(&x))
        })
        .unwrap();
    let reroll_risk = eval_risk(alt, &ds_arr);
    let pick_score = bank + gain(pick);
    let partial_score = partial.map(|m| bank + gain(m));
    let partial_beats_reroll = b.settle
        && partial_score.is_some_and(|ps| ps as f64 > reroll_risk.ev_effective);

    let (outcome, low_hp_guard) = if pick == full && b.full_stop == Some(false) {
        let guard =
            b.settle && partial_score.is_some_and(|ps| should_guard_low_hp(b.own, ps, reroll_risk));
        if b.settle && (partial_beats_reroll || guard) {
            (CompareOutcome::FullBlockedUsePartialStop, guard)
        } else {
            (CompareOutcome::FullBlockedReroll, false)
        }
    } else if !b.settle {
        (CompareOutcome::NeedSettleConfirm, false)
    } else if reroll_risk.ev_effective > pick_score as f64 {
        if should_guard_low_hp(b.own, pick_score, reroll_risk) {
            let stop_outcome = if pick == full && b.full_stop.is_none() {
                CompareOutcome::StopIfFullAllowed
            } else {
                CompareOutcome::StopNow
            };
            (stop_outcome, true)
        } else {
            (CompareOutcome::Reroll, false)
        }
    } else if pick == full && b.full_stop != Some(true) {
        (CompareOutcome::StopIfFullAllowed, false)
    } else {
        (CompareOutcome::StopNow, false)
    };

    Ok(make(DecisionKind::NormalCompare {
        reroll_mask: alt,
        reroll_risk,
        outcome,
        low_hp_guard,
        partial_beats_reroll,
    }))
}

pub(super) fn render_text(d: &Decision) -> String {
    match &d.kind {
        DecisionKind::Pairs(p) => {
            let mut hint = String::new();
            if !p.straight_masks.is_empty() {
                let s = p
                    .straight_masks
                    .iter()
                    .map(|(m, v)| format!("第{}颗 +{v}", positions(*m)))
                    .collect::<Vec<_>>()
                    .join(" 或 ");
                hint += &format!("顺子：{s}。");
            }
            if !p.single_masks.is_empty() {
                let s = p
                    .single_masks
                    .iter()
                    .map(|(m, v)| format!("第{}颗 +{v}", positions(*m)))
                    .collect::<Vec<_>>()
                    .join("，");
                hint += &format!("单块：{s}。");
            }
            let pairs = if p.pair_masks.is_empty() {
                "无".into()
            } else {
                p.pair_masks
                    .iter()
                    .map(|m| format!("第{}颗", positions(*m)))
                    .collect::<Vec<_>>()
                    .join("、")
            };
            format!(
                "{hint}聚响Ⅲ · 禁同点与三对，单1、5仍可计分。对子候选（不能重复选同一颗）：{pairs}。两组以上对子基础分 +10%，全对子另加 50。对子基础值请看局内预览，不判斩杀。"
            )
        }
        DecisionKind::NoCombo { known } => {
            if *known {
                "当前无合法组合，核对空掷与本回合清零。".into()
            } else {
                "基础规则无组合，请核对特殊效果。".into()
            }
        }
        DecisionKind::FireUnder500 => {
            format!(
                "{}。焚燃Ⅴ：不足500结算清零，优先续投。",
                d.describe_mask(d.pick_mask)
            )
        }
        DecisionKind::UnknownRef => {
            let mut base = d.describe_mask(d.pick_mask);
            if d.mode == "copy" {
                base.push_str("（按已复制的点数，连击后复制失效）");
            }
            format!(
                "基础参考 · {base}。请确认徽记、骰种、环境及对手限制，暂不判断风险与斩杀。"
            )
        }
        _ => render_known_text(d),
    }
}

fn render_known_text(d: &Decision) -> String {
    let mut text = d.describe_mask(d.pick_mask);
    if d.mode == "copy" {
        text.push_str("（按已复制的点数，连击后复制失效）");
    }
    if d.has_weights && d.mode == "normal" {
        text.push_str("（仅按全部骰子独立且权重相同估算，不适用混合池）");
    }
    if d.disabled {
        text.push_str("（徽记已禁用）");
    }
    if d.bank.is_some() {
        text += &format!("，累计 {} 分", d.total_score(d.pick_mask));
    }
    let is_lethal_kind = matches!(
        d.kind,
        DecisionKind::LethalSettle
            | DecisionKind::LethalConditional
            | DecisionKind::LethalFullBlocked { .. }
    );
    if d.pick_mask == d.full_mask {
        if d.outside.is_none() && d.faces.len() < 6 {
            text += &format!("。按场外{}颗估算，请确认已输全", 6 - d.faces.len());
        }
        text.push_str("。全选续投恢复六颗");
        if is_lethal_kind
            && let Some(bust_pct) = d.six_die_bust_pct
            && d.full_stop != Some(true)
        {
            text += &format!("，重投6颗空掷 {bust_pct:.2}%");
        }
        if d.mode == "rock" {
            text.push_str("，连击实际触发后另加450，未计入当前结算");
        }
        if d.full_stop != Some(true)
            && let Some(other) = d.partial_mask
        {
            text += &format!("。保留场内骰的备选：{}", d.describe_mask(other));
            if d.bank.is_some() {
                text += &format!("，累计{}分", d.total_score(other));
            }
        }
    }

    match &d.kind {
        DecisionKind::LethalSettle => format!("{text}。结算可斩杀。"),
        DecisionKind::LethalConditional => {
            format!("{text}。分数够了，若伤害等额且结算能点就收手。")
        }
        DecisionKind::LethalFullBlocked {
            reroll_mask,
            reroll_risk,
            prefer_partial_stop,
            low_hp_guard,
        } => {
            if *prefer_partial_stop
                && let Some(pm) = d.partial_mask
            {
                let note = if *low_hp_guard {
                    "我方血量偏低，"
                } else {
                    ""
                };
                let ev_note = reroll_risk.map_or(String::new(), |r| {
                    format!(
                        "（续投有效均分 {:.1}，低于先结算 {} 分）",
                        r.ev_effective,
                        d.total_score(pm)
                    )
                });
                format!(
                    "{text}。全选后无法结算，不能现在斩杀。{note}建议改选第{}颗直接结算{ev_note}。",
                    positions(pm)
                )
            } else {
                let alt_hint = if *reroll_mask != d.pick_mask {
                    format!("建议选第{}颗续投。", positions(*reroll_mask))
                } else {
                    "按界面续投。".into()
                };
                format!("{text}。全选后无法结算，不能现在斩杀，{alt_hint}")
            }
        }
        DecisionKind::SpecialEffect => {
            if d.pick_mask == d.full_mask && d.full_stop == Some(false) {
                text.push_str("。全选后不可结算");
            }
            if !d.settle {
                text.push_str("。请核对结算按钮与伤害修正，暂不判斩杀");
            }
            format!("{text}。仅计本次已知效果，下一投风险待核。")
        }
        DecisionKind::NeedBank { pick_risk } => {
            if d.pick_mask == d.full_mask && d.full_stop == Some(false) {
                text.push_str("。全选后不可结算");
            }
            if !d.settle {
                text.push_str("。请核对结算按钮与伤害修正，暂不判斩杀");
            }
            format!(
                "{text}。重投{}颗空掷 {:.2}%，补回合累分再比较结算。",
                pick_risk.reroll_count, pick_risk.bust_pct
            )
        }
        DecisionKind::NormalCompare {
            reroll_mask,
            reroll_risk,
            outcome,
            low_hp_guard,
            partial_beats_reroll,
        } => {
            if d.pick_mask == d.full_mask && d.full_stop == Some(false) {
                text.push_str("。全选后不可结算");
            }
            if !d.settle {
                text.push_str("。请核对结算按钮与伤害修正，暂不判斩杀");
            }
            let strategy = match outcome {
                CompareOutcome::FullBlockedUsePartialStop => {
                    let pm_desc = d
                        .partial_mask
                        .map(|pm| format!("第{}颗（{} 分）", positions(pm), d.total_score(pm)))
                        .unwrap_or_else(|| "备选".into());
                    if *low_hp_guard {
                        format!("全选无法结算，我方血量偏低，建议只选{pm_desc}直接结算")
                    } else {
                        format!("全选无法结算，只选{pm_desc}结算高于续投均分，建议直接结算")
                    }
                }
                CompareOutcome::FullBlockedReroll => "全选无法结算，比较备选与续投".into(),
                CompareOutcome::NeedSettleConfirm => "若允许停手再比较".into(),
                CompareOutcome::Reroll => "追求均分可重投".into(),
                CompareOutcome::StopIfFullAllowed => {
                    if *low_hp_guard {
                        "我方血量偏低，全选后若能停手建议先稳妥结算".into()
                    } else {
                        "全选后若能停手建议结算".into()
                    }
                }
                CompareOutcome::StopNow => {
                    if *low_hp_guard {
                        "我方血量偏低，建议先稳妥结算避开空掷风险".into()
                    } else {
                        "建议结算".into()
                    }
                }
            };
            let ev_label = if d.enemy.is_some()
                && (reroll_risk.ev_effective + 0.05) < reroll_risk.ev_raw
            {
                format!(
                    "再掷一次即停均分 {:.1}（按敌血封顶有效均分 {:.1}）",
                    reroll_risk.ev_raw, reroll_risk.ev_effective
                )
            } else {
                format!("再掷一次即停均分 {:.1}", reroll_risk.ev_raw)
            };
            let fallback = if d.pick_mask == d.full_mask
                && d.settle
                && d.full_stop.is_none()
                && *partial_beats_reroll
                && let Some(pm) = d.partial_mask
            {
                format!(
                    "全选若不能停手，按备选结算 {} 分也高于续投均分。",
                    d.total_score(pm)
                )
            } else {
                String::new()
            };
            format!(
                "本投选取 · {text}。\n续投方案 · {}，重投{}颗，空掷 {:.2}%，{ev_label}。{strategy}。{fallback}",
                d.describe_mask(*reroll_mask),
                reroll_risk.reroll_count,
                reroll_risk.bust_pct
            )
        }
        _ => text,
    }
}

/// Renders a short, eyes-free spoken cue from the exact same `Decision` as `render_text`.
/// Guarantees concrete slot positions (never vague "选备选") and strict lethal safety.
pub(super) fn render_spoken(d: &Decision) -> String {
    let pick_pos = positions(d.pick_mask);
    match &d.kind {
        DecisionKind::Pairs(p) => {
            if let Some((m, _)) = p.straight_masks.first() {
                format!("聚响顺子在第{}颗，核对预览再点", positions(*m))
            } else if let Some(first_pair) = p.pair_masks.first() {
                let extra = if p.pair_masks.len() > 1 { "等" } else { "" };
                format!(
                    "聚响对子在第{}颗{extra}，看预览再选",
                    positions(*first_pair)
                )
            } else if !p.single_masks.is_empty() {
                let sm = p.single_masks.iter().fold(0usize, |acc, (m, _)| acc | *m);
                format!("聚响无对子，单块第{}颗，核对再点", positions(sm))
            } else {
                "聚响暂无组合，核对画面或重投".into()
            }
        }
        DecisionKind::NoCombo { known } => {
            if *known {
                "没得分组合，核对是否空掷清零".into()
            } else {
                "基础没组合，先看界面特殊效果".into()
            }
        }
        DecisionKind::FireUnder500 => {
            format!("选第{pick_pos}颗，不满500会清零，先重投")
        }
        DecisionKind::UnknownRef => {
            format!("先参考选第{pick_pos}颗，特效先核对再点")
        }
        DecisionKind::LethalSettle => {
            format!("选第{pick_pos}颗，直接结算拿下")
        }
        DecisionKind::LethalConditional => {
            if d.pick_mask == d.full_mask && d.full_stop.is_none() && d.settle {
                if let Some(pm) = d.partial_mask {
                    format!(
                        "选第{pick_pos}颗能点结算就收手，不能停改第{}颗",
                        positions(pm)
                    )
                } else {
                    format!("选第{pick_pos}颗，能点结算就收手")
                }
            } else {
                format!("选第{pick_pos}颗，分数够了，能点结算就收手")
            }
        }
        DecisionKind::LethalFullBlocked {
            reroll_mask,
            prefer_partial_stop,
            low_hp_guard,
            ..
        } => {
            if *prefer_partial_stop
                && let Some(pm) = d.partial_mask
            {
                if *low_hp_guard {
                    format!("全选不能停且血量偏低，只选第{}颗直接结算", positions(pm))
                } else {
                    format!("全选不能停，只选第{}颗直接结算更稳", positions(pm))
                }
            } else {
                format!("全选不能停，选第{}颗接着重投", positions(*reroll_mask))
            }
        }
        DecisionKind::SpecialEffect => {
            let star_note = if d.wildcard[d.pick_mask] != 1 {
                format!("，星痕按{}点", d.wildcard[d.pick_mask])
            } else {
                String::new()
            };
            if d.mode == "rock" && d.pick_mask == d.full_mask {
                format!("选第{pick_pos}颗{star_note}，全选续投另加450")
            } else {
                format!("选第{pick_pos}颗{star_note}，特效请看界面核对")
            }
        }
        DecisionKind::NeedBank { .. } => {
            format!("选第{pick_pos}颗，报回合累分再定结算或重投")
        }
        DecisionKind::NormalCompare {
            reroll_mask,
            outcome,
            low_hp_guard,
            partial_beats_reroll,
            ..
        } => {
            let alt_pos = positions(*reroll_mask);
            match outcome {
                CompareOutcome::FullBlockedUsePartialStop => {
                    if let Some(pm) = d.partial_mask {
                        if *low_hp_guard {
                            format!("全选不能停且血量偏低，只选第{}颗结算", positions(pm))
                        } else {
                            format!("全选不能停，只选第{}颗直接结算", positions(pm))
                        }
                    } else {
                        format!("全选不能停，选第{alt_pos}颗接着重投")
                    }
                }
                CompareOutcome::FullBlockedReroll => {
                    format!("全选不能停，选第{alt_pos}颗接着重投")
                }
                CompareOutcome::NeedSettleConfirm => {
                    format!("选第{pick_pos}颗，先确认能否结算")
                }
                CompareOutcome::Reroll => {
                    format!("选第{alt_pos}颗，接着重投")
                }
                CompareOutcome::StopIfFullAllowed => {
                    if *partial_beats_reroll
                        && let Some(pm) = d.partial_mask
                    {
                        format!(
                            "选第{pick_pos}颗能结算就停，不能停只选第{}颗结算",
                            positions(pm)
                        )
                    } else if *low_hp_guard {
                        format!("血量偏低，选第{pick_pos}颗能点结算就收手")
                    } else {
                        format!("选第{pick_pos}颗，能点结算就收手")
                    }
                }
                CompareOutcome::StopNow => {
                    if *low_hp_guard {
                        format!("血量偏低，选第{pick_pos}颗先稳妥结算")
                    } else {
                        format!("选第{pick_pos}颗，建议结算")
                    }
                }
            }
        }
    }
}

/// Single-source decision helper for continuous auto-watch (supports 1–7 dice, visible ladder/pairs
/// tables, enemy-HP cap, low-HP risk guard, and optional live voice rule overrides without ever
/// fabricating unverified lethal calls).
pub(super) fn auto_advice(b: &Board) -> String {
    let f: Vec<_> = b
        .faces
        .bytes()
        .filter(|x| matches!(x, b'1'..=b'6'))
        .map(|x| x - b'0')
        .collect();
    if !(1..=7).contains(&f.len()) {
        return "点数未看清".into();
    }
    let full = (1usize << f.len()) - 1;
    let effective_mode = if b.disabled { "normal" } else { b.mode.as_str() };

    let pair_pick = if effective_mode == "pairs" && f.len() <= 6 {
        let Ok(decision) = evaluate_board(b) else {
            return "对子规则未看清".into();
        };
        let DecisionKind::Pairs(p) = decision.kind else {
            return "对子规则未看清".into();
        };
        let mut mask = p.straight_masks.first().map_or(0, |v| v.0);
        for pair in p.pair_masks {
            if mask & pair == 0 {
                mask |= pair;
            }
        }
        for (single, _) in p.single_masks {
            mask |= single;
        }
        Some(mask)
    } else {
        None
    };

    let mut dp = [0u32; 128];
    let group_mode = if matches!(effective_mode, "rock" | "rock1" | "rock2" | "balance" | "pearl") {
        effective_mode
    } else {
        "normal"
    };
    for mask in 1..=full {
        let mut sub = mask;
        while sub != 0 {
            let g = if effective_mode == "ladder" && sub.count_ones() > 1 {
                let mut seen = 0u32;
                for (i, v) in f.iter().enumerate() {
                    if sub >> i & 1 == 1 {
                        seen |= 1u32 << *v;
                    }
                }
                let n = sub.count_ones();
                if seen.count_ones() == n && seen >> seen.trailing_zeros() == (1 << n) - 1 {
                    match n {
                        3 => 600,
                        4 => 750,
                        5 => 900,
                        6 => 1250,
                        _ => 0,
                    }
                } else {
                    0
                }
            } else {
                group(&f, sub, group_mode)
            };
            if g > 0 && (mask == sub || dp[mask ^ sub] > 0) {
                dp[mask] = dp[mask].max(g + dp[mask ^ sub]);
            }
            sub = (sub - 1) & mask;
        }
    }

    let partial = (1..full)
        .filter(|&m| dp[m] > 0)
        .max_by_key(|&m| (dp[m], std::cmp::Reverse(m)));
    let mut pick = pair_pick.unwrap_or_else(|| {
        (1..=full)
            .max_by_key(|&m| (dp[m], std::cmp::Reverse(m)))
            .unwrap()
    });
    let mut gain = if pair_pick.is_some() { 0 } else { dp[pick] };
    if pick == 0 || (gain == 0 && pair_pick.is_none()) {
        if f.len() == 1 {
            return if b.bank.is_some_and(|x| x >= 500) {
                "第一颗若可计分就选，能停就收"
            } else {
                "仅剩第一颗，若可计分就选"
            }
            .into();
        }
        return "基础规则没组合，留意特殊效果".into();
    }

    // If player verbally confirmed full-select cannot stop and a legal partial stop holds high score
    // or meets enemy HP, steer directly to that concrete partial slot instead of forcing hot-dice risk.
    let mut full_blocked_partial = false;
    if pair_pick.is_none()
        && pick == full
        && b.full_stop == Some(false)
        && let Some(pm) = partial
        && let Some(bank) = b.bank
    {
        let p_total = bank.saturating_add(dp[pm]);
        let f_total = bank.saturating_add(gain);
        let partial_lethal = b.enemy.is_some_and(|hp| p_total >= hp);
        let partial_safer_high = f_total >= 5000 && p_total as f64 >= f_total as f64 * 0.97685;
        if partial_lethal || partial_safer_high {
            pick = pm;
            gain = dp[pm];
            full_blocked_partial = true;
        }
    }

    let remaining = f.len() - pick.count_ones() as usize;
    let total = b.bank.map(|bank| bank.saturating_add(gain));
    let low_hp = b.own.is_some_and(|hp| hp <= 300) && total.is_some_and(|t| t >= 300) && remaining <= 4;
    let near_enemy_cap = match (total, b.enemy) {
        (Some(t), Some(hp)) if t < hp && hp.saturating_sub(t) <= 100 && remaining <= 4 => true,
        _ => false,
    };

    let hint = if full_blocked_partial {
        "，能停就收"
    } else if pick == full && b.full_stop == Some(false) {
        "，全选不能停可重投"
    } else {
        match (b.bank, b.enemy) {
            (Some(bank), Some(hp)) if bank + gain >= hp => "，能结算就停",
            (Some(_), _) if low_hp || near_enemy_cap => "，能停就收",
            (Some(bank), _) if bank + gain >= 500 => "，能停就收",
            (Some(_), _) if pick == full || remaining >= 3 => "，可重投",
            (Some(_), _) => "，能停就收",
            (None, _) if remaining == 1 => "，能停就收",
            _ => "",
        }
    };

    let basis = if pair_pick.is_some() {
        "按对子表"
    } else if effective_mode == "ladder" {
        "按顺子表"
    } else if b.disabled {
        "徽记已禁"
    } else {
        "按基础分"
    };

    let indices = (0..f.len())
        .filter(|i| pick >> i & 1 == 1)
        .map(|i| ["一", "二", "三", "四", "五", "六", "七"][i])
        .collect::<Vec<_>>()
        .join("、");
    let n = pick.count_ones() as usize;
    let slots = if pick == full && f.len() > 2 {
        "全选".to_owned()
    } else if n >= 3 && pick == (1 << n) - 1 {
        format!("选前{n}颗")
    } else if n >= 3 && pick == ((1 << n) - 1) << (f.len() - n) {
        format!("选最后{n}颗")
    } else {
        format!("选第{indices}颗")
    };
    format!("{basis}，{slots}{hint}")
}
