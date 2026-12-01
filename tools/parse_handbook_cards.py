# -*- coding: utf-8 -*-
"""把《鸣潮全角色养成与配队》分册解析成 GameMate 角色卡 JSON。

分册有两种写法：
  A 01 / 05：**定位机制**、**养成**（一整段）、**配队**（「主流…。理论…」写在同段）、**注意**
  B 02-04：**定位与核心机制**、**养成需求**（多行 - 标签：值）、**主流配队**、**理论可行配队**、**注意事项**
文案保留原文，只有明确门槛句里的数值才转成结构化阈值。
"""
import json
import re
import sys
from pathlib import Path

import argparse

_ap = argparse.ArgumentParser(description="把鸣潮看号手册分册解析成角色卡 JSON")
_ap.add_argument("--src", default=r"D://桌面//鸣潮视觉适配资料//全角色养成配队", help="分册目录")
_ap.add_argument(
    "--out",
    default=str(Path(__file__).resolve().parent.parent / "crates" / "jarvis-core" / "assets" / "wuthering-cards.json"),
    help="输出的卡片 JSON",
)
ARGS = _ap.parse_args()
SRC = Path(ARGS.src)
CN_NUM = "一二三四五六七八九十"
ELEMENTS = ("气动", "导电", "衍射", "热熔", "冷凝", "湮灭")
SKIP_NAMES = ("核实修正记录", "附", "通用规则", "漂泊者四形态", "配队结构", "属性与抗性",
              "武器类型与配队", "共鸣效率阈值", "三大高难玩法", "看号常见误区")


def clean(text: str) -> str:
    text = text.replace("**", "").replace("`", "").replace("［", "").replace("］", "")
    text = re.sub(r"来源[:：]?\s*https?://\S+", "", text)
    text = re.sub(r"https?://\S+", "", text)
    return re.sub(r"[ \t]+", " ", text).strip(" 　-｜|")


def parse_heading(line: str):
    body = re.sub(r"^#+\s*", "", line.strip()).replace("**", "")
    body = re.sub(r"^[%s]+、" % CN_NUM, "", body)
    body = re.sub(r"^\d+[.、]\s*", "", body)
    m = re.match(r"^(.+?)（(.+?)）\s*$", body)
    if not m:
        return None
    if m.group(1).startswith("漂泊者·"):
        element = m.group(1).split("·", 1)[1]
        return {"name": m.group(1).strip(), "version": "", "element": element,
                "weapon": "迅刀", "role": "", "variant": m.group(2).strip()}
    name, meta = m.group(1).strip(), m.group(2).strip()
    parts = [p.strip() for p in re.split(r"[｜|]", meta)]
    version = ""
    if parts:
        raw_tag = parts[0]
        cand = re.sub(r"^(限定|常驻五星|常驻四星|常驻4星|免费活动五星)\s*", "", raw_tag).strip()
        cand = cand.replace("免费活动五星", "").strip()
        if not cand and re.search(r"(常驻五星|常驻四星|常驻4星|免费活动五星)", raw_tag):
            version = re.search(r"(常驻五星|常驻四星|常驻4星|免费活动五星)", raw_tag).group(1)
        # 只有「1.0 / 3.8」这类才算版本号；「原版，气动·迅刀」是属性信息
        if re.match(r"^\d+(\.\d+)?$", cand):
            version = cand
        elif cand and not any(cand.startswith(e) for e in ELEMENTS) and "·" not in cand:
            version = cand
        if version or any(cand.startswith(e) for e in ELEMENTS) or "·" in cand:
            parts = parts[1:] if version else parts
    element = weapon = role = variant = ""
    if parts:
        head_part = parts[0]
        head_part = re.sub(r"^(原版|常驻五星|常驻四星|免费活动五星)[，,]?\s*", "", head_part).strip()
        pieces = [p.strip() for p in head_part.split("·") if p.strip()]
        element = pieces[0] if pieces else ""
        weapon = pieces[1] if len(pieces) > 1 else ""
        role = "·".join(pieces[2:] + parts[1:]).strip()
        if len(role) > 14 or "联动" in role or "获取" in role:
            variant, role = role, ""
    return {"name": name, "version": version, "element": element, "weapon": weapon,
            "role": role, "variant": variant}


