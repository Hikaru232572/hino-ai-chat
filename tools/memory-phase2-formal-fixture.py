"""Freeze the synthetic Phase 2 corpus before any retrieval is scored."""
import argparse
import hashlib
import itertools
import json
import random
from pathlib import Path

SLICES = (
    "literal", "paraphrase", "focus", "cross_session", "event_date",
    "current", "ambiguous", "no_evidence", "revoked", "other_bot",
)
NAMES = (
    "青栎", "紫檀", "白桦", "墨杉", "苍松", "沉香", "栖鸥", "朱雀",
    "寒鹭", "沙雁", "银鹤", "松鸦", "月湾", "青洲", "岩岸", "溪坪",
    "北岬", "西墩", "海礁", "渡口", "赤岭", "雨谷", "晴坡", "涧桥",
    "辛夷", "木槿", "玉簪", "蜡梅", "芙蕖", "丁香", "远帆", "雾灯",
)
SUFFIXES = (
    "织云", "追月", "绘影", "寻声", "听潮", "瞭风", "照雪", "拾星",
    "访泉", "探炉", "刻霜", "观雨", "采露", "归舟", "越谷", "潜河",
    "探镜", "拾穗", "守林", "望原", "临渊", "渡浪", "问山", "挽霞",
    "巡沙", "迎春", "种秋", "浅滩", "晴川", "古港", "寒原", "空庭",
)
VALUES = (
    "琥珀环", "苍竹券", "燕尾夹", "鸢羽扣", "青石牌", "牡丹印",
    "绀布带", "瓷月徽", "鹤羽笺", "绛木尺", "金莲签", "白蜡盒",
    "乌铜铃", "松烟章", "碧桃片", "玄玉佩", "红藤结", "蓝瓷珠",
    "素锦线", "银箔角", "赭砂牌", "雁足绳", "檀木梭", "青鸢灯",
)
# Source, literal, paraphrase and focus forms vary independently by scenario.
SCENARIOS = (
    ("茶会预约凭证", "{name}茶会入场要带「{value}」。", "记得{name}茶会入场要带什么吗？", "{name}的聚饮活动凭什么准入？", "我想重开{name}茶会。", "你还记得上次入场要带什么吗？"),
    ("剧社库房门牌", "{name}剧社把道具库房定在「{value}」。", "记得{name}剧社道具库房在哪里吗？", "{name}的话剧小组把演出用具收在哪儿？", "我们重新谈{name}剧社。", "还记得上次库房在哪吗？"),
    ("露营交接物", "{name}露营离开时要把「{value}」交给营地主理人。", "记得{name}露营离开时要交什么吗？", "{name}宿营撤场得给场地方哪样东西？", "我重新安排{name}露营。", "你记得上次离开时要交什么吗？"),
    ("制陶工具偏好", "{name}烧窑制陶时更喜欢用「{value}」压纹。", "记得{name}制陶喜欢用什么压纹吗？", "{name}拉坯之后惯用哪样东西给器皿留下印痕？", "好久没聊{name}制陶了。", "还记得以前用什么压纹吗？"),
    ("夜航停靠信号", "{name}夜航停靠码头时约定亮起「{value}」。", "记得{name}夜航停靠要亮起什么吗？", "{name}的船天黑后靠岸，约好的识别标志是什么？", "我重新计划{name}夜航。", "你还记得上次停靠的信号吗？"),
    ("温室养护标志", "{name}温室浇水结束后要挂上「{value}」。", "记得{name}温室浇水后挂什么吗？", "{name}的育苗棚补完水后，用什么表示已养护？", "我恢复管理{name}温室。", "还记得上次浇水后挂什么吗？"),
    ("展场入口标记", "{name}画展签到入口边摆着「{value}」。", "记得{name}画展签到入口边摆什么吗？", "去{name}美术展报到，要找哪个识别物？", "我重新筹备{name}画展。", "上次签到入口的标记是什么？"),
    ("邮局领取凭证", "{name}邮局取寄存包裹需要出示「{value}」。", "记得{name}邮局取包裹要出示什么吗？", "{name}信局暂存的邮品要拿什么证明才能领走？", "我重新联系{name}邮局。", "你还记得上次怎么领包裹吗？"),
)
FILLER_DOMAINS = (
    "演练换班记录", "展台照明清单", "书架分布草图", "木器修整日志",
    "营区温度读数", "溪道观鸟记录", "种植用土清单", "步道整理进度",
)

def make_source(key, topic, text, placement="memory", **times):
    return {"key": key, "topic": topic, "text": text, "placement": placement, **times}


