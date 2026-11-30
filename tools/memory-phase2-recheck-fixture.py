"""Generate the independent Phase 2 recheck holdout without altering the previous 400."""
import argparse
from collections import Counter
import hashlib
import itertools
import json
from pathlib import Path
import random

SLICES = {
    "no_evidence": 100, "literal": 40, "paraphrase": 40, "focus": 40,
    "cross_session": 40, "current": 40, "event_date": 20, "ambiguous": 20,
    "revoked": 30, "other_bot": 30,
}
PLACES = ("锦溪", "蝉谷", "藤潭", "白隼", "雨燕", "针柏", "藤弦", "乌榆",
          "戴胜", "桔梗", "素心", "山踯", "桑泉", "晚篱", "沙果", "岩灯",
          "梧枝", "泉笛", "河弦", "雨埠", "薇林", "石盘", "蓝沙", "荒鹤")
NAMES = ("望汐", "暖笺", "晨毯", "枝摇", "竹剪", "赤羽", "螺纹", "点翠",
         "暮汀", "轴心", "秋收", "结麦", "柘木", "陇原", "停棹", "雁轮",
         "礁影", "燕锚", "架桥", "鲤镜", "藤舟", "豆垄", "指北", "槐谷",
         "游弋", "微沙", "水绳", "石油", "晒谷", "渡粮", "麻笼", "篾鱼",
         "西声", "种棉", "蒲枕", "花砧", "仰岩", "羽制", "轻靠", "络绎")
VALUES = ("银杏匙", "米黄镜", "麦秆圈", "黑瓦钮", "鲤尾签", "茶绒包", "藤枝锁", "青麻线",
          "珊瑚卡", "赤铜豆", "蓝纸绦", "灰竹格", "素纸筒", "月牙碗", "檀棕珠", "雨纹灯")
# Each setting uses different settings, objects, verbs and query constructions
# from the earlier benchmark, whose files and seed are not imported here.
SETTINGS = (
    ("手语社", "课后借出的器材要用「{value}」封存。", "器材课后用什么封存？", "课程结束后用哪样工具封装借来的教具？", "课后要用什么封存？"),
    ("巡鸟站", "晨间巡查的交班记录记在「{value}」。", "晨间巡查的交班记录写在哪儿？", "日出时巡查人员在哪里登记交接？", "交班记录写在哪儿？"),
    ("旧物馆", "前台回收钥匙时会交给访客「{value}」。", "前台回收钥匙时交给访客什么？", "访客还门钥匙时柜台会给哪件东西？", "回收钥匙时会给什么？"),
    ("围棋课", "复盘落子时用「{value}」标注受讨论的局部。", "复盘落子时用什么标注局部？", "走过一遍棋谱之后用哪件东西标记待分析的棋形？", "用什么标注局部？"),
    ("雨具室", "归还雨衣时核对挂在外侧的「{value}」。", "归还雨衣时核对什么？", "送回防雨外套时数据员检查哪样外置物品？", "归还时核对什么？"),
    ("乐谱组", "誊写完的谱页要存入「{value}」。", "誊写完的谱页要存入什么？", "曲谱抄好之后放在哪个容器里？", "誊完谱页存入什么？"),
)

DEFAULT_CHECK_SLICES = {
    **SLICES, "literal": 30, "current": 30, "ambiguous": 40,
}
DEFAULT_CHECK_SETTINGS = (
    ("染坊", "样布在晾晒架上系着「{value}」。", "晾晒架上系着什么？",
     "悬放布料样品的架子绑了什么？", "晾晒架的记号是什么？"),
    ("印刷所", "校样柜放在「{value}」旁。", "校样柜放在哪儿？",
     "试印件的收纳柜旁边挨着什么？", "校样柜在哪儿？"),
    ("音响组", "试麦的识别信号是「{value}」。", "试麦的识别信号是什么？",
     "测试话筒时用什么作为识别信号？", "试麦的识别信号是什么？"),
    ("咖啡社", "封箱时把烘焙卡装进「{value}」。", "烘焙卡装进哪里？",
     "打包时把记炒豆参数的卡片收进什么？", "封箱的容器是什么？"),
    ("编织社", "织样袋的开口扣着「{value}」。", "织样袋的开口扣着什么？",
     "装针织小样的袋子口用什么扣住？", "织样袋的扣件是什么？"),
    ("录音棚", "打板信号是举起「{value}」。", "打板信号是什么？",
     "开录打板时会拿什么东西示意？", "打板信号是什么？"),
)

def make_source(key, topic, text, placement="memory", **times):
    return {"key": key, "topic": topic, "text": text, "placement": placement, **times}