def split_sections(block: str):
    marks = list(re.finditer(r"(?m)^\*\*(.+?)\*\*\s*[：:]?\s*", block))
    out = []
    for i, m in enumerate(marks):
        start = m.end()
        end = marks[i + 1].start() if i + 1 < len(marks) else len(block)
        out.append((m.group(1).strip(), block[start:end].strip()))
    return out


def find_section(sections, *needles):
    for title, body in sections:
        if any(n in title for n in needles):
            return body
    return ""


def bullets(text: str):
    items, loose = {}, []
    for line in text.splitlines():
        line = re.sub(r"^[-*]\s*", "", line.strip())
        if not line:
            continue
        m = re.match(r"^(.{1,10}?)[：:]\s*(.+)$", line)
        if m:
            items[m.group(1).strip()] = clean(m.group(2))
        else:
            loose.append(clean(line))
    if loose:
        items["_其余"] = " ".join(loose)
    return items


STAT_MAP = [
    (r"暴击率|暴击", "crit_rate"),
    (r"暴伤|暴击伤害", "crit_damage"),
    (r"共鸣效率|效率|共效|ER|er", "energy_regen"),
]

# 每项的合理区间，超出的当作误读丢弃
RANGE = {"crit_rate": (1, 120), "crit_damage": (20, 600), "energy_regen": (50, 400)}


# 这些说法里的百分比是套装效果、共鸣链收益或换算率，不是面板门槛
VETO = ("件套", "套装", "每1%", "每超出", "链", "上限", "转 ", "每多1%", "专武", "武器")


def parse_thresholds(text: str):
    found, seen = [], set()

    def push(stat, value, sent):
        low, high = RANGE.get(stat, (0, 1000))
        if not (low <= value <= high) or (stat, value) in seen:
            return
        seen.add((stat, value))
        found.append({"stat": stat, "min": value, "note": clean(sent), "origin": "handbook"})

    for sent in re.split(r"[。；\n]", text):
        if not sent.strip():
            continue
        explicit = any(k in sent for k in ("面板", "硬指标", "至少", "不低于", "达标", "以上", "毕业"))
        if not explicit and any(v in sent for v in VETO):
            continue
        for raw, stat in STAT_MAP:
            if not explicit and stat != "energy_regen":
                continue
            for m in re.finditer(r"(?:%s)\s*(?:≥|>|＞|>=)?\s*(\d+(?:\.\d+)?)\s*(?:[–~-]\s*\d+(?:\.\d+)?\s*)?%%?\s*\+?" % raw, sent):
                push(stat, float(m.group(1)), sent)
        for m in re.finditer(r"(?:共鸣效率|效率|ER)[^。；\d]{0,8}(\d+(?:\.\d+)?)\s*(?:[–~-]\s*\d+(?:\.\d+)?\s*)?%", sent):
            push("energy_regen", float(m.group(1)), sent)
    # 同一项有多个口径时，达标判据取最高档
    best = {}
    for item in found:
        stat = item["stat"]
        if stat not in best or item["min"] > best[stat]["min"]:
            best[stat] = item
    return [best[k] for k in ("crit_rate", "crit_damage", "energy_regen") if k in best]


def parse_teams(body: str):
    """返回 (mainstream, theory)。两种分册写法都吃。"""
    if not body:
        return [], []
    main, theory = [], []
    text = clean(body)
    lines = [l.strip() for l in body.splitlines() if l.strip()]
    rich = len(lines) > 1
    if rich:
        for line in lines:
            line = re.sub(r"^[-*]\s*|^\d+[.、]\s*", "", clean(line))
            if not line or line.startswith("循环"):
                continue
            tag = ""
            m = re.search(r"\[(.+?)\]", line)
            if m:
                tag = m.group(1)
                line = line.replace(m.group(0), "").strip()
            kind = "theory" if (tag in ("理论可行", "推断", "社区过渡") or "理论" in line[:6]) else "mainstream"
            (theory if kind == "theory" else main).append({"text": line, "tag": tag})
        return main, theory

    # 紧凑写法：主流A、B。理论：C（条件）
    for chunk in re.split(r"(?<=。)|(?<=；)", text):
        chunk = chunk.strip(" 。；")
        if not chunk:
            continue
        is_theory = chunk.startswith("理论") or "理论" in chunk[:4]
        chunk = re.sub(r"^(主流|理论)\s*[:：]?\s*", "", chunk)
        chunk = chunk.replace("主流", "").strip()
        for team in re.split(r"[、]", chunk):
            team = team.strip(" 。；")
            if not team or "/" not in team and "+" not in team:
                continue
            (theory if is_theory else main).append({"text": team.strip(), "tag": "理论" if is_theory else ""})
    return main, theory