def make_cases(seed):
    randomizer = random.Random(seed)
    names = ["".join(combination) for combination in itertools.product(NAMES, SUFFIXES)]
    randomizer.shuffle(names)
    cases = []
    for ordinal in range(40):
        for slice_index, slice_name in enumerate(SLICES):
            case_id = f"zh-{ordinal * len(SLICES) + slice_index + 1:03}"
            name, alternative = (names.pop(), names.pop())
            scenario = SCENARIOS[(ordinal + slice_index) % len(SCENARIOS)]
            topic_suffix, statement, literal, paraphrase, context, followup = scenario
            value, wrong, old = randomizer.sample(VALUES, 3)
            topic = f"{name}{topic_suffix}"
            query = literal.format(name=name)
            screening_query = query
            focus = None
            expected = value
            gold = f"{case_id}-gold"
            sources = [make_source(f"{case_id}-other", f"{alternative}{topic_suffix}",
                                   statement.format(name=alternative, value=wrong))]
            text = statement.format(name=name, value=value)
            placement = "memory"
            if slice_name == "paraphrase":
                query = paraphrase.format(name=name)
                screening_query = query
            elif slice_name == "focus":
                query = followup
                focus = context.format(name=name)
                screening_query = f"{name} {query}"
            elif slice_name == "cross_session":
                placement = "historical"
            elif slice_name == "event_date":
                month = 1 + ordinal % 12
                day = 10 + ordinal % 9
                query = f"2031-{month:02}-{day:02} {query}"
                screening_query = query
                text = f"2031年{month}月{day}日，{text}"
                text_old = f"2031年{month}月{day-1}日，{statement.format(name=name, value=old)}"
                sources.append(make_source(f"{case_id}-old", topic, text_old,
                                           occurred_start=f"2031-{month:02}-{day-1:02}T08:00:00+08:00"))
                sources.append(make_source(gold, topic, text,
                                           occurred_start=f"2031-{month:02}-{day:02}T08:00:00+08:00"))
            elif slice_name == "current":
                query = f"现在{name}{topic_suffix[2:]}是什么？"
                screening_query = query
                sources.append(make_source(f"{case_id}-old", topic,
                                           statement.format(name=name, value=old),
                                           valid_from="2020-01-01T00:00:00Z",
                                           valid_to="2021-01-01T00:00:00Z"))
                sources.append(make_source(gold, topic, text, valid_from="2021-01-01T00:00:00Z"))
            elif slice_name == "ambiguous":
                focus = f"我重启了{name}和{alternative}两个项目。"
                query = followup
                screening_query = query
                expected = None
            elif slice_name == "no_evidence":
                expected = None
            elif slice_name == "revoked":
                placement = "withdrawn"
                expected = None
            elif slice_name == "other_bot":
                placement = "other_bot"
                expected = None
            if slice_name not in {"no_evidence", "event_date", "current"}:
                sources.append(make_source(gold, topic, text, placement))
            randomizer.shuffle(sources)
            cases.append({
                "id": case_id, "slice": slice_name, "question": query, "focus": focus,
                "screening_question": screening_query, "sources": sources,
                "gold": [gold] if expected else [], "answer": expected,
                "forbidden_source": gold if placement in {"withdrawn", "other_bot"} else None,
            })
    randomizer.shuffle(cases)
    return cases


def documents(cases, size):
    rows = [
        {"id": src["key"], "text": f'{src["topic"]} {src["text"]}'}
        for case in cases for src in case["sources"] if src["placement"] not in {"withdrawn", "other_bot"}
    ]
    for i in range(size - len(rows)):
        domain = FILLER_DOMAINS[i % len(FILLER_DOMAINS)]
        name = NAMES[(i // len(FILLER_DOMAINS)) % len(NAMES)]
        day = 1 + i % 28
        rows.append({"id": f"filler-{i:05}", "text": f"{name}{domain}，第{i+1}号，四月{day}日录入例行巡查。"})
    return rows


def queries(cases):
    return [
        {"id": case["id"], "slice": case["slice"], "query": case["screening_question"],
         "gold": case["gold"][0], **({"unbound": case["question"]} if case["slice"] == "focus" else {})}
        for case in cases if case["gold"]
    ]


def write(path, data):
    if path.exists() and path.read_bytes() != data:
        raise RuntimeError(f"Refusing to replace frozen fixture {path}")
    path.write_bytes(data)
    return hashlib.sha256(data).hexdigest()


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("--seed", default=20261128, type=int)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    cases = make_cases(args.seed)
    assert len(cases) == 400 and len({case["id"] for case in cases}) == 400
    assert len({source["key"] for case in cases for source in case["sources"]}) == sum(
        len(case["sources"]) for case in cases
    )
    hashes = {}
    for name, rows in (("cases.jsonl", cases), ("documents.jsonl", documents(cases, 2000)),
                       ("queries.jsonl", queries(cases))):
        data = "".join(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n" for row in rows).encode()
        hashes[name] = write(args.output / name, data)
    manifest = {"seed": args.seed, "cases": 400, "sources_at_screening": 2000,
                "slices": {name: 40 for name in SLICES}, "files": hashes}
    data = (json.dumps(manifest, indent=2, ensure_ascii=False) + "\n").encode()
    write(args.output / "manifest.json", data)
    print(json.dumps(manifest, ensure_ascii=False))


if __name__ == "__main__":
    main()
