# -*- coding: utf-8 -*-
"""把《Agent补料》(02/03/04) 解析成 GameMate 扩展参考 JSON。

只读取 D:\\桌面\\鸣潮视觉适配资料\\Agent补料 下的 02/03/04 三份 Markdown，
生成 crates/jarvis-core/assets/wuthering-supplement.json，不改写 wuthering-cards.json。
"""
import argparse
import json
import re
from pathlib import Path

DEFAULT_SRC = Path(r"D:\桌面\鸣潮视觉适配资料\Agent补料")
REPO_ROOT = Path(__file__).resolve().parent.parent
DEFAULT_OUT = REPO_ROOT / "crates" / "jarvis-core" / "assets" / "wuthering-supplement.json"
DEFAULT_CARDS = REPO_ROOT / "crates" / "jarvis-core" / "assets" / "wuthering-cards.json"

NAME_FIXES = {
    "心（心月狐）": "心",
    "千咲": "朽叶千咲",
    "千咲（朽叶千咲）": "朽叶千咲",
    "漂泊者·衍射（光主）": "漂泊者·衍射",
    "漂泊者·湮灭（暗主）": "漂泊者·湮灭",
    "漂泊者·气动（风主）": "漂泊者·气动",
    "漂泊者·导电（雷主，3.5）": "漂泊者·导电",
    "漂泊者·导电（雷主": "漂泊者·导电",
}

SET_CRIT_META = {
    "听唤语义之愿": (20.0, "仅声骸技能伤害"),
    "羽落空尘之歌": (20.0, "自身全伤害"),
    "雪落无声之愿": (25.0, "自身全伤害"),
    "衔梦照世之心": (15.0, "自身全伤害"),
    "此间永驻之光": (20.0, "自身全伤害"),
    "失序彼岸之梦": (20.0, "自身全伤害"),
    "长路启航之星": (20.0, "自身全伤害"),
    "冥途夜行之灯": (20.0, "自身全伤害"),
    "愿戴荣光之旅": (10.0, "自身全伤害"),
    "焚羽猎魔之影": (20.0, "声骸/重击互转"),
}

NO_CRIT_SETS = {
    "镜影流电之瞬",
    "茜染怀想之花",
    "逆光跃彩之约",
    "流金溯真之式",
    "斑驳粉饰之沫",
}

SUPPORT_CRIT_META = {
    "守岸人": (12.5, "星域内全队全伤害（需250%共效）"),
    "莉莉": (10.0, "仅前台角色声骸技能伤害（需260%共效，后台赫卡忒吃不到）"),
}


def strip_md(text: str) -> str:
    text = text.replace("**", "").replace("`", "")
    return re.sub(r"\s+", " ", text).strip()


def normalize_char_name(raw: str) -> str:
    cleaned = strip_md(raw)
    if cleaned in NAME_FIXES:
        return NAME_FIXES[cleaned]
    # 形如「西格莉卡 3.8 气动·声骸主C」「安可 常驻 热熔·普攻主C」「漂泊者·导电（雷主，3.5）」
    base = re.split(r"\s+(?:\d+\.\d+|常驻)\b", cleaned, maxsplit=1)[0].strip()
    base = re.sub(r"[（(][^）)]*[）)]\s*$", "", base).strip()
    return NAME_FIXES.get(base, base)


def iter_table_rows(section_text: str):
    """解析 Markdown 表格数据行，跳过表头与分隔行。"""
    rows = []
    in_table = False
    header_seen = False
    for raw_line in section_text.splitlines():
        line = raw_line.strip()
        if line.startswith("|") and line.endswith("|"):
            cells = [strip_md(c) for c in line.strip("|").split("|")]
            if all(re.fullmatch(r":?-{2,}:?", c.replace(" ", "")) for c in cells):
                header_seen = True
                continue
            if not in_table:
                in_table = True
                header_seen = False
                continue
            if header_seen:
                rows.append(cells)
        else:
            in_table = False
            header_seen = False
    return rows


