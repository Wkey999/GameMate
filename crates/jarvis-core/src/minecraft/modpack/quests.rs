use super::*;

// Only the text subset used by quest books. Never deserialize Java or unpack jars.
struct Parser<'a> {
    s: &'a str,
    left: usize,
}
impl Parser<'_> {
    fn skip(&mut self) {
        loop {
            self.s = self
                .s
                .trim_start_matches(|c: char| c.is_whitespace() || c == ',' || c == '\u{feff}');
            if !self.s.starts_with("//") {
                break;
            }
            self.s = self.s.split_once('\n').map_or("", |(_, s)| s);
        }
    }
    fn take(&mut self, c: char) -> bool {
        if let Some(s) = self.s.strip_prefix(c) {
            self.s = s;
            true
        } else {
            false
        }
    }
    fn atom(&mut self, key: bool) -> Option<String> {
        self.skip();
        let first = self.s.chars().next()?;
        if matches!(first, '"' | '\'') {
            self.take(first);
            let mut out = String::new();
            let mut escaped = false;
            for (i, c) in self.s.char_indices() {
                if escaped {
                    out.push(match c {
                        'n' | 'r' | 't' => ' ',
                        _ => c,
                    });
                    escaped = false
                } else if c == '\\' {
                    escaped = true
                } else if c == first {
                    self.s = &self.s[i + 1..];
                    return Some(out);
                } else {
                    out.push(c)
                }
            }
            return None;
        }
        let n = self
            .s
            .find(|c: char| c.is_whitespace() || ",{}[]".contains(c) || (key && c == ':'))
            .unwrap_or(self.s.len());
        if n == 0 {
            return None;
        }
        let (v, rest) = self.s.split_at(n);
        self.s = rest;
        if !key
            && v.len() < 16
            && v.ends_with(['b', 'B', 'l', 'L', 'd', 'D', 'f', 'F', 's', 'S'])
            && v[..v.len() - 1].parse::<f64>().is_ok()
        {
            return Some(v[..v.len() - 1].into());
        }
        Some(v.into())
    }
    fn value(&mut self, depth: u8) -> Option<Value> {
        if depth > 24 || self.left == 0 {
            return None;
        }
        self.left -= 1;
        self.skip();
        if self.take('{') {
            let mut obj = serde_json::Map::new();
            loop {
                self.skip();
                if self.take('}') {
                    break;
                }
                let k = self.atom(true)?;
                self.skip();
                if !self.take(':') {
                    return None;
                }
                obj.insert(k, self.value(depth + 1)?);
            }
            Some(Value::Object(obj))
        } else if self.take('[') {
            let mut arr = vec![];
            self.skip();
            if ["B;", "I;", "L;"].iter().any(|a| self.s.starts_with(a)) {
                self.s = &self.s[2..]
            }
            loop {
                self.skip();
                if self.take(']') {
                    break;
                }
                arr.push(self.value(depth + 1)?)
            }
            Some(Value::Array(arr))
        } else {
            self.atom(false).map(Value::String)
        }
    }
}
pub(super) fn parse(s: &str) -> Option<Value> {
    let mut p = Parser { s, left: 80000 };
    let v = p.value(0)?;
    p.skip();
    p.s.is_empty().then_some(v)
}
fn values(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().collect(),
        _ => vec![],
    }
}
fn text(v: &Value) -> String {
    match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => clean(s),
        Value::Array(a) => a
            .iter()
            .take(4)
            .filter_map(Value::as_str)
            .map(clean)
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    }
}
fn field(v: &Value, keys: &[&str]) -> String {
    keys.iter()
        .map(|k| text(&v[k]))
        .find(|s| !s.is_empty())
        .unwrap_or_default()
}
fn ids(v: &Value) -> Vec<String> {
    values(v)
        .into_iter()
        .map(|v| {
            if v.is_object() {
                field(v, &["id", "id:3", "questID:3"])
            } else {
                text(v)
            }
        })
        .collect()
}
#[derive(Debug)]
pub(super) struct Chapter {
    order: (i64, i64),
    group: String,
    title: String,
    quests: Vec<Quest>,
}
#[derive(Debug, Clone)]
struct Quest {
    id: String,
    title: String,
    desc: String,
    deps: Vec<String>,
    items: Vec<String>,
}
fn number(v: &Value) -> i64 {
    text(v).parse().unwrap_or(0)
}
fn better(data: &Value) -> Vec<Chapter> {
    let mut nodes = std::collections::HashMap::new();
    for q in values(&data["questDatabase:9"]) {
        let id = field(q, &["questID:3", "id:3"]);
        let p = &q["properties:10"]["betterquesting:10"];
        nodes.insert(
            id.clone(),
            Quest {
                id,
                title: field(p, &["name:8", "title:8"]),
                desc: text(&p["desc:8"]),
                deps: ids(&q["preRequisites:11"]),
                items: vec![],
            },
        );
    }
    let mut lines = vec![];
    let mut remaining = 10_000usize;
    for c in values(&data["questLines:9"]).into_iter().take(256) {
        let mut title = field(c, &["name:8", "title:8"]);
        if title.is_empty() {
            title = text(&c["properties:10"]["betterquesting:10"]["name:8"])
        }
        let mut quests = vec![];
        for n in values(&c["quests:9"]) {
            let id = field(n, &["id:3", "questID:3"]);
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            if let Some(q) = nodes.remove(&id) {
                quests.push(q)
            } else if !id.is_empty() {
                quests.push(Quest {
                    id,
                    title: field(n, &["name:8", "title:8"]),
                    desc: text(&n["desc:8"]),
                    deps: ids(&n["preRequisites:11"]),
                    items: vec![],
                })
            }
        }
        lines.push(Chapter {
            group: String::new(),
            order: (0, number(&c["order:3"])),
            title,
            quests,
        })
    }
    lines
}