def main():
    chars = []
    for path in sorted(SRC.glob("0[1-5]_*.md")):
        raw = path.read_text(encoding="utf-8")
        for block in re.split(r"(?m)^## ", raw)[1:]:
            first, _, rest = block.partition("\n")
            head = parse_heading(first)
            if not head or any(s in head["name"] for s in SKIP_NAMES):
                continue
            secs = split_sections(rest)
            growth_raw = find_section(secs, "养成")
            loc = find_section(secs, "定位")
            note = find_section(secs, "注意")
            invest = find_section(secs, "练到什么程度", "投入")
            teams = find_section(secs, "主流配队", "配队")
            theory = find_section(secs, "理论可行")
            if not (growth_raw or loc):
                continue
            main_teams, theory_teams = parse_teams(teams)
            if theory.strip():
                _, extra = parse_teams(theory)
                theory_teams.extend(extra or [{"text": clean(theory), "tag": "理论"}])
            chars.append({
                "name": head["name"],
                "version": head["version"],
                "element": head["element"],
                "weapon": head["weapon"],
                "role": head["role"],
                "variant": head.get("variant", ""),
                "mechanism": clean(loc),
                "growth": bullets(growth_raw) if growth_raw else {},
                "growth_text": clean(growth_raw),
                "thresholds": parse_thresholds(growth_raw + "\n" + loc),
                "teams": main_teams,
                "theory_teams": theory_teams,
                "investment": clean(invest),
                "notes": clean(note),
                "sources": sorted(set(re.findall(r"https?://[^\s｜|）)]+", rest))),
                "_file": path.name,
            })
    print(f"parsed {len(chars)} entries", file=sys.stderr)
    print("无养成:", [c["name"] for c in chars if not c["growth"]], file=sys.stderr)
    print("无阈值:", [c["name"] for c in chars
                     if not c["thresholds"] and c["name"] not in MANUAL_THRESHOLDS], file=sys.stderr)
    print("无配队:", [c["name"] for c in chars if not c["teams"]], file=sys.stderr)
    print("无来源:", [c["name"] for c in chars if not c["sources"]], file=sys.stderr)

    doc = assemble(chars)
    Path(ARGS.out).write_text(json.dumps(doc, ensure_ascii=False, indent=2), encoding="utf-8")
    print(f"写出 {len(doc['characters'])} 名角色 -> {ARGS.out}", file=sys.stderr)


# ---- 组装阶段：手册之外只补「转写错法」和「分册级来源」，不补内容 ----

