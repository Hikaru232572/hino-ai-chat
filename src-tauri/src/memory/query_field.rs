use super::{contains_any, han, index::tokens, mentions, normalize};
use std::collections::BTreeSet;

pub(super) fn overview_topic(text: &str) -> Option<&str> {
    let about = text
        .strip_prefix("关于")
        .or_else(|| text.split_once("，关于").map(|(_, rest)| rest))?;
    let (topic, question) = about.split_once(['，', ','])?;
    let topic = topic.trim();
    let question = question.trim().trim_end_matches(['？', '?']);
    (matches!(
        question,
        "我曾说过具体怎样的情况" | "我说过什么" | "你能根据记忆概括吗" | "能概括一下吗"
    ) && (2..=24).contains(&topic.chars().count())
        && topic.chars().all(han))
    .then_some(topic)
}

pub(super) fn meeting_and_entrance(text: &str, name: &str) -> bool {
    // An unlabeled continuation can only supply the entrance for the
    // immediately preceding, subject-bearing clause in the same sentence.
    let number = |c: char| c.is_ascii_digit() || "一二三四五六七八九十两".contains(c);
    for sentence in text.split(['。', '；', '！', '？', '.', ';', '!', '?', '\n']) {
        let mut clauses = sentence.split(['，', ',']).map(str::trim).peekable();
        while let Some(clause) = clauses.next() {
            let clause = super::explicit_date(clause)
                .and_then(|(_, date)| clause.strip_prefix(date))
                .map_or(clause, str::trim_start);
            let clause = normalize(clause);
            let Some(tail) = clause.strip_prefix(name) else {
                continue;
            };
            let time = ["集合时间", "会合时间", "集合", "会合"]
                .iter()
                .filter_map(|label| {
                    let (modifier, value) = tail.split_once(label)?;
                    matches!(modifier, "" | "的" | "讨论的" | "约定的" | "计划的").then_some(value)
                })
                .any(|value| {
                    let value = assigned_value(value).unwrap_or(value.trim_start());
                    let hour = value.trim_start_matches(number);
                    hour.len() < value.len() && hour.starts_with(['点', '时'])
                });
            if time
                && clauses.peek().is_some_and(|next| {
                    next.strip_prefix("入口")
                        .map(str::trim_start)
                        .is_some_and(|rest| {
                            let gate = rest.trim_start_matches(number);
                            assigned_value(rest).is_some()
                                || (gate.len() < rest.len() && gate.starts_with("号门"))
                        })
                })
            {
                return true;
            }
        }
    }
    false
}

fn assigned_value(text: &str) -> Option<&str> {
    [
        "目前是",
        "现在是",
        "采用",
        "设在",
        "定在",
        "是",
        "为",
        "：",
        ":",
    ]
    .into_iter()
    .find_map(|verb| text.trim_start().strip_prefix(verb))
    .map(str::trim)
    .filter(|value| value.chars().any(char::is_alphanumeric))
}

// Clauses following a verified name can describe an action or property.
// A branch or a team name preceding that clause still constrains evidence.
pub(super) fn inferred_field_start(tail: &str) -> Option<usize> {
    // In an action clause this service noun describes what the verified base
    // is doing. Names explicitly delimited by the speaker stay literal.
    if tail
        .strip_prefix("信局")
        .is_some_and(|operation| operation.starts_with("暂存") || operation.starts_with("寄存"))
    {
        return Some(0);
    }
    if let Some(prefix) = ["工具", "用具", "口味", "做法", "习惯"]
        .into_iter()
        .find_map(|field| tail.strip_suffix(field))
    {
        return Some(prefix.len());
    }
    if tail.ends_with([
        '馆', '站', '队', '组', '部', '厂', '店', '社', '院', '坊', '所', '班', '室',
    ]) {
        return None;
    }
    [
        "暂存", "寄存", "校准", "校验", "试音", "调弦", "转印", "制备", "切制", "裁取", "领取",
        "办理", "搬运", "打磨", "把", "给",
    ]
    .into_iter()
    .filter_map(|verb| tail.find(verb))
    .min()
}

