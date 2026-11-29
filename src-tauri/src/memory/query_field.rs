use super::{contains_any, han, index::tokens, mentions, normalize};
use std::collections::BTreeSet;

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
        })
    }

    pub(super) fn covered(&self, text: &str, anchor: Option<&str>) -> bool {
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
}