ALIASES = {
    # 同一角色内长别名必须排在短别名前（normalize 用 str.replace 逐条替换）
    "莉莉": ["丽丽", "丽莉", "莉丽", "利丽", "利莉", "莉利", "力力", "历历", "粒粒", "立立"],
    "西格莉卡": ["西格里卡", "西格丽卡", "西格利卡", "西格莉嘉", "西格力卡", "西瓜莉卡", "希格莉卡"],
    "陆·赫斯": ["陆赫斯", "陆医生", "路赫斯", "陆和斯"],
    "秧秧·玄翎": ["秧秧玄翎", "秧秧玄灵", "秧秧玄铃", "秧秧悬铃", "杨洋玄灵", "杨洋玄翎", "丫央玄灵", "丫央玄翎", "央央玄翎", "SP秧秧", "玄翎", "玄灵", "玄铃"],
    "秧秧": ["神秘写信女", "央央", "洋洋", "羊羊", "殃殃", "丫央", "杨洋"],
    "仇远": ["球远", "求远", "秋远", "仇圆", "愁远", "筹远", "仇源"],
    "弗洛洛": ["佛洛洛", "福洛洛", "弗罗罗", "弗洛落", "弗罗洛", "伏洛洛", "弗洛若", "拂洛洛", "弗糯糯", "糯糯"],
    "守岸人": ["守安人", "手岸人", "守案人", "守岸仁", "守岸"],
    "爱弥斯": ["爱米斯", "艾米斯", "爱迷斯", "爱蜜斯", "艾弥斯", "爱弥丝", "爱咪斯", "小爱"],
    "达妮娅": ["达尼亚", "达妮亚", "大尼亚", "达尼娅", "答妮娅", "达妮雅"],
    "朽叶千咲": ["千咲", "千笑", "千晓", "千宵", "千崎", "千啸", "签笑", "芊笑"],
    "卡提希娅": ["卡提希亚", "卡提希雅", "卡提熙娅", "卡提西亚", "卡提", "大卡", "小卡"],
    "赞妮": ["赞尼", "暂妮", "展妮", "赞倪", "斩妮", "赞泥"],
    "布兰特": ["不兰特", "布蓝特", "步兰特", "布兰德", "卜兰特", "船长", "特恩"],
    "今汐": ["金汐", "今希", "金希", "今夕", "金夕", "今西", "斤溪", "津汐"],
    "长离": ["长梨", "常离", "张离", "长礼", "场理"],
    "相里要": ["香里要", "相理要", "想里要", "相里耀", "香里药", "向里要"],
    "珂莱塔": ["科莱塔", "可莱塔", "柯莱塔", "小土豆"],
    "菲比": ["非比", "飞比", "菲笔"],
    "坎特蕾拉": ["坎特雷拉", "坎特莱拉", "坎特垒拉", "砍特蕾拉", "水母姐"],
    "奥古斯塔": ["奥古斯搭", "奥古斯特", "奥古斯达", "奥古司塔", "傲古斯塔", "奥谷斯塔"],
    "莫宁": ["莫凝", "墨宁", "末宁", "默宁", "莫灵"],
    "椿": ["大傻椿"],
    "洛可可": ["洛科科", "落可可", "洛壳壳"],
    "夏空": ["下空", "夏孔", "霞空", "夏控"],
    "露帕": ["路帕", "露怕", "卢帕", "鹿帕"],
    "尤诺": ["忧诺", "悠诺", "由诺", "尤若"],
    "嘉贝莉娜": ["加贝莉娜", "嘉贝丽娜", "佳贝莉娜", "嘉贝利娜", "大贝姐"],
    "琳奈": ["琳耐", "林奈", "淋奈", "鳞奈", "灵耐"],
    "绯雪": ["飞雪", "非雪", "菲雪", "绯血", "辉雪"],
    "露西": ["路西", "露希", "卢西", "鹿西"],
    "丽贝卡": ["蕾贝卡", "雷贝卡", "蕾蓓卡", "类贝卡", "蕾贝嘉"],
    "洛瑟菈": ["洛瑟拉", "洛色拉", "落瑟菈", "洛瑟啦", "校长"],
    "穗穗": ["岁岁", "碎碎", "遂遂", "睡睡"],
    "清宵": ["清霄", "青宵", "清消", "庆霄", "卿霄"],
    "景燃": ["井然", "敬然", "景然", "静燃", "井燃"],
    "锁暝": ["锁冥", "索暝", "所明", "锁明", "琐明"],
    "卡卡罗": ["卡卡洛", "喀卡罗", "卡卡锣", "咔咔罗"],
    "凌阳": ["芝士雪豹", "雪豹", "林阳", "灵洋", "凌洋", "陵阳"],
    "维里奈": ["维里耐", "维丽奈", "微里奈", "韦里奈", "开服劳模"],
    "安可": ["安柯", "安克", "按可", "安颗"],
    "鉴心": ["建新", "见心", "剑心", "鉴新", "见辛", "小道士"],
    "白芷": ["白纸", "白址", "百芷", "柏芝"],
    "炽霞": ["赤霞", "翅霞", "炽侠", "吃霞"],
    "散华": ["散花", "伞华", "三华", "散桦"],
    "秋水": ["秋谁", "秋睡", "邱水", "秋税"],
    "丹瑾": ["单瑾", "丹紧", "担瑾", "丹金", "小西王"],
    "莫特斐": ["莫特非", "墨特斐", "莫特翡", "默特斐"],
    "渊武": ["冤武", "源武", "元武", "渊舞"],
    "桃祈": ["陶祁", "桃奇", "逃祈", "桃琪"],
    "釉瑚": ["釉胡", "油壶", "幼狐", "右湖"],
    "灯灯": ["登登", "腾腾", "蹬蹬", "叮叮"],
    "卜灵": ["补灵", "布灵", "卜铃", "捕灵"],
    "忌炎": ["纪炎", "季言", "继严", "计炎"],
    "吟霖": ["银林", "寅林", "吟林", "音琳"],
    "折枝": ["哲芝", "这枝", "折芝", "择枝", "浙枝"],
    "漂泊者·衍射": ["衍射漂泊者", "光漂泊", "衍射主", "光主", "白主"],
    "漂泊者·湮灭": ["湮灭漂泊者", "暗漂泊", "湮灭主", "暗主", "黑主"],
    "漂泊者·气动": ["气动漂泊者", "气动主", "风主", "气主"],
    "漂泊者·导电": ["导电漂泊者", "导电主", "雷主", "电主"],
}

