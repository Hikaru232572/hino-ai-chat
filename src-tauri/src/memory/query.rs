//! Turn-local recall. Rewrites and focus are hints, never evidence.
use super::{index::normalize, *};
use chrono::{Days, Local, NaiveDate, TimeZone};
use rusqlite::params;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

#[path = "query_field.rs"]
mod field;
use field::RequestedField;

const LIMIT: usize = 6;
const FOCUS_TURNS: usize = 4;
const READ_BUDGET: Duration = Duration::from_millis(250);
pub(crate) const AMBIGUOUS: &str = "有多个可能的对象。请先确认用户指的是哪一个。";
const INSUFFICIENT: &str = "未找到足以支持回答的原文。请说明缺失信息，避免推测。";

pub(crate) fn guidance(reason: &str) -> Option<&'static str> {
    [AMBIGUOUS, INSUFFICIENT]
        .into_iter()
        .find(|note| *note == reason)
}

const PARAPHRASES: &[(&str, &str)] = &[
    ("搁置", "放弃"),
    ("中止", "放弃"),
    ("停更", "放弃"),
    ("缘由", "原因"),
    ("缘故", "原因"),
    ("为何", "为什么"),
    ("住所", "住处"),
    ("居所", "住处"),
    ("迁居", "搬家"),
    ("夜宵", "宵夜"),
    ("零糖", "无糖"),
    ("头衔", "职位"),
    ("伴侣", "对象"),
    ("预算", "费用"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Slot {
    Reason,
    Price,
    Contact,
    Weight,
    Address,
    Color,
    Date,
    DateAndEntrance,
}
impl Slot {
    fn terms(self) -> &'static [&'static str] {
        match self {
            Self::Reason => &["因为", "原因", "缘由", "缘故", "由于", "出于"],
            Self::Price => &["费用", "价格", "花费", "多少钱", "元", "预算"],
            Self::Contact => &["联系方式", "电话号码", "手机号码", "邮箱"],
            Self::Weight => &["重量", "体重", "公斤", "千克"],
            Self::Address => &["地址", "住处", "住所", "居所", "搬到", "位于", "坐落"],
            Self::Color => &[
                "颜色", "蓝色", "红色", "绿色", "黄色", "紫色", "白色", "黑色", "粉色", "橙色",
                "灰色",
            ],
            Self::Date | Self::DateAndEntrance => {
                &["时间", "那天", "星期", "周", "日", "月", "点", "号", "-"]
            }
        }
    }
    fn requested(q: &str) -> Option<Self> {
        if contains_any(q, &["几点", "什么时候"]) && contains_any(q, &["哪个入口", "哪个门进"])
        {
            return Some(Self::DateAndEntrance);
        }
        [
            (
                Self::Reason,
                &["为什么", "为何", "原因", "缘由", "缘故"][..],
            ),
            (Self::Price, &["多少钱", "价格", "费用"][..]),
            (
                Self::Contact,
                &["联系方式", "电话号码", "手机号码", "邮箱是"][..],
            ),
            (Self::Weight, &["多重", "体重多少", "重量多少"][..]),
            (
                Self::Address,
                &["住所", "居所", "地址", "哪里住", "住在哪"][..],
            ),
            (Self::Color, &["什么颜色", "哪个颜色"][..]),
            (Self::Date, &["哪天", "几点", "什么时候", "什么日期"][..]),
        ]
        .into_iter()
        .find_map(|(slot, terms)| contains_any(q, terms).then_some(slot))
    }
    fn covered(self, text: &str, anchor: Option<&str>) -> bool {
        if field::unavailable(text) {
            return false;
        }
        if self == Self::DateAndEntrance {
            return anchor.is_some_and(|name| field::meeting_and_entrance(text, name));
        }
        if self == Self::Reason {
            if text.trim_end().ends_with(['?', '？'])
                || contains_any(
                    text,
                    &["可能是因为", "假设", "猜测", "不知道原因", "原因不明"],
                )
            {
                return false;
            }
            return self.terms().iter().any(|word| {
                text.split_once(word).is_some_and(|(_, rest)| {
                    rest.trim_matches(|c: char| !c.is_alphanumeric())
                        .chars()
                        .count()
                        >= 2
                })
            });
        }
        if self == Self::Date {
            return explicit_date(text).is_some()
                || contains_any(text, &["今天", "昨天", "明天", "前天", "后天"])
                || ["周", "星期"].into_iter().any(|week| {
                    text.match_indices(week).any(|(at, _)| {
                        text[at + week.len()..]
                            .starts_with(|c: char| "一二三四五六天日".contains(c))
                    })
                })
                || text.chars().zip(text.chars().skip(1)).any(|(n, unit)| {
                    (n.is_ascii_digit() || "一二三四五六七八九十半两".contains(n))
                        && "点月日号".contains(unit)
                });
        }
        contains_any(text, self.terms())
    }
}

fn contains_any(s: &str, terms: &[&str]) -> bool {
    terms.iter().any(|word| s.contains(word))
}

const RECALL_PREFIXES: &[&str] = &[
    "你还记得",
    "你记得",
    "还记得",
    "记得",
    "帮我回忆",
    "我想问",
    "请问",
];
const TIME_PREFIXES: &[&str] = &[
    "上一回",
    "上一次",
    "上次",
    "以前",
    "之前",
    "先前",
    "那次",
    "当时",
    "现在",
    "目前",
    "当前",
    "如今",
];

fn question_body(text: &str) -> &str {
    let text = text.trim_start();
    // A recall instruction can follow a declaration about this conversation
    // or introduce the actual question after a colon.
    let text = text
        .split_once(['。', '.', '！', '!'])
        .filter(|(_, rest)| {
            RECALL_PREFIXES
                .iter()
                .any(|p| rest.trim_start().starts_with(p))
        })
        .map_or(text, |(_, rest)| rest.trim_start());
    let text = text
        .split_once(['：', ':'])
        .filter(|(intro, _)| {
            intro.starts_with("请查证")
                || intro.starts_with("请核对")
                || intro.starts_with("帮我查证")
        })
        .map_or(text, |(_, rest)| rest);
    let text = text.trim_start_matches(|c: char| c.is_whitespace() || "，、：,".contains(c));
    RECALL_PREFIXES
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
        .trim_start_matches(|c: char| c.is_whitespace() || "，、：,：".contains(c))
}

fn han(c: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&c)
}

