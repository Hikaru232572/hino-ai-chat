
from pathlib import Path
import hashlib, json, sys
r=Path(sys.argv[1])
out={}
for model in ("e5","qwen06","bge","bgeint8","qwen4"):
    meta=r/f"results/upstream-{model}.json"
    if not meta.exists():
        continue
    entries=json.loads(meta.read_text(encoding="utf-8-sig"))
    if isinstance(entries,dict): entries=[entries]
    for upstream in entries:
        name=upstream["path"].split("/")[-1]
        if model == "bgeint8" and name in ("model.onnx", "model.onnx_data"):
            continue
        local="model-int8.onnx" if model=="e5" and "qint8" in name else ("model.onnx" if model=="bgeint8" and "qint8" in name else name)
        path=r/"models"/model/local
        if not path.is_file():
            continue
        with path.open("rb") as stream: 
            actual=hashlib.file_digest(stream,"sha256").hexdigest()
        expected=(upstream.get("lfs") or {}).get("oid")
        if expected is None:
            blob=hashlib.sha1(f"blob {path.stat().st_size}\0".encode("ascii")+path.read_bytes()).hexdigest()
            assert blob==upstream["oid"], str(path)
        assert path.stat().st_size==upstream["size"] and (expected is None or expected==actual),(str(path),actual,expected)
        out[f"{model}/{local}"]={"bytes":path.stat().st_size,"sha256":actual,"upstream":upstream["path"]}
for path in (r/"seed.json",r/"documents.jsonl",r/"queries.jsonl",r/"bench.py",r/"baseline/src-tauri/Cargo.lock",
             r/"baseline/src-tauri/src/memory/retrieval.rs",r/"baseline/src-tauri/tests/phase0_chinese.rs"):
    with path.open("rb") as stream:
        out[str(path.relative_to(r)).replace("\\","/")]={"bytes":path.stat().st_size,"sha256":hashlib.file_digest(stream,"sha256").hexdigest()}
(r/"results/artifacts.json").write_text(json.dumps(out,indent=2,ensure_ascii=False)+"\n",encoding="utf-8")
print(f"{len(out)} artifact fingerprints recorded")