# 分册没给条目级链接时，沿用分册开头的版本公告
FILE_SOURCES = {
    "04_3.5-3.8与漂泊者.md": [
        {"title": "3.5 版本说明", "url": "https://mc.kurogames.com/main/news/detail/5110", "kind": "official"},
        {"title": "3.6 版本说明", "url": "https://mc.kurogames.com/main/news/detail/5354", "kind": "official"},
        {"title": "3.7 版本说明", "url": "https://mc.kurogames.com/main/news/detail/5569", "kind": "official"},
        {"title": "3.8 版本说明（旧梦凋零的百合）", "url": "https://mc.kurogames.com/main/news/detail/5779", "kind": "official"},
    ],
}

# 手册之外另经人工复核的公开攻略
EXTRA_SOURCES = {
    "莉莉": [
        {"title": "鸣潮V3.8莉莉角色攻略（3DM）", "url": "https://shouyou.3dmgame.com/gl/642903.html", "kind": "community"},
        {"title": "鸣潮莉莉培养攻略大全（游侠）", "url": "https://m.ali213.net/news/gl2611/1824233.html", "kind": "community"},
    ],
}

ROLE_OK = ("主C", "副C", "辅助", "治疗", "增益", "输出", "奶")

# 解析规则会误杀的条目，经人工核对原文后在这里补回
MANUAL_THRESHOLDS = {
    "漂泊者·气动": [{
        "stat": "energy_regen",
        "min": 140,
        "note": "手册原文：奶辅路线 3C 效率+攻击，效率140–150%。区间取下限作达标线。",
        "origin": "handbook-manual",
    }],
    "布兰特": [{
        "stat": "energy_regen",
        "min": 250,
        "note": "手册原文：共鸣效率 250%–280%（套装 250% 触发 30% 全属性伤害）。区间取下限作达标线。",
        "origin": "handbook-manual",
    }],
}


def tidy(text):
    """清掉分册里的 Markdown 残留和孤立分隔符，不改写内容。"""
    if not text:
        return ""
    text = re.sub(r"[｜|]\s*(?=[｜|]|$)", "", text)
    text = re.sub(r"(\s*[｜|]\s*)+$", "", text)
    text = re.sub(r"[ \t]*\n\s*\n+", " ", text)
    text = re.sub(r"\n+", " ", text)
    return text.strip(" 　｜|，,。")