fn topic_prefix(topic: &str) -> Option<&str> {
    let end = topic.char_indices().nth(4)?.0;
    topic[..end].chars().all(han).then_some(&topic[..end])
}

fn verified_reference<'a>(text: &str, topic: &'a str) -> Option<&'a str> {
    if mentions(text, topic) {
        return Some(topic);
    }
    let prefix = topic_prefix(topic)?;
    // A longer literal match keeps the branch or team in a scoped name.
    // One partial character beyond the base is not an independent name.
    let rest = &topic[prefix.len()..];
    text.match_indices(prefix)
        .map(|(start, _)| {
            let query_tail = &text[start + prefix.len()..];
            let shared = rest
                .chars()
                .zip(query_tail.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum::<usize>();
            if shared >= 2 * '字'.len_utf8() {
                &topic[..prefix.len() + shared]
            } else {
                prefix
            }
        })
        .max_by_key(|reference| reference.len())
}

fn reconcile_reference(inferred: &str, verified: Option<&str>) -> String {
    let inferred = normalize(inferred);
    let Some((name, tail)) =
        verified.and_then(|name| inferred.strip_prefix(name).map(|tail| (name, tail)))
    else {
        return inferred;
    };
    if let Some(field_at) = field::inferred_field_start(tail) {
        return format!("{name}{}", &tail[..field_at]);
    }
    inferred
}

pub(crate) fn missing_subject(text: &str) -> bool {
    let text = question_body(text);
    if contains_any(text, &["另一个", "换个话题"]) {
        return false;
    }
    let text = text.strip_prefix('我').unwrap_or(text);
    [
        "它",
        "那个",
        "这个",
        "那件事",
        "这件事",
        "那里",
        "他为什么",
        "她为什么",
        "他叫什么",
        "她叫什么",
        "上一次",
        "上一回",
        "上次",
        "那次",
        "先前",
        "以前",
    ]
    .iter()
    .any(|prefix| text.starts_with(prefix))
}

/// An explicit leading reference is grounded in the original question. A
/// common action or category later in the sentence cannot substitute for it.
fn leading_reference(text: &str) -> Option<(String, bool)> {
    let body = question_body(text);
    if let Some(topic) = field::overview_topic(body) {
        return Some((normalize(topic), true));
    }
    let had_recall_cue = body != text.trim_start();
    let body = explicit_date(body)
        .and_then(|(_, date)| body.strip_prefix(date))
        .unwrap_or(body)
        .trim_start();
    let body = TIME_PREFIXES
        .iter()
        .find_map(|prefix| body.strip_prefix(prefix))
        .unwrap_or(body)
        .trim_start_matches(|c: char| c.is_whitespace() || "，、：,".contains(c));
    if !(had_recall_cue
        || text.trim_end().ends_with(['?', '？'])
        || TIME_PREFIXES
            .iter()
            .any(|prefix| text.trim_start().starts_with(prefix)))
        || [
            "的",
            "我",
            "你",
            "他",
            "她",
            "它",
            "如何",
            "为什么",
            "什么时候",
            "哪里",
            "哪个",
            "哪些",
            "几",
            "用什么",
            "要交",
            "交给",
            "有什么",
            "喜欢",
            "偏好",
            "是不是",
        ]
        .iter()
        .any(|prefix| body.starts_with(prefix))
    {
        return None;
    }
    let subject_end = [
        "项目现在的进展",
        "项目当前的进展",
        "项目目前的进展",
        "现在的进展",
        "当前的进展",
        "目前的进展",
        "的",
        "上次",
        "上回",
        "之前",
        "先前",
        "那次",
        "当时",
        "偏好",
    ]
    .iter()
    .filter_map(|marker| body.find(marker))
    .min();
    if let Some(at) = subject_end {
        let subject = body[..at].trim();
        if (2..=24).contains(&subject.chars().count()) && subject.chars().all(han) {
            return Some((normalize(subject), true));
        }
    }
    let interrogative = [
        "几点",
        "几时",
        "哪天",
        "什么时候",
        "哪里",
        "在哪",
        "哪儿",
        "多重",
    ]
    .iter()
    .filter_map(|word| body.find(word))
    .min();
    if let Some(at) = interrogative {
        let subject = body[..at].trim();
        if (2..4).contains(&subject.chars().count()) && subject.chars().all(han) {
            return Some((normalize(subject), true));
        }
    }
    if Slot::requested(body)
        .is_some_and(|slot| slot.terms().iter().any(|term| body.starts_with(term)))
    {
        return None;
    }
    topic_prefix(body).map(|subject| (normalize(subject), false))
}

