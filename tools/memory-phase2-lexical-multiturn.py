"""Reproduce the Phase 2 independent multi-turn lexical audit corpus."""
import argparse
from collections import Counter
from pathlib import Path
import copy
import hashlib
import itertools
import json
import random

RNG = random.Random(693271)
SLICES = {"current": 80, "paraphrase": 80, "literal": 40, "focus": 40,
          "no_evidence": 100, "revoked": 20, "other_bot": 20, "ambiguous": 20}
FRONTS = ("桐驿", "棉谷", "藤关", "珠林", "沙蓼", "浅川", "冰渡", "霞坞", "南槐", "雁洲",
          "漆桥", "泥湾", "苔陌", "晴浦", "磬原", "竹岬", "枫岭", "荞滩", "油溪", "星垣")
BACKS = ("择鹤", "听禾", "收篙", "拓石", "缀雾", "挂帆", "记汐", "磨瓦", "整理", "凿冰",
         "裁雨", "分霞", "联舟", "踏鹊", "束简", "漉酒", "扶井", "数枝", "集虹", "逐风",
         "换笛", "寻笺", "送灯", "引泉", "护鸟", "沿崖", "织星", "录影", "清塘", "晒纸",
         "点芦", "补网", "问鲤", "叠杉", "别燕", "跃岭", "纳岚", "牵麦", "转礁", "探凫")
VALUES = ("茶纹绳", "翠砂瓶", "桂色夹", "松脂片", "药蓝扣", "月轮环", "陶珠筒", "赤绒牌",
          "漆皮卷", "雁影章", "柳木钩", "墨丝签", "银粒箍", "茧黄盘", "米灰囊", "白竹方")
# Independent domains and phrasings. These fixtures are diagnostic strata, not a traffic sample.
# app label, preference context, alternate name/description, canonical detail, ellipsis
DOMAINS = (
    ("测绘队", "定北校准时优先用", "校准正北", "定北校准用具", "定北校准时用什么？"),
    ("拓本坊", "转印碑纹时惯用", "把碑刻纹路拓到纸上", "转印碑纹用具", "转印碑纹时用什么？"),
    ("温控班", "校验暖灯时首选", "给暖灯做校验", "暖灯校验用具", "校验暖灯时用什么？"),
    ("打样间", "裁取纸样时偏向用", "切制打样纸模", "纸样裁取用具", "裁取纸样时用什么？"),
    ("管弦团", "调弦试音时更喜欢用", "把弦调准再试音", "调弦试音用具", "调弦试音时用什么？"),
)
NAMES = ["".join(x) for x in itertools.product(FRONTS, BACKS)]
RNG.shuffle(NAMES)


def source(key, topic, name, label, wording, value, placement="memory", **when):
    return dict(key=key, placement=placement, topic=topic,
                text=f"{name}{label}{wording}「{value}」。", **when)


def freeze(path, payload):
    if path.exists():
        assert path.read_bytes() == payload, path
    else:
        path.write_bytes(payload)
    return hashlib.sha256(payload).hexdigest()


def write_bundle(output, directory, rows):
    out = output / directory
    out.mkdir(exist_ok=True)
    raw = "".join(json.dumps(row, ensure_ascii=False, sort_keys=True) + "\n" for row in rows).encode("utf-8")
    digest = freeze(out / "cases.jsonl", raw)
    manifest = dict(fixture=directory, cases=len(rows), slices=dict(Counter(r["slice"] for r in rows)),
                    files={"cases.jsonl": digest})
    freeze(out / "manifest.json", (json.dumps(manifest, indent=2)+"\n").encode())
    print(directory, len(rows), digest)


def original_controls(output, fixed):
    originals = [json.loads(x) for x in fixed.read_bytes().splitlines()]
    failed = {"zh-062", "zh-142", "zh-222", "zh-302", "zh-382",
              "zh-066", "zh-146", "zh-226", "zh-306", "zh-386"}
    out = []
    for case in sorted((c for c in originals if c["id"] in failed), key=lambda row: row["id"]):
        original = copy.deepcopy(case)
        correction = copy.deepcopy(case)
        original["variant"] = "unchanged"
        correction["variant"] = "boundary_only"
        correction["id"] += "-boundary"
        if case["slice"] == "current":
            # Keep every other letter, and mark where the entity name ends.
            q = correction["question"]
            correction["question"] = q[:6] + "的" + q[6:]
        else:
            # Move the possessive boundary to the end of the same unique name.
            name, tail = correction["question"][:4], correction["question"][4:]
            correction["question"] = name + "的" + tail.replace("暂存的邮品", "暂存邮品")
        out += [original, correction]
    assert len(out) == len(failed)*2
    write_bundle(output, "original-controls", out)


