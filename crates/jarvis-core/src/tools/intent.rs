//! Shared conservative boundaries for local tools and function-call proposals.
pub(crate) fn discussion(text: &str) -> bool {
    ["请问", "你会", "你能", "你可以", "你支持"]
        .iter()
        .any(|prefix| text.trim_start().starts_with(prefix))
        || text.chars().any(|c| {
            matches!(
                c,
                '"' | '\'' | '“' | '”' | '‘' | '’' | '「' | '」' | '《' | '》' | '?' | '？'
            ) || (c.is_control() && c != '\n')
        })
        || [
            "怎么",
            "如何",
            "为什么",
            "是什么",
            "什么意思",
            "能不能",
            "可不可以",
            "能否",
            "是否",
            "可以吗",
            "行不行",
            "会不会",
            "他说",
            "她说",
            "我说过",
            "例如",
            "比如",
            "谁唱",
            "哪年发",
            "歌词",
            "别保存",
            "不要保存",
            "别播放",
            "不要播放",
        ]
        .iter()
        .any(|s| text.contains(s))
        || text
            .trim_end_matches(['。', '！', '!', '.', '，', ','])
            .ends_with(['吗', '呢', '么'])
}

pub(crate) fn trim_pause(text: &str) -> &str {
    text.trim_start_matches(|c: char| c.is_whitespace() || "，,。.!！：:；;".contains(c))
}

pub(crate) fn strip_leading<'a>(mut text: &'a str, words: &[&str]) -> &'a str {
    loop {
        text = trim_pause(text);
        match words.iter().find_map(|word| text.strip_prefix(word)) {
            Some(rest) => text = rest,
            None => return text,
        }
    }
}

pub(crate) const COURTESY: &[&str] = &[
    "呃",
    "嗯",
    "哎",
    "那个",
    "算了",
    "我说",
    "就是",
    "麻烦你",
    "请你",
    "你帮我",
    "帮我",
    "给我",
    "麻烦",
    "请",
    "你",
    "先",
    "再",
    "一下",
];