fn stated_focus(text: &str) -> Option<String> {
    let topic = [
        "我们接着说",
        "我们继续聊",
        "我们再聊",
        "接着说",
        "继续聊",
        "说回",
        "话题是",
    ]
    .iter()
    .find_map(|prefix| text.trim_start().strip_prefix(prefix))?
    .trim_start()
    .split(['。', '，', '！', '？', ',', ';', '；'])
    .next()?
    .trim();
    ((2..=24).contains(&topic.chars().count())
        && topic.chars().all(han)
        && !contains_any(topic, &["和", "以及", "或者"]))
    .then(|| normalize(topic))
}

fn explicit_date(text: &str) -> Option<(NaiveDate, &str)> {
    for (start, _) in text.match_indices(|c: char| c.is_ascii_digit()) {
        if text[..start].ends_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        for (end, c) in text[start..].char_indices().take(12) {
            if c != '日' && end != 10 {
                continue;
            }
            let end = start + end + if c == '日' { c.len_utf8() } else { 0 };
            let candidate = &text[start..end];
            let fmt = if c == '日' {
                "%Y年%m月%d日"
            } else {
                "%Y-%m-%d"
            };
            if candidate.starts_with(|c: char| c.is_ascii_digit()) {
                if let Ok(day) = NaiveDate::parse_from_str(candidate, fmt) {
                    return Some((day, candidate));
                }
            }
        }
        if let Some(candidate) = text.get(start..start + 10) {
            if let Ok(day) = NaiveDate::parse_from_str(candidate, "%Y-%m-%d") {
                return Some((day, candidate));
            }
        }
    }
    None
}

fn day_bounds(day: NaiveDate) -> Option<(String, String)> {
    let local = |d: NaiveDate| {
        Local
            .from_local_datetime(&d.and_hms_opt(0, 0, 0)?)
            .earliest()
            .map(|d| d.to_rfc3339())
    };
    Some((local(day)?, local(day.checked_add_days(Days::new(1))?)?))
}

fn names(text: &str) -> Vec<String> {
    let ascii = text
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
        .filter(|s| {
            s.len() >= 2
                && s.len() <= 32
                && s.as_bytes()[0].is_ascii_alphabetic()
                && (s.as_bytes()[0].is_ascii_uppercase() || s.bytes().any(|b| b.is_ascii_digit()))
        });
    let quoted = text
        .split('「')
        .skip(1)
        .filter_map(|s| s.split_once('」').map(|(n, _)| n))
        .filter(|n| (2..=16).contains(&n.chars().count()));
    ascii.chain(quoted).map(normalize).collect()
}

fn mentions(text: &str, anchor: &str) -> bool {
    if anchor.is_ascii() {
        text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_')
            .any(|word| word.eq_ignore_ascii_case(anchor))
    } else {
        normalize(text).contains(anchor)
    }
}