type Translations = std::collections::HashMap<String, String>;
fn merge_json(map: &mut Translations, raw: &[u8]) {
    if let Ok(Value::Object(data)) = serde_json::from_slice(raw) {
        for (k, v) in data {
            if map.len() >= 50000 {
                break;
            }
            if k.len() <= 256
                && let Some(val) = v.as_str()
            {
                map.entry(k).or_insert_with(|| clean(val));
            }
        }
    }
}
fn translations(s: &mut Scan, root: &Path) -> Translations {
    let mut map = Translations::new();
    let mut budget = Scan {
        bytes: s.bytes.min(12 << 20),
        entries: 4096,
        ..Default::default()
    };
    let packs = budget.list(&root.join("resourcepacks"));
    for assets in std::iter::once(root.join("kubejs/assets")).chain(
        packs
            .iter()
            .filter(|p| p.is_dir())
            .take(32)
            .map(|p| p.join("assets")),
    ) {
        for namespace in budget.list(&assets).into_iter().take(512) {
            if let Some(raw) = budget.bytes(&namespace.join("lang/zh_cn.json"), false, false) {
                merge_json(&mut map, &raw)
            }
        }
    }
    // Never extract. Only read small archives and exact language members, with separate inflation limits.
    static MEMBER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^assets/[a-z0-9_-]+/lang/zh_cn\.json$").unwrap());
    for file in packs.iter().filter(|p| ext(p, "zip")).take(32) {
        if !fs::symlink_metadata(file).is_ok_and(|m| m.len() <= FILE) {
            continue;
        }
        let Some(raw) = budget.bytes(file, false, false) else {
            continue;
        };
        let Ok(entries) = crate::archive::read_entries(&raw) else {
            continue;
        };
        for e in entries
            .iter()
            .take(4096)
            .filter(|e| MEMBER.is_match(&e.name))
            .take(256)
        {
            if budget.bytes == 0 {
                break;
            }
            let Ok(body) = crate::archive::entry_body(&raw, e) else {
                continue;
            };
            let mut data = Vec::new();
            let limit = FILE.min(budget.bytes);
            let result = match e.method {
                0 => body.take(limit + 1).read_to_end(&mut data),
                8 => flate2::read::DeflateDecoder::new(body)
                    .take(limit + 1)
                    .read_to_end(&mut data),
                _ => continue,
            };
            budget.bytes = budget.bytes.saturating_sub(data.len() as u64);
            if result.is_ok() && data.len() as u64 <= limit {
                merge_json(&mut map, &data)
            }
        }
    }
    s.bytes -= s.bytes.min(12 << 20) - budget.bytes;
    map
}
fn translate(map: &Translations, raw: &str) -> String {
    let key = raw.trim_matches(['{', '}']);
    map.get(key).cloned().unwrap_or_else(|| clean(raw))
}
fn target(map: &Translations, id: &str) -> String {
    let key = id.replace(':', ".");
    let label = ["item", "block", "dimension"]
        .iter()
        .find_map(|prefix| map.get(&format!("{prefix}.{key}")).map(String::as_str))
        .or(match id {
            "minecraft:overworld" => Some("主世界"),
            "minecraft:iron_ingot" => Some("铁锭"),
            "minecraft:oak_log" => Some("橡木原木"),
            _ => None,
        });
    label.map_or_else(|| id.into(), |v| format!("{v}（{id}）"))
}
pub(super) fn load(s: &mut Scan, root: &Path, pack: &mut Pack) {
    let base = root.join("config/ftbquests/quests");
    let lang = ["zh_cn", "en_us"]
        .map(|key| parse(&s.text(&base.join(format!("lang/{key}.snbt")))).unwrap_or_default());
    let groups = parse(&s.text(&base.join("chapter_groups.snbt"))).unwrap_or_default();
    let mut group_names = std::collections::HashMap::new();
    let mut group = std::collections::HashMap::new();
    for (idx, g) in values(&groups["chapter_groups"]).iter().enumerate() {
        group_names.insert(text(&g["id"]), text(&g["title"]));
        group.insert(
            text(&g["id"]),
            if g.get("order_index").is_some() {
                number(&g["order_index"])
            } else {
                idx as i64
            },
        );
    }
    let map = if safe(&base) {
        translations(s, root)
    } else {
        Translations::new()
    };
    let localized = |v: &Value, kind: &str, id: &str, key: &str| {
        let k = format!("{kind}.{id}.{key}");
        let lookup = |l: &Value| {
            [
                text(&l[&k]),
                text(&l[k.to_lowercase()]),
                text(&l[format!("{kind}.{id}")][key]),
                text(&l[kind][id][key]),
            ]
            .into_iter()
            .find(|x| !x.is_empty())
        };
        let raw = v[key]
            .as_str()
            .or_else(|| v[key]["translate"].as_str())
            .filter(|s| !s.trim().is_empty());
        lookup(&lang[0])
            .or_else(|| map.get(&k).cloned())
            .or_else(|| raw.map(|t| translate(&map, t)))
            .or_else(|| Some(text(&v[key])).filter(|t| !t.is_empty()))
            .or_else(|| lookup(&lang[1]))
            .unwrap_or_default()
    };
    let mut remaining = 10_000usize;
    for path in s
        .list(&base.join("chapters"))
        .iter()
        .filter(|p| ext(p, "snbt"))
        .take(256)
    {
        let Some(c) = parse(&s.text(path)) else {
            s.partial = true;
            continue;
        };
        let mut title = localized(&c, "chapter", &text(&c["id"]), "title");
        if title.is_empty() {
            title = clean(stem(path))
        }
        let mut quests = vec![];
        for q in values(&c["quests"]) {
            if remaining == 0 {
                s.partial = true;
                break;
            }
            remaining -= 1;
            let id = text(&q["id"]);
            if id.is_empty() {
                continue;
            }
            let mut desc = localized(q, "quest", &id, "description");
            if desc.is_empty() {
                desc = localized(q, "quest", &id, "quest_desc");
            }
            if desc.is_empty() {
                desc = localized(q, "quest", &id, "subtitle")
            }
            let mut title = localized(q, "quest", &id, "title");
            let mut items = vec![];
            for task in values(&q["tasks"]).into_iter().take(12) {
                let task_title = localized(task, "task", &text(&task["id"]), "title");
                if title.is_empty() {
                    title = task_title
                } else if !task_title.is_empty() && title != task_title {
                    items.push(task_title)
                }
                let item = &task["item"];
                let name = if item.is_object() {
                    field(item, &["id", "item", "tag"])
                } else {
                    field(
                        task,
                        &["item", "dimension", "advancement", "entity", "biome"],
                    )
                };
                if !name.is_empty() {
                    let mut label = target(&map, &name);
                    let count = number(&task["count"]).max(number(&item["Count"]));
                    if count > 1 {
                        label.push_str(&format!(" ×{count}"))
                    }
                    items.push(label)
                }
            }
            quests.push(Quest {
                title,
                id,
                desc,
                deps: ids(&q["dependencies"]),
                items,
            })
        }
        pack.chapters.push(Chapter {
            group: group_names
                .get(&text(&c["group"]))
                .cloned()
                .unwrap_or_default(),
            order: (
                *group.get(&text(&c["group"])).unwrap_or(&0),
                number(&c["order_index"]),
            ),
            title,
            quests,
        })
    }
    let ftb = !pack.chapters.is_empty();
    if !ftb
        && let Ok(v) =
            serde_json::from_str(&s.text(&root.join("config/betterquesting/DefaultQuests.json")))
    {
        pack.chapters = better(&v)
    }
    pack.chapters.sort_by_key(|c| c.order);
    if s.public_only {
        return;
    }
    let Some(world) = s
        .list(&root.join("saves"))
        .into_iter()
        .filter(|p| p.is_dir())
        .max_by_key(|p| modified(p))
    else {
        return;
    };
    if ftb {
        let mut files = s.list(&world.join("ftbquests"));
        files.sort_by_key(|p| std::cmp::Reverse(modified(p)));
        for f in files.iter().filter(|p| ext(p, "snbt")).take(32) {
            let Some(v) = s.read(f, false, true).and_then(|s| parse(&s)) else {
                continue;
            };
            let set = |v: &Value| -> Option<HashSet<String>> {
                match v {
                    Value::Object(o) => Some(o.keys().map(|s| clean(s)).collect()),
                    Value::Array(_) => Some(ids(v).into_iter().collect()),
                    _ => None,
                }
            };
            if let Some(done) = set(&v["completed"]) {
                pack.done = Some(done);
                pack.started = set(&v["started"]).unwrap_or_default();
                return;
            }
        }
    }
    if let Some(f) = s
        .list(&world.join("advancements"))
        .into_iter()
        .filter(|p| ext(p, "json"))
        .max_by_key(|p| modified(p))
        && let Some(v) = s
            .read(&f, false, true)
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        && let Some(o) = v.as_object()
    {
        pack.advancements = Some(o.values().filter(|v| v["done"] == true).count())
    }
}

