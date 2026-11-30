//! An intentionally bounded local proof vocabulary. Unknown wording provides
//! no automatic support. Organizer outputs never supply proofs or counterexamples.
use super::types::{MemoryItem, MemoryStatus};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Facet {
    Goal,
    Thinking,
    Value,
}

impl Facet {
    pub(super) fn version(self) -> &'static str {
        match self {
            Self::Goal => "cognition-goal-v1",
            Self::Thinking => "cognition-thinking-v1",
            Self::Value => "cognition-value-v1",
        }
    }

    pub(super) fn minimum(self) -> usize {
        match self {
            Self::Goal => 2,
            Self::Thinking | Self::Value => 3,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Stance {
    Support,
    Direct,
    Weak,
    Correction,
    Change,
}

#[derive(Debug)]
pub(super) struct Signal<'a> {
    pub(super) facet: Facet,
    pub(super) scope: &'a str,
    pub(super) event: Option<String>,
    pub(super) value: &'a str,
    pub(super) stance: Stance,
}

fn plain_name(text: &str, max: usize) -> bool {
    (2..=max).contains(&text.chars().count())
        && text.chars().all(char::is_alphanumeric)
        && ![
            "如果",
            "假如",
            "假设",
            "也许",
            "可能",
            "玩笑",
            "扮演",
            "引用",
            "虚构",
            "并非",
            "不要",
            "没有",
            "病",
            "诊断",
            "宗教",
            "性取向",
            "残疾",
            "身份证",
        ]
        .iter()
        .any(|word| text.contains(word))
}

fn named_scene(text: &str) -> bool {
    plain_name(text, 24)
        && [
            "评审", "审查", "复盘", "选型", "讨论", "验收", "决策", "规划",
        ]
        .iter()
        .any(|suffix| text.len() > suffix.len() && text.ends_with(suffix))
}

pub(super) fn parse(text: &str) -> Option<Signal<'_>> {
    let text = text.trim().strip_suffix(['。', '.']).unwrap_or(text.trim());
    let (frame, predicate) = text.strip_prefix('在')?.split_once("中，我")?;
    let scoped = |scope: &str| {
        let parent = scope.strip_suffix("的临时脚本").unwrap_or(scope);
        scope == "临时脚本"
            || (parent.ends_with("项目") && plain_name(parent, 24) && parent != "项目")
    };
    let (scope, event) = if scoped(frame) {
        (frame, None)
    } else {
        let (scope, event) = frame.rsplit_once('的')?;
        let event = event
            .strip_prefix("这次")
            .or_else(|| event.strip_prefix("那次"))
            .unwrap_or(event);
        if !scoped(scope) || !named_scene(event) {
            return None;
        }
        (scope, Some(event.to_lowercase().replace("审查", "评审")))
    };
    let goal = |prefix: &str| {
        predicate
            .strip_prefix(prefix)?
            .strip_suffix("作为当前目标")
            .filter(|value| plain_name(value, 28))
    };
    let mut signal = match predicate {
        "先比较了多个选项再做决定" | "先比较了多个选项才做决定" => {
            (Facet::Thinking, "先比较选项再决定", Stance::Support)
        }
        "有时没有先比较多个选项再做决定" => {
            (Facet::Thinking, "先比较选项再决定", Stance::Weak)
        }
        "从未先比较多个选项再做决定" => {
            (Facet::Thinking, "先比较选项再决定", Stance::Correction)
        }
        "从现在起不再先比较多个选项再做决定" => {
            (Facet::Thinking, "先比较选项再决定", Stance::Change)
        }
        "优先考虑了可维护性" => (Facet::Value, "可维护性", Stance::Support),
        "优先考虑了交付速度" => (Facet::Value, "交付速度", Stance::Support),
        "有时没有优先考虑可维护性" => (Facet::Value, "可维护性", Stance::Weak),
        "从未优先考虑可维护性" => (Facet::Value, "可维护性", Stance::Correction),
        "从未优先考虑交付速度" => (Facet::Value, "交付速度", Stance::Correction),
        "从现在起不再优先考虑可维护性" => (Facet::Value, "可维护性", Stance::Change),
        "从现在起不再优先考虑交付速度" => (Facet::Value, "交付速度", Stance::Change),
        _ => [
            ("把", Stance::Support),
            ("从未把", Stance::Correction),
            ("从现在起不再把", Stance::Change),
        ]
        .into_iter()
        .find_map(|(prefix, stance)| goal(prefix).map(|value| (Facet::Goal, value, stance)))?,
    };
    if signal.2 == Stance::Support && event.is_none() {
        // This is a direct statement without an independently named scene.
        // It can prevent a conflicting inference and cannot count as a cohort.
        signal.2 = Stance::Direct;
    }
    Some(Signal {
        facet: signal.0,
        scope,
        event,
        value: signal.1,
        stance: signal.2,
    })
}

pub(crate) fn observation(item: &MemoryItem) -> bool {
    !item.manual_lock
        && [Facet::Goal, Facet::Thinking, Facet::Value]
            .iter()
            .any(|facet| item.algorithm_version == facet.version())
}

pub(super) fn matches_query(item: &MemoryItem, query: &str, historical: bool) -> bool {
    if !observation(item) {
        return true;
    }
    let Some(scope) = item.topic_key.as_deref() else {
        return false;
    };
    let query = query.to_lowercase();
    let scope = scope.to_lowercase();
    let scoped_query = query.match_indices(&scope).any(|(offset, _)| {
        let before = &query[..offset];
        let after = &query[offset + scope.len()..];
        let starts_here = before.is_empty()
            || before.ends_with(|c: char| c.is_whitespace() || "，。；：？、\"「（".contains(c))
            || [
                "在",
                "关于",
                "记得",
                "知道",
                "回忆",
                "查一下",
                "请问",
                "过去",
                "之前",
                "当时",
            ]
            .iter()
            .any(|prefix| before.ends_with(prefix));
        let ends_here = after.is_empty()
            || after.starts_with(|c: char| c.is_whitespace() || "，。；：？、\"」）".contains(c))
            || [
                "的", "中", "里", "上", "以前", "之前", "现在", "当前", "过去", "最初", "目标",
                "计划", "意向", "思考", "决策", "价值", "怎么", "优先",
            ]
            .iter()
            .any(|suffix| after.starts_with(suffix));
        let asks_named_scene = after
            .trim_start_matches('的')
            .split_once('中')
            .is_some_and(|(scene, _)| named_scene(scene));
        starts_here && ends_here && !asks_named_scene
    });
    if !scoped_query
        || query.matches("项目").count() > 1
        || query.contains("临时脚本") != scope.contains("临时脚本")
        || item.status == MemoryStatus::Superseded && !historical
        || parse(&query).is_some()
    {
        return false;
    }
    let any = |terms: &[&str]| terms.iter().any(|term| query.contains(term));
    if item.status == MemoryStatus::Active
        && historical
        && any(&["之前的目标", "以前的目标", "原来的目标", "上个阶段"])
    {
        return false;
    }
    match item.algorithm_version.as_str() {
        "cognition-goal-v1" => {
            any(&["目标", "意向", "计划"])
                && !any(&[
                    "完成",
                    "实现",
                    "发生",
                    "达成",
                    "落实",
                    "做完",
                    "结果",
                    "为什么",
                    "原因",
                ])
        }
        "cognition-thinking-v1" => {
            any(&["思考方式", "决策方式", "怎么决策", "比较选项", "怎么做决定"])
        }
        "cognition-value-v1" => any(&["价值取向", "怎么取舍", "优先", "可维护性", "交付速度"]),
        _ => false,
    }
}