pub(crate) fn recent_user_focus(
    store: &MemoryStore<'_>,
    scope: &BotScope,
    conversation: &str,
) -> Result<Vec<String>> {
    let rs = store.conn.prepare(
        "SELECT u.id,a.id FROM messages u JOIN messages a ON a.conversation_id=u.conversation_id
         AND a.turn_id=u.turn_id AND a.role='assistant'
         JOIN conversations c ON c.id=u.conversation_id
         WHERE c.bot_id=?1 AND c.id=?2 AND u.role='user'
         AND a.status IN ('complete','stopped') AND length(a.content)>0
         ORDER BY u.seq DESC LIMIT 16"
    )?.query_map(params![scope.id(), conversation], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let view = store.read_view(
        scope,
        &ReadRequest {
            memory_ids: vec![],
            message_ids: rs
                .iter()
                .flat_map(|(u, a)| [u.clone(), a.clone()])
                .collect(),
            limit: 32,
        },
    )?;
    Ok(rs
        .into_iter()
        .filter_map(|(u, a)| {
            if !view
                .messages
                .iter()
                .any(|m| m.id == a && !remote::contains_credential(&m.content))
            {
                return None;
            }
            view.messages
                .iter()
                .find(|m| m.id == u && !remote::contains_credential(&m.content))
                .map(|m| m.content.clone())
        })
        .take(FOCUS_TURNS)
        .collect())
}

#[derive(Clone, Debug)]
pub(crate) struct QueryPlan {
    original: String,
    pub(super) rewrite: Option<String>,
    pub(super) anchor: Option<String>,
    focus_qualifier: Option<String>,
    #[cfg(test)]
    pub(super) entity_candidates: Vec<String>,
    ambiguous: bool,
    unresolved: bool,
    pub(crate) historical: bool,
    slot: Option<Slot>,
    requested_field: Option<RequestedField>,
    recorded: Option<(String, String)>,
    event_day: Option<NaiveDate>,
    read_history: bool,
    restricted: bool,
}

impl QueryPlan {
    pub(crate) fn build(
        store: &MemoryStore<'_>,
        scope: &BotScope,
        text: &str,
        recent: &[String],
    ) -> Result<Self> {
        let original = text.trim().to_owned();
        let slot = Slot::requested(&original);
        let date = explicit_date(&original);
        let recorded = date
            .filter(|(_, literal)| {
                original.trim() == *literal
                    || contains_any(
                        &original,
                        &["原文", "记录", "聊天", "会话", "写过", "说过", "提过"],
                    )
            })
            .and_then(|(day, _)| day_bounds(day));
        let event_day = date.filter(|_| recorded.is_none()).map(|(day, _)| day);
        let current = contains_any(&original, &["现在", "当前", "现况", "目前", "如今"])
            && !contains_any(&original, &["分别", "对比", "相比", "有什么变化"]);
        let overview = field::overview_topic(question_body(&original)).is_some();
        let historical = !current
            && !overview
            && (date.is_some()
                || contains_any(
                    &original,
                    &[
                        "以前",
                        "之前",
                        "过去",
                        "当时",
                        "那天",
                        "那次",
                        "上次",
                        "说过",
                        "日期",
                        "哪天",
                        "什么时候",
                        "原文",
                        "查证",
                        "曾经",
                    ],
                ));
        let restricted =
            remote::contains_credential(text) || store.matches_restricted_text(scope, text)?;
        let mut rows = store.conn.prepare(
            "SELECT topic_key,id FROM memory_items WHERE bot_id=?1 AND topic_key IS NOT NULL
            AND length(topic_key) BETWEEN 2 AND 32 AND status IN ('active','superseded')
            AND (instr(lower(?2),lower(topic_key))>0
               OR (length(topic_key)>4 AND instr(?2,substr(topic_key,1,4))>0))
            ORDER BY length(topic_key) DESC LIMIT 32",
        )?;
        let restrictions = store.restrictions(scope)?;
        let known = |s: &str| -> Result<Vec<String>> {
            let mut out = names(s);
            let mut matches = rows.query(params![scope.id(), s])?;
            let text = normalize(s);
            while let Some(row) = matches.next()? {
                let topic = normalize(&row.get::<_, String>(0)?);
                let name = verified_reference(&text, &topic);
                if let Some(name) = name.filter(|name| !out.iter().any(|n| n == name)) {
                    let item = store.inspect(scope, &row.get::<_, String>(1)?)?;
                    if store.memory_allowed(scope, &item, &restrictions)? {
                        out.push(name.to_owned());
                    }
                }
            }
            out.sort_by_key(|a| std::cmp::Reverse(a.len()));
            let mut independent = Vec::<String>::new();
            for t in out {
                if !independent.iter().any(|name| mentions(name, &t)) {
                    independent.push(t);
                }
            }
            Ok(independent)
        };
        let mut known = known;
        let follow = missing_subject(&original);
        let mut anchors = if restricted {
            vec![]
        } else {
            known(&original)?
        };
        let reference = (!restricted)
            .then(|| leading_reference(&original))
            .flatten();
        let explicit = reference.as_ref().filter(|(_, explicit)| *explicit);
        let resolve_followup = follow && anchors.is_empty() && date.is_none() && !restricted;
        if resolve_followup {
            // Most recent explicit user subject wins across turns. Multiple
            // subjects in that turn stay ambiguous. Never use assistant text.
            let mut remaining = 1200;
            for turn in recent.iter().take(FOCUS_TURNS) {
                let count = turn.chars().count().min(remaining);
                let prefix = turn.chars().take(count).collect::<String>();
                anchors = known(&prefix)?;
                if let Some(topic) = stated_focus(&prefix) {
                    if anchors.is_empty() || anchors.iter().all(|prior| mentions(&topic, prior)) {
                        anchors = vec![topic];
                    }
                }
                remaining -= count;
                if !anchors.is_empty()
                    || remaining == 0
                    || contains_any(&prefix, &["换个话题", "另外一件事", "不谈这个", "我们改聊"])
                {
                    break;
                }
            }
        }
        // A leading noun after a time cue may name the requested field. When
        // only the recent turn identifies the entity, the original noun can
        // narrow the evidence for that entity but cannot replace the entity.
        let uses_recent = resolve_followup && !anchors.is_empty();
        let ambiguous = follow && anchors.len() > 1;
        let focus_qualifier = uses_recent
            .then(|| explicit.map(|(name, _)| name.clone()))
            .flatten();
        #[cfg(test)]
        let entity_candidates = anchors.clone();
        let anchor = if ambiguous {
            None
        } else if let Some((name, _)) = explicit.filter(|_| !uses_recent) {
            Some(reconcile_reference(
                name,
                (anchors.len() == 1).then(|| anchors[0].as_str()),
            ))
        } else if anchors.len() == 1 {
            anchors.pop()
        } else if anchors.is_empty() {
            reference.map(|(name, _)| name)
        } else {
            None
        };
        let unresolved = follow && anchor.is_none() && date.is_none();
        let requested_field = if !ambiguous && !restricted && recorded.is_none() {
            let body = question_body(&original);
            let body = date
                .and_then(|(_, date)| body.strip_prefix(date))
                .map_or(body, |rest| question_body(rest.trim_start()));
            let body = TIME_PREFIXES
                .iter()
                .find_map(|prefix| body.strip_prefix(prefix))
                .unwrap_or(body);
            RequestedField::requested(body, anchor.as_deref(), slot.is_some())
        } else {
            None
        };
        let mut alternate = date.filter(|_| recorded.is_some()).map_or_else(
            || original.clone(),
            |(_, s)| {
                original
                    .replace(s, "")
                    .trim_matches(|c: char| c.is_whitespace() || "，。？！?,.!".contains(c))
                    .into()
            },
        );
        if recorded.is_some()
            && [
                "的聊天",
                "聊天记录",
                "的聊天记录",
                "有哪些记录",
                "原文",
                "说过什么",
                "的原文",
                "",
            ]
            .contains(&alternate.as_str())
        {
            alternate.clear();
        }
        let mut added = Vec::new();
        if let Some(name) = &anchor {
            if !mentions(&original, name) {
                added.push(name.as_str());
            }
        }
        for &(a, b) in PARAPHRASES {
            if original.contains(a) && !original.contains(b) {
                added.push(b);
            }
            if original.contains(b) && !original.contains(a) {
                added.push(a);
            }
        }
        if slot == Some(Slot::Reason) {
            added.extend(["因为", "原因"]);
        }
        if !added.is_empty() {
            alternate = format!(
                "{alternate} {}",
                added.into_iter().take(5).collect::<Vec<_>>().join(" ")
            );
        }
        let rewrite = (!restricted && alternate != original).then_some(alternate);
        Ok(Self {
            original,
            rewrite,
            anchor,
            focus_qualifier,
            #[cfg(test)]
            entity_candidates,
            ambiguous,
            unresolved,
            historical,
            slot,
            requested_field,
            recorded,
            event_day,
            read_history: historical || !current,
            restricted,
        })
    }

    pub(super) fn semantic_queries(&self) -> Vec<String> {
        if self.ambiguous
            || self.unresolved
            || self.restricted
            || self.recorded.is_some()
            || self.original.chars().count() < 4
            || self.original.len() > 4096
            || self.anchor.is_none() && self.slot.is_none() && !self.historical
        {
            return vec![];
        }
        std::iter::once(&self.original)
            .chain(self.rewrite.iter())
            .map(|text| text.chars().take(256).collect())
            .collect()
    }

    fn evidence_text(&self, text: &str) -> bool {
        self.qualifies_subject(text)
            && self
                .slot
                .is_none_or(|slot| slot.covered(text, self.anchor.as_deref()))
    }

    fn qualifies_subject(&self, text: &str) -> bool {
        matches_subject(
            text,
            self.anchor.as_deref(),
            self.focus_qualifier.as_deref(),
        )
    }

    fn qualifies_memory(&self, item: &MemoryItem) -> bool {
        self.qualifies_subject(&item.content)
            || item
                .topic_key
                .as_ref()
                .is_some_and(|topic| self.qualifies_subject(topic))
    }

    fn qualifies_history_time(&self, item: &HistoryExcerpt) -> bool {
        if let Some((from, to)) = &self.recorded {
            let parse = |s: &str| chrono::DateTime::parse_from_rfc3339(s).ok();
            return parse(&item.recorded_at)
                .zip(parse(from).zip(parse(to)))
                .is_some_and(|(at, (a, b))| a <= at && at < b);
        }
        self.event_day
            .is_none_or(|day| explicit_date(&item.text).is_some_and(|(date, _)| day == date))
    }

    fn explicit_event(&self, item: &MemoryItem) -> bool {
        self.event_day.is_none_or(|day| {
            let parsed = |date: Option<&str>| {
                date.and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                    .map(|d| d.date_naive())
            };
            match (
                parsed(item.occurred_start.as_deref()),
                parsed(item.occurred_end.as_deref()),
            ) {
                (Some(a), Some(b)) => a <= day && day <= b,
                (Some(a), None) | (None, Some(a)) => a == day,
                _ => {
                    let parse = |date: Option<&str>| {
                        date.and_then(|d| chrono::DateTime::parse_from_rfc3339(d).ok())
                    };
                    let valid_from = parse(item.valid_from.as_deref());
                    let valid_to = parse(item.valid_to.as_deref());
                    if valid_from.is_some() || valid_to.is_some() {
                        let Some((a, b)) = day_bounds(day) else {
                            return false;
                        };
                        let (Ok(a), Ok(b)) = (
                            chrono::DateTime::parse_from_rfc3339(&a),
                            chrono::DateTime::parse_from_rfc3339(&b),
                        ) else {
                            return false;
                        };
                        valid_from.is_none_or(|from| from < b) && valid_to.is_none_or(|to| to > a)
                    } else {
                        explicit_date(&item.content).is_some_and(|(d, _)| d == day)
                    }
                }
            }
        })
    }
}

pub(crate) struct TurnRecall {
    pub(crate) memory: RecallSet,
    pub(crate) history: HistoryRecall,
    pub(crate) neighbor: Option<(String, HistoryExcerpt)>,
    pub(crate) note: Option<&'static str>,
    pub(crate) budget: RecallBudget,
}

#[derive(Clone, Debug)]
pub(crate) struct RecallBudget {
    remaining: u8,
    elapsed: Duration,
    anchor: Option<String>,
    focus_qualifier: Option<String>,
    slot: Option<Slot>,
    requested_field: Option<RequestedField>,
    historical: bool,
    visited: HashSet<String>,
}
impl Default for RecallBudget {
    fn default() -> Self {
        Self {
            remaining: 0,
            elapsed: Duration::ZERO,
            anchor: None,
            focus_qualifier: None,
            slot: None,
            requested_field: None,
            historical: false,
            visited: HashSet::new(),
        }
    }
}
impl RecallBudget {
    /// A locally assembled context has no preflight budget. Allow one initial
    /// scoped tool search; remotely prepared contexts install their own budget.
    pub(crate) fn local_lookup() -> Self {
        Self {
            remaining: supplementary_limit().min(1),
            elapsed: Duration::ZERO,
            anchor: None,
            focus_qualifier: None,
            slot: None,
            requested_field: None,
            historical: true,
            visited: HashSet::new(),
        }
    }

    pub(crate) fn claim(&mut self, query: &str) -> bool {
        if self.remaining == 0
            || self.elapsed >= READ_BUDGET
            || self.anchor.as_ref().is_some_and(|a| !mentions(query, a))
            || self
                .focus_qualifier
                .as_ref()
                .is_some_and(|f| !mentions(query, f))
            || self
                .slot
                .zip(Slot::requested(query))
                .is_some_and(|(needed, proposed)| needed != proposed)
            || !self.historical
                && contains_any(query, &["以前", "之前", "当时", "过去", "曾经", "上次"])
            || !self.visited.insert(content_digest(&normalize(query)))
        {
            return false;
        }
        self.remaining -= 1;
        true
    }
    pub(crate) fn matching_memory(&self, item: &MemoryItem) -> bool {
        if !supports_memory_field(&self.requested_field, item, self.anchor.as_deref()) {
            return false;
        }
        if self.focus_qualifier.is_some() {
            return (matches_subject(
                &item.content,
                self.anchor.as_deref(),
                self.focus_qualifier.as_deref(),
            ) || item.topic_key.as_ref().is_some_and(|topic| {
                matches_subject(
                    topic,
                    self.anchor.as_deref(),
                    self.focus_qualifier.as_deref(),
                )
            })) && self
                .slot
                .is_none_or(|s| s.covered(&item.content, self.anchor.as_deref()));
        }
        self.anchor.as_ref().is_none_or(|a| {
            mentions(&item.content, a)
                || item
                    .topic_key
                    .as_ref()
                    .is_some_and(|topic| normalize(topic) == *a)
        }) && self
            .slot
            .is_none_or(|s| s.covered(&item.content, self.anchor.as_deref()))
    }
    pub(crate) fn matching_history(&self, item: &HistoryExcerpt) -> bool {
        item.role == "user"
            && supports_requested_field(&self.requested_field, &item.text, self.anchor.as_deref())
            && matches_subject(
                &item.text,
                self.anchor.as_deref(),
                self.focus_qualifier.as_deref(),
            )
            && self
                .slot
                .is_none_or(|s| s.covered(&item.text, self.anchor.as_deref()))
    }
    pub(crate) fn finish(&mut self, spent: Duration) {
        self.elapsed += spent;
        // Agent supplementary results can fill this turn's one tracked gap.
        self.remaining = 0;
    }
}

fn supplementary_limit() -> u8 {
    std::env::var("HINO_MEMORY_FOLLOWUPS")
        .ok()
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|n| *n <= 3)
        .unwrap_or(1)
}