// These are comparison aliases for the requested property, not subject
// aliases. Search still sees the original text and the source is unchanged.
const FIELD_ALIASES: &[(&str, &str)] = &[
    ("预约凭证", "入场"),
    ("领取凭证", "领取"),
    ("交接物", "交接"),
    ("进门", "入口"),
    ("入门", "入口"),
    ("标牌", "标记"),
    ("标志", "标记"),
    ("识别物", "标记"),
    ("信号", "标记"),
    ("美术展", "画展"),
    ("报到", "签到"),
    ("准入", "入场"),
    ("靠岸", "停靠"),
    ("补完水", "浇水"),
    ("养护", "浇水"),
    ("话剧小组", "剧社"),
    ("演出用具", "道具"),
    ("门牌", "位置"),
    ("宿营", "露营"),
    ("撤场", "离开"),
    ("交回", "交接"),
    ("交还", "交接"),
    ("交给", "交接"),
    ("领走", "领取"),
    ("领包裹", "领取包裹"),
    ("取寄存", "领取暂存"),
    ("取包裹", "领取包裹"),
    ("取件", "领取"),
    ("邮品", "包裹"),
    ("寄存", "暂存"),
    ("出示", "凭证"),
    ("证明", "凭证"),
    ("印痕", "压纹"),
    ("惯用", "偏好"),
    ("偏向", "偏好"),
    ("喜欢", "偏好"),
    ("首选", "偏好"),
    ("常用", "偏好"),
    ("优先用", "偏好"),
    ("用具", "工具"),
    ("正北", "定北"),
    ("拓到", "转印"),
    ("碑刻", "碑"),
    ("纹路", "纹"),
    ("切制", "裁取"),
    ("纸模", "纸样"),
    ("把弦调准", "调弦"),
];

const QUESTION: &[&str] = &[
    "是什么",
    "什么",
    "哪",
    "多少",
    "多重",
    "如何",
    "怎么",
    "怎样",
    "为何",
    "谁",
    "是否",
    "是不是",
    "有无",
    "几点",
    "几号",
    "几时",
    "吗",
    "啥",
];
const FILLER: &[&str] = &[
    "哪件",
    "哪个",
    "哪样",
    "哪种",
    "哪儿",
    "哪里",
    "在哪",
    "选的",
    "偏好",
    "工具",
    "标记",
    "东西",
    "物品",
    "操作中",
    "有什么",
    "那次",
    "上次",
    "之前",
    "以前",
    "什么",
    "是什么",
    "是不是",
    "一般",
    "通常",
    "请问",
    "记得",
    "要把",
    "以后",
    "哪",
    "吗",
    "什么样",
];
const GENERIC: &[&str] = &[
    "位置",
    "知道",
    "现在",
    "当前",
    "后来",
    "已经",
    "这样",
    "还有",
    "安排",
    "定在",
    "怎么",
    "用在",
    "的时候",
    "那里",
    "一个",
    "用什",
    "是什",
    "什麼",
    "选哪",
    "何时",
    "何处",
];

fn canonical(text: &str) -> String {
    FIELD_ALIASES
        .iter()
        .fold(normalize(text), |text, (from, to)| text.replace(from, to))
        .replace('的', "")
}

pub(super) fn unavailable(text: &str) -> bool {
    text.trim_end().ends_with(['?', '？'])
        || contains_any(
            text,
            &[
                "尚未",
                "还没",
                "未知",
                "不详",
                "不明",
                "没定",
                "未定",
                "待定",
                "待确认",
                "待核对",
                "未公布",
                "不知道",
                "不确定",
                "不能确认",
                "无法确认",
                "没有确定",
                "没有记录",
                "没填",
                "想问",
                "想知道",
                "请问",
                "我猜",
                "假设",
            ],
        )
}

fn states_value(text: &str) -> bool {
    !unavailable(text)
        && [
            "是", "为", "用", "在", "选", "放", "摆", "挂", "亮", "带", "拿", "交", "给", "住",
            "买", "设", "定", "取", "领取", "收", "写", "记在", "公布", "开", "换", "藏", "指向",
            "预约", "喜欢", "首选", "偏好", "习惯", "需要", "封存", "扣", "系", "装", "约", "喝",
            "吃", "：", ":",
        ]
        .into_iter()
        .any(|verb| {
            text.match_indices(verb)
                .any(|(at, _)| text[at + verb.len()..].chars().any(char::is_alphanumeric))
        })
}