pub(crate) fn ordinal(q: &str) -> Option<usize> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"第\s*([0-9零〇一二两三四五六七八九十百]+)\s*([章张])").unwrap()
    });
    let m = RE.captures(q)?;
    if &m[2] == "张"
        && !["主线", "引导", "任务书", "章节"]
            .iter()
            .any(|k| q.contains(k))
    {
        return None;
    }
    if let Ok(n) = m[1].parse() {
        return Some(n);
    }
    let (mut total, mut digit) = (0, 0);
    for c in m[1].chars() {
        match c {
            '十' | '百' => {
                total += digit.max(1) * if c == '十' { 10 } else { 100 };
                digit = 0
            }
            '两' => digit = 2,
            '〇' => digit = 0,
            _ => digit = "零一二三四五六七八九".chars().position(|x| x == c)?,
        }
    }
    Some(total + digit)
}
impl Pack {
    pub(super) fn progress(&self) -> String {
        if self.done.is_none() {
            return format!(
                "任务进度未知。{}",
                self.advancements
                    .map(|n| format!("成就 {n} 项，独立统计。"))
                    .unwrap_or_default()
            );
        }
        "进度取自最近世界的最新任务记录，队伍身份未核实。".into()
    }
    pub(super) fn guide(&self, query: &str) -> String {
        let next = query == "next_step" || query.contains("下一步");
        let index = ordinal(query);
        let key = if index.is_some() || next || query == "quests" {
            String::new()
        } else {
            query.to_lowercase()
        };
        let mut out = vec![self.progress()];
        let names: std::collections::HashMap<_, _> = self
            .chapters
            .iter()
            .flat_map(|c| c.quests.iter())
            .map(|q| {
                (
                    &q.id,
                    if q.title.is_empty() {
                        q.items.first().cloned().unwrap_or_default()
                    } else {
                        q.title.clone()
                    },
                )
            })
            .collect();
        for (i, c) in self.chapters.iter().enumerate() {
            if index.is_some_and(|n| n != i + 1) {
                continue;
            }
            let completed = |q: &Quest| self.done.as_ref().is_some_and(|d| d.contains(&q.id));
            let count = self.done.as_ref().map_or("?".into(), |_| {
                c.quests.iter().filter(|q| completed(q)).count().to_string()
            });
            let mut lines = vec![];
            let chapter_matches = c.title.to_lowercase().contains(&key)
                || (c.title.chars().count() >= 2 && key.contains(&c.title.to_lowercase()));
            for q in &c.quests {
                if next
                    && (completed(q)
                        || !q
                            .deps
                            .iter()
                            .all(|id| self.done.as_ref().is_some_and(|d| d.contains(id))))
                {
                    continue;
                }
                let state = if completed(q) {
                    "已完成"
                } else if self.started.contains(&q.id) {
                    "进行中"
                } else if self.done.is_none() {
                    "完成情况未知"
                } else {
                    "未完成"
                };
                let line = if index.is_some() {
                    let label = if q.title.is_empty() && q.items.is_empty() {
                        "未命名任务"
                    } else {
                        &q.title
                    };
                    let desc = if q.title.is_empty() && q.items.is_empty() {
                        q.desc.chars().take(45).collect::<String>()
                    } else {
                        String::new()
                    };
                    let deps_missing = q
                        .deps
                        .iter()
                        .filter(|id| names.get(id).is_none_or(|n| n.is_empty()))
                        .count();
                    format!(
                        "{}{}{}{}{}",
                        label,
                        desc,
                        if q.items.is_empty() {
                            String::new()
                        } else {
                            format!(" 目标：{}", q.items.join("、"))
                        },
                        if deps_missing > 0 {
                            format!("（另有{deps_missing}项前置未命名）")
                        } else if q.deps.is_empty() {
                            "（未列前置）".into()
                        } else {
                            String::new()
                        },
                        if self.done.is_some() { state } else { "" }
                    )
                } else {
                    format!(
                        "{} {} {} {} 前置 {:?} 目标 {:?}",
                        q.id,
                        q.title,
                        state,
                        q.desc,
                        &q.deps[..q.deps.len().min(12)],
                        q.items
                    )
                };
                let deps = q
                    .deps
                    .iter()
                    .take(12)
                    .filter_map(|id| names.get(id))
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>();
                let line = if (next && index.is_none()) || deps.is_empty() {
                    line
                } else {
                    format!("{line}（前置任务：{}）", deps.join("、"))
                };
                if chapter_matches
                    || line.to_lowercase().contains(&key)
                    || std::iter::once(&q.title).chain(q.items.iter()).any(|t| {
                        let label = t.split('（').next().unwrap_or_default();
                        label.chars().count() >= 2 && key.contains(&label.to_lowercase())
                    })
                {
                    lines.push(line)
                }
                if lines.len() >= if next { 2 } else { 4 } {
                    break;
                }
            }
            if !lines.is_empty() || (!next && chapter_matches) {
                out.push(format!(
                    "第{}章 {} · {} ({count}/{}) {}",
                    i + 1,
                    c.group,
                    c.title,
                    c.quests.len(),
                    lines.join("；")
                ))
            }
            if out.len() >= 13 {
                break;
            }
        }
        if out.len() == 1 {
            out.push("没有可核实的匹配任务".into())
        }
        out.join("\n").chars().take(3600).collect()
    }
}