def split_h2_sections(md_text: str) -> dict[str, str]:
    matches = list(re.finditer(r"(?m)^##\s+(.+?)\s*$", md_text))
    sections = {}
    for idx, m in enumerate(matches):
        start = m.end()
        end = matches[idx + 1].start() if idx + 1 < len(matches) else len(md_text)
        sections[strip_md(m.group(1))] = md_text[start:end]
    return sections


def split_h3_sections(md_text: str) -> dict[str, str]:
    matches = list(re.finditer(r"(?m)^###\s+(.+?)\s*$", md_text))
    sections = {}
    for idx, m in enumerate(matches):
        start = m.end()
        end = matches[idx + 1].start() if idx + 1 < len(matches) else len(md_text)
        sections[strip_md(m.group(1))] = md_text[start:end]
    return sections


def parse_02(path: Path):
    text = path.read_text(encoding="utf-8")
    h2 = split_h2_sections(text)

    dual_tiers = {}
    sec1 = next((v for k, v in h2.items() if "双档面板标准" in k), "")
    for cells in iter_table_rows(sec1):
        if len(cells) < 4:
            continue
        name = normalize_char_name(cells[0])
        dual_tiers[name] = {
            "hard_line": cells[1],
            "usable_line": cells[2],
            "top_line": cells[3],
        }

    sec2 = next((v for k, v in h2.items() if "局内暴击/暴伤/共效增益表" in k), "")
    h3 = split_h3_sections(sec2)

    set_buffs = {}
    sec21 = next((v for k, v in h3.items() if "合鸣套装总表" in k), "")
    for cells in iter_table_rows(sec21):
        if len(cells) >= 6:
            name, effect, target, scope, duration, _ = cells[:6]
        elif len(cells) >= 3:
            name, effect, rest = cells[:3]
            parts = [p.strip() for p in rest.split("/")]
            target = parts[0] if len(parts) >= 1 else ""
            scope = parts[1] if len(parts) >= 2 else ""
            duration = parts[2] if len(parts) >= 3 else ""
        else:
            continue
        name = strip_md(name)
        crit_bonus, crit_scope = SET_CRIT_META.get(name, (None, ""))
        set_buffs[name] = {
            "effect": effect,
            "target": target,
            "scope": scope,
            "duration": duration,
            "crit_rate_bonus": crit_bonus,
            "crit_scope": crit_scope,
            "no_crit": name in NO_CRIT_SETS,
        }

    support_buffs = {}
    sec22 = next((v for k, v in h3.items() if "支持角色局内增益表" in k), "")
    for cells in iter_table_rows(sec22):
        if len(cells) < 6:
            continue
        source_label, effect, target, scope, duration, limit = cells[:6]
        char_name = normalize_char_name(source_label.split("·", 1)[0])
        entry = support_buffs.setdefault(
            char_name,
            {
                "crit_rate_bonus": SUPPORT_CRIT_META.get(char_name, (None, ""))[0],
                "crit_scope": SUPPORT_CRIT_META.get(char_name, (None, ""))[1],
                "items": [],
            },
        )
        detail = f"{source_label}：{effect}（对象：{target}，范围：{scope}"
        if duration and duration != "—":
            detail += f"，时长：{duration}"
        if limit and limit != "—":
            detail += f"，限制：{limit}"
        detail += "）"
        entry["items"].append(detail)

    return dual_tiers, set_buffs, support_buffs


def parse_03(path: Path):
    text = path.read_text(encoding="utf-8")
    h2 = split_h2_sections(text)
    damage_profiles = {}
    for title, body in h2.items():
        if not any(tag in title for tag in ("3.x", "2.x", "1.x")):
            continue
        for cells in iter_table_rows(body):
            if len(cells) < 4:
                continue
            name = normalize_char_name(cells[0])
            damage_profiles[name] = {
                "ratio": cells[1],
                "official_tags": cells[2],
                "pitfalls": cells[3],
            }
    return damage_profiles