#[derive(Clone, Debug)]
pub(super) struct RequestedField {
    terms: BTreeSet<String>,
    named: Option<NamedField>,
    preference: bool,
    topic_value: Option<TopicValue>,
    current_progress: bool,
}

#[derive(Clone, Copy, Debug)]
enum TopicValue {
    Overview,
    Activity,
    Method,
    Choice,
}

#[derive(Clone, Debug)]
struct NamedField {
    label: String,
    kind: &'static str,
}

impl NamedField {
    fn requested(field: &str) -> Option<Self> {
        let label = [
            "是什么",
            "是多少",
            "是几号",
            "是哪",
            "是啥",
            "是谁",
            "在哪里",
            "在哪",
        ]
        .into_iter()
        .filter_map(|cue| field.trim_start().split_once(cue).map(|(label, _)| label))
        .min_by_key(|label| label.len())?;
        let kind = [
            "时间表",
            "日程表",
            "负责人",
            "联系人",
            "标记",
            "位置",
            "地址",
            "编号",
            "号码",
            "口令",
            "账号",
            "证件",
            "凭证",
            "电话",
            "邮箱",
            "费用",
            "价格",
            "重量",
            "颜色",
            "日期",
            "状态",
            "进度",
        ]
        .into_iter()
        .find(|kind| {
            label
                .strip_suffix(kind)
                .is_some_and(|prefix| prefix.chars().count() >= 2)
        })?;
        ((4..=14).contains(&label.chars().count()) && label.chars().all(han)).then(|| Self {
            label: label.to_owned(),
            kind,
        })
    }

    fn covered(&self, body: &str, clause: &str) -> bool {
        if let Some((_, value)) = body.split_once(&self.label) {
            return [
                "用",
                "是",
                "为",
                "采用",
                "选",
                "改成",
                "换成",
                "写着",
                "显示",
                "设在",
                "定在",
                "：",
                ":",
                "目前是",
                "现在是",
            ]
            .into_iter()
            .any(|verb| {
                value
                    .trim_start()
                    .strip_prefix(verb)
                    .is_some_and(|tail| tail.chars().any(char::is_alphanumeric))
            });
        }
        if body.contains(self.kind) {
            return false;
        }
        let modifier = &self.label[..self.label.len() - self.kind.len()];
        body.contains(modifier)
            && match self.kind {
                "标记" => contains_any(clause, &["挂", "亮", "举", "放", "摆", "贴"]),
                "位置" => contains_any(clause, &["在", "位于", "坐落"]),
                _ => false,
            }
    }
}

impl RequestedField {
    pub(super) fn requested(body: &str, anchor: Option<&str>, typed: bool) -> Option<Self> {
        if (!contains_any(body, QUESTION) && !body.ends_with(['?', '？']))
            || contains_any(body, &["记录有哪些", "有哪些记录", "原文有哪些"])
        {
            return None;
        }
        let text = normalize(body);
        let residual = anchor
            .and_then(|name| text.split_once(name).map(|(_, rest)| rest))
            .unwrap_or(&text);
        let topic_value = if overview_topic(body).is_some() {
            Some(TopicValue::Overview)
        } else {
            match residual.trim().trim_end_matches(['？', '?']) {
                "喜欢做什么" => Some(TopicValue::Activity),
                "用什么方式" | "采取什么方式" | "怎样安排" | "怎么安排" => {
                    Some(TopicValue::Method)
                }
                "的选择吗" | "选了什么" => Some(TopicValue::Choice),
                _ => None,
            }
        };
        let current_progress = matches!(
            residual.trim().trim_end_matches(['？', '?']),
            "项目现在的进展是什么"
                | "项目当前的进展是什么"
                | "项目目前的进展是什么"
                | "现在的进展是什么"
                | "当前的进展是什么"
                | "目前的进展是什么"
        );
        let field = canonical(residual);
        let named = NamedField::requested(&field);
        if typed && named.is_none() {
            return None;
        }
        let preference = field.contains("偏好");
        let cleaned = FILLER
            .iter()
            .fold(field, |text, word| text.replace(word, " "));
        let terms = tokens(&cleaned)
            .into_iter()
            .filter(|token| {
                if token.chars().any(han) {
                    token.chars().count() >= 2
                        && !GENERIC.contains(&token.as_str())
                        && !token.chars().any(|c| "了么吗哪怎呢的何".contains(c))
                } else {
                    token.chars().any(char::is_alphabetic)
                }
            })
            .collect();
        Some(Self {
            terms,
            named,
            preference,
            topic_value,
            current_progress,
        })
    }