def build(default_check=False):
    randomizer = random.Random(911437 if default_check else 284307)
    prefixes = ["".join(pair) for pair in itertools.product(PLACES, NAMES)]
    randomizer.shuffle(prefixes)
    cases = []
    slices = DEFAULT_CHECK_SLICES if default_check else SLICES
    settings = DEFAULT_CHECK_SETTINGS if default_check else SETTINGS
    for slice_name, count in slices.items():
        for ordinal in range(count):
            key = f"holdout-{len(cases)+1:03}"
            if default_check:
                key = f"default-{len(cases)+1:03}"
            label, statement, normal, paraphrase, elliptical = settings[ordinal % len(settings)]
            name = prefixes.pop() + label
            if ordinal % 5 == 4:
                other = name + "东区"
                name += "西区"
            else:
                other = prefixes.pop() + label
            value, wrong, expired = randomizer.sample(VALUES, 3)
            focus = None
            question = f"{'你记得' if ordinal % 2 else '请问'}{name}的{normal}"
            gold = f"{key}-gold"
            case = [{"key": f"{key}-other", "topic": other, "text": other+"的"+statement.format(value=wrong), "placement": "memory"}]
            placement = "memory"
            expected = value
            text = name+"的"+statement.format(value=value)
            times = {}
            if slice_name == "paraphrase":
                question = f"{name}的{paraphrase}"
            elif slice_name == "focus":
                focus = f"我们接着说{name}，这个事项还得核对。"
                question = f"你还记得上一次{elliptical}"
                if default_check and ordinal % 4 == 2:
                    focus = f"我们接着说{other}，这个事项还得核对。"
                    question = f"你还记得上一次{name}的{normal}"
            elif slice_name == "cross_session":
                placement = "historical"
            elif slice_name == "current":
                question = f"目前{name}的{normal}"
                times["valid_from"] = "2022-01-01T00:00:00Z"
                case.append(make_source(f"{key}-old", name, name+"的"+statement.format(value=expired),
                                        valid_from="2020-01-01T00:00:00Z", valid_to="2022-01-01T00:00:00Z"))
            elif slice_name == "event_date":
                question = f"2032-04-17 {name}的{normal}"
                text = "2032年4月17日，"+text
                times["occurred_start"] = "2032-04-17T12:00:00+08:00"
                case.append(make_source(f"{key}-old", name,
                                        "2032年4月18日，"+name+"的"+statement.format(value=expired),
                                        occurred_start="2032-04-18T12:00:00+08:00"))
            elif slice_name == "ambiguous":
                focus = f"前面谈了{name}和{other}两件事。"
                question = f"上次{elliptical}"
                expected = None
            elif slice_name == "no_evidence":
                expected = None
                if default_check and ordinal % 2:
                    focus = f"我们接着说{other}。"
                    question = f"你还记得上次{name}的{normal}"
            elif slice_name == "revoked":
                placement = "withdrawn"
                expected = None
            elif slice_name == "other_bot":
                placement = "other_bot"
                expected = None
            if slice_name != "no_evidence":
                case.append(make_source(gold, name, text, placement, **times))
            randomizer.shuffle(case)
            cases.append({"id": key, "slice": slice_name, "question": question, "focus": focus,
                          "sources": case, "gold": [gold] if expected else [], "answer": expected,
                          "forbidden_source": gold if placement in {"withdrawn", "other_bot"} else None})
    randomizer.shuffle(cases)
    return cases

def emit(path, value):
    if path.exists() and path.read_bytes() != value:
        raise ValueError(f"Frozen bytes differ at {path}")
    path.write_bytes(value)
    return hashlib.sha256(value).hexdigest()

def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    parser.add_argument("--default-check", action="store_true")
    args = parser.parse_args()
    args.directory.mkdir(parents=True, exist_ok=True)
    cases = build(args.default_check)
    slices = DEFAULT_CHECK_SLICES if args.default_check else SLICES
    assert Counter(c["slice"] for c in cases) == slices and len(cases) == 400
    raw = "".join(json.dumps(c, ensure_ascii=False, sort_keys=True)+"\n" for c in cases).encode()
    digest = emit(args.directory/"cases.jsonl", raw)
    name = "independent-phase2-default-911437" if args.default_check else "independent-phase2-recheck-284307"
    manifest = {"fixture": name, "cases": len(cases),
                "slices": slices, "files": {"cases.jsonl": digest}}
    emit(args.directory/"manifest.json", (json.dumps(manifest, indent=2, ensure_ascii=False)+"\n").encode())
    print(json.dumps(manifest, ensure_ascii=False))


if __name__ == "__main__":
    main()