def parse_04(path: Path):
    text = path.read_text(encoding="utf-8")
    h2 = split_h2_sections(text)
    deep_notes = {}

    sec_lily = next((v for k, v in h2.items() if "莉莉" in k), "")
    if sec_lily:
        h3_lily = split_h3_sections(sec_lily)
        curves = "；".join(
            f"{c[0]}（{c[1]}起：{c[2]}，上限{c[3]}）"
            for c in iter_table_rows(next((v for k, v in h3_lily.items() if "双阈值换算" in k), ""))
            if len(c) >= 4
        )
        tiers = "；".join(
            f"{c[0]}：共效{c[1]}、生命{c[2]}"
            for c in iter_table_rows(next((v for k, v in h3_lily.items() if "面板三档" in k), ""))
            if len(c) >= 3
        )
        notes = [
            "【官方】终结重击后6秒内打出延奏才挂斑白眠梦（前台声骸暴击+10%/暴伤+20%，后台吃不到）；退场后25秒内不要切回莉莉，否则清空梦芳。",
            f"【换算】{curves}" if curves else "",
            f"【社区面板】{tiers}" if tiers else "",
        ]
        deep_notes["莉莉"] = " ".join(p for p in notes if p)

    sec_missing = next((v for k, v in h2.items() if "三名阈值空缺角色" in k), "")
    h3_missing = split_h3_sections(sec_missing)
    for key, label in [("相里要", "相里要"), ("维里奈", "维里奈"), ("白芷", "白芷")]:
        body = next((v for k, v in h3_missing.items() if label in k), "")
        if not body:
            continue
        lines = []
        for raw in body.splitlines():
            s = strip_md(raw)
            if not s or s.startswith(">"):
                s = strip_md(raw.lstrip("> "))
            if any(
                tag in s
                for tag in (
                    "机制要点",
                    "共效要不要堆",
                    "1C必须攻击",
                    "COST4/COST1必须生命",
                    "共鸣效率口径冲突",
                    "能用线：",
                    "毕业参考：",
                    "社区口径差异",
                )
            ):
                lines.append(s)
        deep_notes[key] = " ".join(lines)

    return deep_notes


def main():
    ap = argparse.ArgumentParser(description="解析鸣潮 Agent补料 02/03/04 生成 wuthering-supplement.json")
    ap.add_argument("--src", type=Path, default=DEFAULT_SRC)
    ap.add_argument("--out", type=Path, default=DEFAULT_OUT)
    ap.add_argument("--cards", type=Path, default=DEFAULT_CARDS)
    args = ap.parse_args()

    dual_tiers, set_buffs, support_buffs = parse_02(args.src / "02_双档面板与局内增益表.md")
    damage_profiles = parse_03(args.src / "03_伤害类型构成与出伤大头.md")
    deep_notes = parse_04(args.src / "04_莉莉与空缺角色补齐.md")

    cards_data = json.loads(args.cards.read_text(encoding="utf-8"))
    canonical = {c["name"] for c in cards_data["characters"]}

    for section_name, mapping in (
        ("dual_tiers", dual_tiers),
        ("damage_profiles", damage_profiles),
        ("deep_notes", deep_notes),
    ):
        unmatched = sorted(set(mapping.keys()) - canonical)
        if unmatched:
            raise SystemExit(f"{section_name} contains unmatched character names: {unmatched}")

    doc = {
        "schema": 1,
        "baseline_version": "3.8",
        "note": "由 tools/parse_supplement.py 从 Agent补料 02/03/04 生成，存放双档面板、局内暴击增益、伤害构成与空缺角色口径并列参考。",
        "dual_tiers": dual_tiers,
        "set_buffs": set_buffs,
        "support_buffs": support_buffs,
        "damage_profiles": damage_profiles,
        "deep_notes": deep_notes,
    }
    args.out.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(
        f"wrote {args.out}: dual_tiers={len(dual_tiers)}, set_buffs={len(set_buffs)}, "
        f"support_buffs={len(support_buffs)}, damage_profiles={len(damage_profiles)}, deep_notes={len(deep_notes)}"
    )


if __name__ == "__main__":
    main()