def assemble(chars):
    out = []
    for c in chars:
        role, variant = c["role"], c.get("variant", "")
        if role in ("新角色", "SP 秧秧", "原版"):
            variant = (variant + "，" + role).strip("，") if variant else role
            role = ""
        sources = [{"title": "鸣潮看号手册", "url": u, "kind": "community"} for u in c["sources"]]
        if not sources:
            sources = list(FILE_SOURCES.get(c["_file"], []))
        sources += EXTRA_SOURCES.get(c["name"], [])
        seen, uniq = set(), []
        for item in sources:
            if item["url"] in seen:
                continue
            seen.add(item["url"])
            uniq.append(item)
        mechanism = tidy(c["mechanism"])
        if not role:
            first = re.split(r"[，。；]", mechanism)[0]
            if len(first) <= 16 and any(k in first for k in ROLE_OK):
                role = first
        teams = [{"text": tidy(t["text"]), "tag": t["tag"]} for t in c["teams"]]
        theory = [{"text": tidy(t["text"]), "tag": t["tag"]} for t in c["theory_teams"]]
        out.append({
            "id": c["name"],
            "name": c["name"],
            "aliases": ALIASES.get(c["name"], []),
            "version": c["version"],
            "element": c["element"],
            "weapon": c["weapon"],
            "role": role,
            "variant": variant,
            "mechanism": mechanism,
            "growth": {k: tidy(v) for k, v in c["growth"].items()},
            "thresholds": c["thresholds"] or MANUAL_THRESHOLDS.get(c["name"], []),
            "teams": [t for t in teams if t["text"]],
            "theory_teams": [t for t in theory if t["text"]],
            "investment": tidy(c["investment"]),
            "notes": tidy(c["notes"]),
            "sources": uniq,
            "source_scope": "entry" if c["sources"] else ("series" if c["_file"] in FILE_SOURCES else "handbook_only"),
        })
    return {
        "schema": 2,
        "note": "鸣潮角色卡。资料来自《鸣潮全角色养成与配队》手册（版本基准 3.8），代码只读取和判定，不内嵌角色数值。新增角色往 characters 里加一项即可，不用改 Rust。原文没写的字段留空，不要用通用经验值补。此文件由 tools/parse_handbook_cards.py 生成，手改会在下次重跑时被覆盖。",
        "baseline_version": "3.8",
        "field_notes": {
            "name": "游戏内正式名，也是看号识别后的匹配键",
            "aliases": "语音转写常见错法，代码会归一成 name",
            "version": "实装版本；常驻角色为 常驻五星/常驻四星",
            "element / weapon": "属性与武器类型",
            "role": "定位，来自分册标题，缺失时取机制首句",
            "variant": "标题里的补充说明（联动、SP 等）",
            "mechanism": "定位与核心机制原文",
            "growth": "养成需求原文按小节拆开：等级/技能/武器/声骸/共鸣链",
            "thresholds": "可判定的面板门槛，只含 暴击/暴伤/共鸣效率；同一项多口径取最高档；没有明确阈值的角色为空数组",
            "teams": "主流配队原文",
            "theory_teams": "理论可行配队，tag 标注 推断/理论可行/社区过渡",
            "investment": "练到什么程度够用，四星角色常用",
            "notes": "注意事项原文",
            "sources": "来源。kind: official=官方公告/游戏原文, community=社区攻略",
            "source_scope": "entry=条目自带链接, series=沿用分册版本公告, handbook_only=手册未给链接",
        },
        "guidance": {
            "flow": [
                "1 角色池：有哪些五星、几链、有无专武",
                "2 等级突破：主C是否90，辅助70/80够用",
                "3 武器：专武或替代、等级、谐振",
                "4 技能加点：核心技能是否优先点满",
                "5 声骸套装：合鸣全名与2件/5件是否齐",
                "6 主词条：4C/3C/1C 是否对路",
                "7 副词条：双暴是否1:2、共效是否达标",
                "8 共鸣链：0链还是关键链",
                "9 配队：主C副C辅助是否自洽、循环是否断",
                "10 账号环境：深塔/矩阵/海墟需要几队",
            ],
            "discipline": [
                "官方机制可断言；配队推荐、词条权重、几链质变一律标注社区观点",
                "阈值缺失时不给达标结论，不拿通用经验值顶替",
                "未实装内容不编造",
            ],
        },
        "characters": out,
    }


if __name__ == "__main__":
    main()
