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
            order: (0, number(&c["order:3"])),
            title,
            quests,
        })
    }
    lines
}
pub(super) fn load(s: &mut Scan, root: &Path, pack: &mut Pack) {
    let base = root.join("config/ftbquests/quests");
    let lang = ["zh_cn", "en_us"]
        .map(|key| parse(&s.text(&base.join(format!("lang/{key}.snbt")))).unwrap_or_default());
    let groups = parse(&s.text(&base.join("chapter_groups.snbt"))).unwrap_or_default();
    let mut group = std::collections::HashMap::new();
    for (idx, g) in values(&groups["chapter_groups"]).iter().enumerate() {
        group.insert(
            text(&g["id"]),
            if g.get("order_index").is_some() {
                number(&g["order_index"])
            } else {
                idx as i64
            },
        );
    }
    let localized = |v: &Value, kind: &str, id: &str, key: &str| {
        let k = format!("{kind}.{id}.{key}");
        lang.iter()
            .flat_map(|l| {
                [
                    text(&l[&k]),
                    text(&l[k.to_lowercase()]),
                    text(&l[format!("{kind}.{id}")][key]),
                    text(&l[kind][id][key]),
                ]
            })
            .find(|x| !x.is_empty())
            .unwrap_or_else(|| text(&v[key]))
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
            let mut items = vec![];
            for task in values(&q["tasks"]).into_iter().take(12) {
                let item = &task["item"];
                let name = if item.is_object() {
                    field(item, &["id", "item"])
                } else {
                    text(item)
                };
                if !name.is_empty() {
                    items.push(name)
                }
            }
            quests.push(Quest {
                title: localized(q, "quest", &id, "title"),
                id,
                desc,
                deps: ids(&q["dependencies"]),
                items,
            })
        }
        pack.chapters.push(Chapter {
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
        let key = if next || query == "quests" {
            String::new()
        } else {
            query.to_lowercase()
        };
        let mut out = vec![self.progress()];
        for c in &self.chapters {
            let completed = |q: &Quest| self.done.as_ref().is_some_and(|d| d.contains(&q.id));
            let count = self.done.as_ref().map_or("?".into(), |_| {
                c.quests.iter().filter(|q| completed(q)).count().to_string()
            });
            let mut lines = vec![];
            let chapter_matches = c.title.to_lowercase().contains(&key);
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
                let line = format!(
                    "{} {} {} {} 前置 {:?} 目标 {:?}",
                    q.id,
                    q.title,
                    state,
                    q.desc,
                    &q.deps[..q.deps.len().min(12)],
                    q.items
                );
                if chapter_matches || line.to_lowercase().contains(&key) {
                    lines.push(line)
                }
                if lines.len() >= if next { 2 } else { 4 } {
                    break;
                }
            }
            if !lines.is_empty() || (!next && key.is_empty()) {
                out.push(format!(
                    "{} ({count}/{}) {}",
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
