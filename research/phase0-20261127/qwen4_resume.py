
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import hashlib, json, re, subprocess, sys

ROOT = Path(__file__).resolve().parent
MODEL = "qwen4"
expected = json.loads((ROOT/"results/upstream-qwen4.json").read_text(encoding="utf-8-sig"))
item = next(x for x in expected if x["path"].endswith("Q4_K_M.gguf"))
size = item["size"]
step = 8*1024*1024
base = ROOT/"models"/MODEL
dest = base/item["path"]
staged = base/(dest.name+".smalljoining")
scratch = base/(dest.name+".smallchunks")
url = json.loads((ROOT/"downloads.json").read_text(encoding="utf-8"))[MODEL][0][1]
mirror = "https://modelscope.cn/models/Qwen/Qwen3-Embedding-4B-GGUF/resolve/master/" + dest.name
if staged.stat().st_size % step:
    raise ValueError("joined partial is not at a verified chunk boundary")
covered=staged.stat().st_size//step
count=(size+step-1)//step
print("verified chunk boundary",covered,count,flush=True)

def get(i):
    start,end=i*step,min(size,(i+1)*step)-1
    full=scratch/str(i)
    if full.is_file() and full.stat().st_size==end-start+1:
        return full
    payload=full.with_suffix(".payload")
    piece=full.with_suffix(".piece")
    if not payload.is_file():
        payload.touch()
    for attempt in range(12):
        offset=payload.stat().st_size
        if offset==end-start+1:
            payload.replace(full)
            return full
        location=mirror if attempt%2 else url
        ret=subprocess.run(["curl.exe","-fsSL","--connect-timeout","12","--max-time","40","-r",
             f"{start+offset}-{end}","-w","%header{content-range}","-o",str(piece),location],
             capture_output=True,text=True)
        match=re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)",ret.stdout.strip(),re.I)
        if match and tuple(map(int,match.groups()))==(start+offset,end,size) and piece.is_file():
            data=piece.read_bytes()
            if len(data)<=end-start+1-offset:
                with payload.open("ab") as receiver:
                    receiver.write(data)
            piece.unlink()
        if payload.stat().st_size==end-start+1:
            payload.replace(full)
            return full
    raise RuntimeError(f"chunk {i} failed: {ret.stderr[-300:]}")

with staged.open("ab") as output, ThreadPoolExecutor(max_workers=8) as pool:
    for i,file in enumerate(pool.map(get,range(covered,count)),start=covered):
        output.write(file.read_bytes())
        output.flush()
        file.unlink()
        if i%10==0 or i+1==count:
            print(f"chunk {i+1}/{count}",flush=True)
with staged.open("rb") as stream:
    actual=hashlib.file_digest(stream,"sha256").hexdigest()
if actual!=item["lfs"]["oid"] or staged.stat().st_size!=size:
    raise ValueError("downloaded BLOB does not match upstream")
staged.replace(dest)
print(f"Verified {dest.name} sha256={actual}",flush=True)