fn matches_subject(text: &str, anchor: Option<&str>, field: Option<&str>) -> bool {
    let Some((anchor, field)) = anchor.zip(field) else {
        return anchor.or(field).is_none_or(|name| mentions(text, name));
    };
    // Require both in the same clause. A separate reference to another entity
    // cannot supply the field for the selected subject.
    text.split(['，', '。', '；', '！', '？', ',', '.', ';', '!', '?', '\n'])
        .any(|clause| mentions(clause, anchor) && mentions(clause, field))
}

fn supports_requested_field(
    field: &Option<RequestedField>,
    text: &str,
    anchor: Option<&str>,
) -> bool {
    field
        .as_ref()
        .is_none_or(|field| field.covered(text, anchor))
}

fn supports_memory_field(
    field: &Option<RequestedField>,
    item: &MemoryItem,
    anchor: Option<&str>,
) -> bool {
    field.as_ref().is_none_or(|field| {
        field.covered(&item.content, anchor)
            || (item.kind == MemoryKind::Fact
                && item.epistemic == Epistemic::Asserted
                && field.scoped_value(&item.content, item.topic_key.as_deref(), anchor))
    })
}

pub(crate) fn recall(
    store: &MemoryStore<'_>,
    scope: &BotScope,
    plan: &QueryPlan,
    dense: &super::embedding::DenseHits,
) -> Result<TurnRecall> {
    let start = Instant::now();
    let versions = store.versions(scope)?;
    let mut memory = RecallSet {
        items: vec![],
        versions,
        index_pending: false,
    };
    let mut history = HistoryRecall {
        items: vec![],
        complete: true,
        versions,
    };
    let mut neighbor = None;
    let mut note = None;
    let mut budget = RecallBudget::default();
    if plan.ambiguous {
        note = Some(AMBIGUOUS);
    } else if plan.unresolved {
        note = Some(INSUFFICIENT);
    } else if !plan.restricted && !plan.original.is_empty() && plan.original.len() <= 4096 {
        let empty_rewrite =
            plan.recorded.is_some() && plan.rewrite.as_ref().is_some_and(|s| s.trim().is_empty());
        let mut memory_runs = Vec::new();
        let mut history_runs = Vec::new();
        for query in std::iter::once(&plan.original).chain(plan.rewrite.iter()) {
            if empty_rewrite && !query.is_empty() {
                continue;
            }
            if plan.recorded.is_none() {
                let found = MemoryRetriever::search_candidates(
                    store,
                    scope,
                    query,
                    10,
                    &dense.memory,
                    plan.historical,
                    plan.event_day,
                )?;
                memory.index_pending |= found.index_pending;
                memory_runs.push(found.items);
            }
            if plan.read_history
                && (plan.historical
                    || memory_runs.iter().all(Vec::is_empty)
                    || plan.slot.is_some()
                    || plan.anchor.is_some())
            {
                let mut q = HistoryQuery::new(query);
                if let Some((from, to)) = &plan.recorded {
                    q.from = Some(from.clone());
                    q.to = Some(to.clone());
                }
                let found = HistoryRetriever::search(store, scope, &q, 10)?;
                history.complete &= found.complete;
                history_runs.push(found.items);
            }
        }
        if plan.historical && plan.slot == Some(Slot::DateAndEntrance) && plan.recorded.is_none() {
            if let Some(anchor) = &plan.anchor {
                // A question naming several fields can crowd the subject out
                // of lexical top-K. Use the subject for a second history run
                // and require all the original fields below.
                let found = HistoryRetriever::search(store, scope, &HistoryQuery::new(anchor), 10)?;
                history.complete &= found.complete;
                history_runs.push(found.items);
            }
        }
        memory.items = fuse(memory_runs, |item| &item.memory.id);
        let anchored_candidate = plan.anchor.is_some()
            && memory
                .items
                .iter()
                .any(|i| plan.qualifies_memory(&i.memory));
        memory.items.retain(|item| {
            super::cognition_rules::matches_query(&item.memory, &plan.original, plan.historical)
                && plan.explicit_event(&item.memory)
                && supports_memory_field(
                    &plan.requested_field,
                    &item.memory,
                    plan.anchor.as_deref(),
                )
                && plan.slot.is_none_or(|s| {
                    s.covered(&item.memory.content, plan.anchor.as_deref())
                        && (s != Slot::Reason || item.memory.epistemic == Epistemic::Asserted)
                })
                && plan.qualifies_memory(&item.memory)
        });
        if dense.has_history() && plan.read_history && (plan.historical || memory.items.is_empty())
        {
            let hits = HistoryRetriever::dense(store, scope, &dense.history)?;
            history_runs.push(hits);
        }
        let raw = fuse(history_runs, |item| &item.message_id);
        let anchored_candidate = anchored_candidate
            || plan.anchor.is_some()
                && raw
                    .iter()
                    .any(|h| h.role == "user" && plan.qualifies_subject(&h.text));
        let mut pending = None;
        for h in raw {
            if !plan.qualifies_history_time(&h) {
                continue;
            }
            if !plan.qualifies_subject(&h.text) {
                continue;
            }
            if h.role != "user" && plan.recorded.is_none() {
                continue;
            }
            if !supports_requested_field(&plan.requested_field, &h.text, plan.anchor.as_deref()) {
                continue;
            }
            let missing = plan
                .slot
                .is_some_and(|s| !s.covered(&h.text, plan.anchor.as_deref()));
            if missing && plan.slot == Some(Slot::DateAndEntrance) {
                continue;
            }
            let short_context = plan.historical
                && plan.slot.is_none()
                && h.text.chars().count() < 18
                && contains_any(
                    &plan.original,
                    &["哪天", "几点", "什么时候", "入口", "哪个门", "颜色", "什么"],
                );
            if missing || short_context {
                if pending.is_none() {
                    pending = Some(h);
                }
            } else {
                history.items.push(h);
            }
        }
        let mut remaining = supplementary_limit();
        if let Some(h) = pending {
            if remaining > 0
                && memory.items.is_empty()
                && history.items.is_empty()
                && start.elapsed() < READ_BUDGET
            {
                remaining -= 1;
                let context = store.history_neighbors(scope, &h)?;
                let useful = context.into_iter().find(|n| {
                    n.role == "user"
                        && !remote::contains_credential(&n.text)
                        && plan.slot.is_some_and(|slot| slot.covered(&n.text, plan.anchor.as_deref()))
                        // The checked adjacent user excerpt supplies the slot;
                        // the first excerpt retains the subject for the group.
                        && names(&n.text).iter().all(|name| {
                            plan.anchor.as_ref().is_none_or(|anchor| mentions(anchor, name))
                        })
                        && plan.qualifies_history_time(n)
                });
                if let Some(n) = useful.filter(|_| plan.slot.is_some()) {
                    neighbor = Some((h.message_id.clone(), n));
                    history.items.push(h);
                } else if plan.slot.is_none() {
                    history.items.push(h);
                } else {
                    // Retain the gap only if the checked neighbor search left
                    // another scoped evidence branch for a subsequent tool call.
                    remaining = 0;
                }
            }
        }
        if plan.historical {
            history.items.truncate(LIMIT);
            memory.items.truncate(LIMIT - history.items.len());
        } else {
            memory.items.truncate(LIMIT);
            history.items.truncate(LIMIT - memory.items.len());
        }
        let insufficient = memory.items.is_empty() && history.items.is_empty();
        if insufficient && (plan.historical || plan.slot.is_some() || plan.anchor.is_some()) {
            note = Some(INSUFFICIENT);
        }
        if insufficient
            && anchored_candidate
            && plan.slot.is_some()
            && plan.event_day.is_none()
            && plan.recorded.is_none()
        {
            budget = RecallBudget {
                remaining,
                elapsed: start.elapsed(),
                anchor: plan.anchor.clone(),
                focus_qualifier: plan.focus_qualifier.clone(),
                slot: plan.slot,
                requested_field: plan.requested_field.clone(),
                historical: plan.historical,
                visited: std::iter::once(&plan.original)
                    .chain(plan.rewrite.iter())
                    .map(|q| content_digest(&normalize(q)))
                    .collect(),
            };
        }
    }
    Ok(TurnRecall {
        memory,
        history,
        neighbor,
        note,
        budget,
    })
}

