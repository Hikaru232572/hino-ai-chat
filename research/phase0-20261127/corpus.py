
from pathlib import Path
import json
import random

ROOT = Path(__file__).resolve().parent
with (ROOT / "seed.json").open(encoding="utf-8") as stream:
    data = json.load(stream)
documents = []
queries = []
for i, (topic, fact, literal, paraphrase, mixed, raw, focus, distractor) in enumerate(data):
    gold = f"case-{i:02}-gold"
    documents.append({"id": gold, "text": fact})
    documents.append({"id": f"case-{i:02}-same-topic", "text": f"{topic}的背景记录：{distractor}。"})
    for variant, query in [
        ("literal", literal),
        ("paraphrase", paraphrase),
        ("mixed", mixed),
        ("context_given", f"{focus} {raw}"),
    ]:
        queries.append({"id": f"{i:02}-{variant}", "slice": variant, "query": query,
                        "gold": gold, "unbound": raw if variant == "context_given" else None})
activities = ["核对设备", "检查会议室", "整理收据", "更换灯泡", "通知报名", "联系票务", "整理相册", "验证投影", "备份笔记", "制作原型", "记录交通", "采购桌椅"]
notes = ["原定周六，当前等待确认", "已改期到下个月，负责人待定", "只做了测试，还未形成发布计划", "用户明确撤回了旧选项", "会议讨论过替代方式，未做决定", "后续等另一个同事交接"]
for i in range(1164):
    week = i // 24
    subject = ["晨雾", "岚石", "春池", "微舟", "霁光", "镜舟", "落樱", "笛声", "潭影", "荒原", "沙丘"][i % 11]
    documents.append({"id": f"noise-{i:04}", "text": f"第{week+1}周{subject}组日志：{activities[i % 12]}，{notes[(i // 11) % 6]}。"})
random.Random(20261127).shuffle(documents)
for name, records in (("documents", documents), ("queries", queries)):
    with (ROOT / f"{name}.jsonl").open("w", encoding="utf-8", newline="\n") as stream:
        for entry in records:
            stream.write(json.dumps(entry, ensure_ascii=False) + "\n")
print(f"{len(documents)} documents; {len(queries)} queries")
