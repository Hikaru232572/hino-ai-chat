
from pathlib import Path
import json, math, hashlib, re, sys
r=Path(sys.argv[1])
def read(path): return json.loads(path.read_text(encoding="utf-8-sig"))
out={}
for stage in (2,3):
    for split in ("dev","blind"):
        file = r / "baseline/.local" / f"validation-{stage}" / f"quality-{split}.json"
        obj=read(file)
        out[f"g{stage}-{split}"]=obj["categories"]
for path in (r/"baseline/tests/fixtures/memory/manifest.json",r/"baseline/tests/fixtures/memory/extraction-v4/manifest.json"):
    for name, expected in read(path)["files"].items():
        got=hashlib.sha256((path.parent/name).read_bytes()).hexdigest()
        assert got==expected,(name,got,expected)
old=read(r/"results/hino-chinese.json")
from collections import defaultdict
groups=defaultdict(list)
for row in old["rows"]: groups[row["slice"]].append(row)
def pct(values, q): return sorted(values)[math.ceil(q*len(values))-1]
out["hino-chinese"]={name:{"n":len(rows),"hit1":sum(x["rank"]==1 for x in rows),
  "hit5":sum(x["rank"] is not None and x["rank"]<=5 for x in rows),"hit10":sum(x["rank"] is not None for x in rows),
  "p50_ms":pct([x["ms"] for x in rows],.5),"p95_ms":pct([x["ms"] for x in rows],.95)}
  for name,rows in groups.items()}
out["hino-chinese"]["all"]={"n":72,"hit5":sum(x["rank"] is not None and x["rank"]<=5 for x in old["rows"] if x["slice"]!="context_unbound"),
  "p50_ms":pct([x["ms"] for x in old["rows"] if x["slice"]!="context_unbound"],.5),
  "p95_ms":pct([x["ms"] for x in old["rows"] if x["slice"]!="context_unbound"],.95)}
for name in ("lexical","e5int8","e5","bge","bgeint8","qwen06","qwen4","qwen8"):
    p=r/f"results/{name}.json"
    if p.exists():
        j=read(p);j.pop("ranks",None)
        out[name]=j
p=r/"results/summary.json"
p.write_text(json.dumps(out,ensure_ascii=False,indent=2)+"\n",encoding="utf-8")
print(json.dumps(out,ensure_ascii=False))