fn fuse<T>(runs: Vec<Vec<T>>, key: impl Fn(&T) -> &str) -> Vec<T> {
    let mut scored = std::collections::HashMap::<String, (T, f64)>::new();
    for run in runs {
        for (rank, item) in run.into_iter().enumerate() {
            let (_, contribution) = scored.entry(key(&item).to_owned()).or_insert((item, 0.0));
            *contribution += 1.0 / (60 + rank) as f64;
        }
    }
    let mut entries = scored.into_iter().collect::<Vec<_>>();
    entries.sort_by(|(ka, (_, a)), (kb, (_, b))| b.total_cmp(a).then_with(|| ka.cmp(kb)));
    entries.into_iter().map(|(_, (item, _))| item).collect()
}

pub(crate) fn history_lookup(
    store: &MemoryStore<'_>,
    scope: &BotScope,
    query: &HistoryQuery,
    dense: &super::embedding::DenseHits,
) -> Result<HistoryRecall> {
    // The history UI searches recording times and keeps its literal contract.
    let mut found = HistoryRetriever::search(store, scope, query, 10)?;
    if query.from.is_none() && query.to.is_none() && dense.has_history() {
        let plan = QueryPlan::build(store, scope, &query.text, &[])?;
        let mut extra = HistoryRetriever::dense(store, scope, &dense.history)?;
        extra.retain(|h| plan.evidence_text(&h.text));
        found.items = fuse(vec![found.items, extra], |h| &h.message_id);
        found.items.truncate(10);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{db::Db, models::id};

    #[test]
    fn explicit_date_keeps_record_time_and_open_validity_end_distinct() {
        let db = Db::memory().unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let (_, end) = day_bounds(NaiveDate::from_ymd_opt(2030, 7, 19).unwrap()).unwrap();
        let (start, _) = day_bounds(NaiveDate::from_ymd_opt(2030, 7, 19).unwrap()).unwrap();
        for (body, topic, a, b) in [
            ("云桥入口是铜门", "云桥", None, Some(start.clone())),
            (
                "云桥入口是银门",
                "云桥",
                Some(start.clone()),
                Some(end.clone()),
            ),
            ("莲塘入口是铁门", "莲塘", Some(start), Some(end)),
        ] {
            let mut draft = MemoryDraft::fact(body, vec![]);
            draft.topic_key = Some(topic.into());
            draft.valid_from = a;
            draft.valid_to = b;
            store
                .apply_user_mutation(
                    &scope,
                    UserMutation::Add {
                        operation_id: id(),
                        draft,
                    },
                )
                .unwrap();
        }
        let query = QueryPlan::build(&store, &scope, "2030-07-19 云桥入口在哪？", &[]).unwrap();
        let result = recall(&store, &scope, &query, &Default::default()).unwrap();
        let values = result
            .memory
            .items
            .iter()
            .map(|i| i.memory.content.as_str())
            .collect::<Vec<_>>();
        assert_eq!(values, ["云桥入口是银门"]);
        let recorded = QueryPlan::build(&store, &scope, "2030年7月19日的聊天记录", &[]).unwrap();
        assert!(recorded.recorded.is_some());
        assert!(recorded.rewrite.as_deref().is_some_and(str::is_empty));
        assert!(recorded.semantic_queries().is_empty());
    }

    #[test]
    fn absence_of_an_independent_consistent_branch_closes_tool_followup() {
        let db = Db::memory().unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let query = QueryPlan::build(&store, &scope, "Hino 上次为什么停更？", &[]).unwrap();
        let mut result = recall(&store, &scope, &query, &Default::default()).unwrap();
        assert!(!result.budget.claim("Hino 上次后来为什么停止了"));
    }

    #[test]
    fn shared_words_and_semantic_candidates_cannot_supply_a_different_entity() {
        let db = Db::memory().unwrap();
        let store = db.memory_store();
        let scope = store.scope("hino").unwrap();
        let mut draft = MemoryDraft::fact("蓝汀潮标站上次中止，因为缺少值班员。", vec![]);
        draft.topic_key = Some("蓝汀潮标站".into());
        let wrong = store
            .apply_user_mutation(
                &scope,
                UserMutation::Add {
                    operation_id: id(),
                    draft,
                },
            )
            .unwrap()
            .affected_ids
            .remove(0);

        let plan =
            QueryPlan::build(&store, &scope, "记得赤灯潮标站上次为什么中止吗？", &[]).unwrap();
        assert_eq!(plan.anchor.as_deref(), Some("赤灯潮标站"));
        assert!(plan.rewrite.is_some());
        let mut literal = plan.clone();
        literal.rewrite = None;
        for plan in [&literal, &plan] {
            let semantic = crate::memory::embedding::DenseHits::for_test(wrong.clone());
            for dense in [&Default::default(), &semantic] {
                let recalled = recall(&store, &scope, plan, dense).unwrap();
                assert!(recalled.memory.items.is_empty());
                assert!(recalled.history.items.is_empty());
            }
        }
    }
}