    pub(super) fn covered(&self, text: &str, anchor: Option<&str>) -> bool {
        if matches!(self.topic_value, Some(TopicValue::Overview)) {
            return false;
        }
        if self.current_progress {
            return anchor.is_some_and(|name| {
                text.split_inclusive(['，', '。', '；', '！', '？', ',', '.', ';', '!', '?', '\n'])
                    .filter(|clause| !unavailable(clause))
                    .any(|clause| {
                        let body = canonical(clause);
                        body.strip_prefix(name)
                            .and_then(|tail| {
                                ["项目进展", "项目进度", "进展", "进度"]
                                    .into_iter()
                                    .find_map(|label| tail.strip_prefix(label))
                            })
                            .is_some_and(|value| assigned_value(value).is_some())
                    })
            });
        }
        let subject = anchor.filter(|name| mentions(text, name));
        text.split_inclusive(['，', '。', '；', '！', '？', ',', '.', ';', '!', '?', '\n'])
            .any(|clause| {
                if subject.is_some_and(|name| !mentions(clause, name)) || !states_value(clause) {
                    return false;
                }
                let body = canonical(clause);
                if let Some(named) = &self.named {
                    return named.covered(&body, clause);
                }
                if self.preference
                    && !body.contains("偏好")
                    && !contains_any(
                        clause,
                        &["习惯", "固定用", "只用", "只喝", "只吃", "改喝", "改吃"],
                    )
                {
                    return false;
                }
                if self.terms.is_empty() {
                    return true;
                }
                let field_text = anchor
                    .and_then(|name| body.split_once(&canonical(name)).map(|(_, rest)| rest))
                    .unwrap_or(&body);
                let evidence = tokens(field_text);
                self.terms.iter().any(|term| evidence.contains(term))
            })
    }

    pub(super) fn scoped_value(
        &self,
        text: &str,
        topic: Option<&str>,
        anchor: Option<&str>,
    ) -> bool {
        let Some((kind, name)) = self.topic_value.zip(anchor) else {
            return false;
        };
        if !topic.is_some_and(|topic| normalize(topic) == name) {
            return false;
        }
        let Some((label, value)) = text.trim().split_once(['：', ':']) else {
            return false;
        };
        let label = label
            .strip_prefix("用户的")
            .or_else(|| label.strip_prefix("我的"))
            .unwrap_or(label);
        let value = value.trim().trim_end_matches(['。', '.']);
        if normalize(label.trim()) != name || !value.chars().any(char::is_alphanumeric) {
            return false;
        }
        if value.contains(['，', '。', '；', '！', '？', ',', ';', '!', '?', '\n']) {
            return false;
        }
        // An overview can describe an explicitly asserted unresolved status
        // (e.g. a diagnosis under observation). Specific requests still need
        // a value that answers the requested property.
        match kind {
            TopicValue::Overview => {
                !unavailable(value) || (value.starts_with("尚未") && value.contains("需观察"))
            }
            TopicValue::Activity => {
                !unavailable(value)
                    && ["做", "烤制", "烘烤", "煮", "练习", "玩", "观看"]
                        .iter()
                        .any(|verb| {
                            value.strip_prefix(verb).is_some_and(|object| {
                                !object.is_empty() && !object.starts_with(['了', '过', '法'])
                            })
                        })
            }
            TopicValue::Method => {
                !unavailable(value)
                    && [
                        "每天", "每周", "每月", "清晨", "早上", "上午", "下午", "晚上", "只在",
                        "通过", "采用", "使用", "利用", "先", "按",
                    ]
                    .iter()
                    .any(|cue| value.starts_with(cue))
                    && !contains_any(value, &["费用", "价格", "密码", "口令"])
            }
            TopicValue::Choice => {
                !unavailable(value)
                    && ["采用", "选择", "使用", "选用"]
                        .iter()
                        .any(|verb| value.starts_with(verb))
            }
        }
    }
}