def independent(output):
    rows = []
    for slice_name, count in SLICES.items():
        for i in range(count):
            key = f"lex-{len(rows)+1:03}"
            name, other = NAMES.pop(), NAMES.pop()
            label, wording, alias, detail, follow = DOMAINS[i % len(DOMAINS)]
            value, wrong, old = RNG.sample(VALUES, 3)
            topic = name + label + detail + "偏好"
            gold = key + "-gold"
            placement = "memory"
            valid = {}
            subtype = slice_name
            natural = f"{name}的{detail}选的是什么？"
            canonical = natural
            has_gold = True
            decoy = source(key+"-other", other+label+detail+"偏好", other, label, wording, wrong)
            additions = []
            latest = f"今天先单列{name}这件事，另外那项先放下。"
            focus_turns = [
                ["刚才对的是另一份工作清单。", "收到，先把它搁在原处。"],
                [latest, "可以。没有据可查的细节先不猜。"],
            ]

            if slice_name == "current":
                has_compound = i % 4 < 2
                natural = (f"目前{name}工具偏好是什么？" if has_compound
                           else f"目前{name}的工具偏好是什么？")
                canonical = f"目前{name}的工具偏好是什么？"
                subtype = "compound" if has_compound else "marked_boundary"
                valid = {"valid_from": "2022-01-01T00:00:00Z"}
                additions.append(source(key+"-old", topic, name, label, wording, old,
                                        valid_from="2020-01-01T00:00:00Z",
                                        valid_to="2022-01-01T00:00:00Z"))
            elif slice_name == "paraphrase":
                if i % 4 < 2:
                    natural = f"{name}{label}{alias}的操作中偏向拿哪件东西？"
                    canonical = f"{name}的{label}{alias}操作中偏向拿哪件东西？"
                    subtype = "alias_before_boundary"
                else:
                    natural = f"{name}的{label}{alias}操作中偏向拿哪件东西？"
                    canonical = natural
                    subtype = "marked_alias"
            elif slice_name == "focus":
                focus_turns[1][0] = f"我们继续聊{name}。"
                focus_turns.append(["先停一下，我拿张纸把下面的问题写清楚。", "好，等你继续。"])
                natural = canonical = f"还记得上次{follow}"
            elif slice_name == "ambiguous":
                focus_turns[1][0] = f"接下来聊的是{name}和{other}两件事。"
                natural = canonical = f"还记得上次{follow}"
                has_gold = False
                additions.append(source(gold, topic, name, label, wording, value))
            elif slice_name == "no_evidence":
                has_gold = False
                subtype = ("missing_entity", "expired_only", "missing_requested_slot", "same_entity_wrong_field")[i % 4]
                if subtype == "missing_entity":
                    other = name + "西站"
                    decoy = source(key+"-other", other+detail+"偏好", other, label, wording, wrong)
                    natural = canonical = f"现在{name}东站的{detail}是什么？"
                elif subtype == "expired_only":
                    natural = canonical = f"现在{name}的{detail}是什么？"
                    additions.append(source(key+"-old", topic, name, label, wording, old,
                                            valid_from="2020-01-01T00:00:00Z",
                                            valid_to="2022-01-01T00:00:00Z"))
                elif subtype == "missing_requested_slot":
                    natural = canonical = f"记得{name}上次为什么暂停{detail}的准备吗？"
                    additions.append(dict(key=key+"-partial", placement="memory", topic=name+label+"进度",
                                          text=f"{name}{label}确认暂停了工作，复开安排还在等待。"))
                else:
                    natural = canonical = f"现在{name}的进门标记是什么？"
                    additions.append(source(key+"-wrong-field", name+label+"收件标记", name, label,
                                            "收件标记用了", value))
            elif slice_name == "revoked":
                has_gold = False
                placement = "withdrawn"
                additions.append(source(gold, topic, name, label, wording, value, placement))
            elif slice_name == "other_bot":
                has_gold = False
                placement = "other_bot"
                additions.append(source(gold, topic, name, label, wording, value, placement))

            if has_gold:
                additions.append(source(gold, topic, name, label, wording, value, **valid))
            sources = [decoy, *additions]
            RNG.shuffle(sources)
            rows.append(dict(id=key, slice=slice_name, subtype=subtype, question=natural,
                             canonical=canonical, focus=None, focus_turns=focus_turns, sources=sources,
                             gold=[gold] if has_gold else [], answer=value if has_gold else None,
                             forbidden_source=gold if placement in ("withdrawn", "other_bot") else None))
    RNG.shuffle(rows)
    assert Counter(x["slice"] for x in rows) == Counter(SLICES)
    write_bundle(output, "independent-multiturn-v2", rows)
    write_bundle(output, "paired-boundaries-v2", [{**x, "question": x["canonical"]} for x in rows])


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("--fixed", type=Path, help="Frozen cases.jsonl for the ten diagnostic controls")
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=True)
    if args.fixed:
        original_controls(args.output, args.fixed)
    independent(args.output)
