
from pathlib import Path
from concurrent.futures import ThreadPoolExecutor
import hashlib, json, re, subprocess, sys, time

ROOT = Path(__file__).resolve().parent
JOBS = json.loads((ROOT/"downloads.json").read_text(encoding="utf-8"))
weights = ["model.onnx","model.onnx_data","model-int8.onnx"]

def transfer(url, start, end, file):
    for retry in range(3):
        p = subprocess.run(["curl.exe","-fsSL","--connect-timeout","10","--max-time","100",
            "-r",f"{start}-{end}","-w","%header{content-range}","-o",str(file),url],capture_output=True,text=True)
        if p.returncode == 0:
            m = re.fullmatch(r"bytes (\d+)-(\d+)/(\d+)",p.stdout.strip(),re.I)
            if m and int(m[1])==start and int(m[2])==end and file.stat().st_size==end-start+1:
                return int(m[3])
    raise RuntimeError(f"{file.name} {start}-{end}: {p.stdout} / {p.stderr[-300:]}")

def get(pair):
    url, out = pair
    if out.exists():
        return
    scratch = out.parent / (out.name+".smallchunks")
    scratch.mkdir(exist_ok=True)
    size = transfer(url,0,0,scratch/"size")
    step = 8*1024*1024
    print(f"begin {out.name} {size}",flush=True)
    def part(index):
        start = index*step
        end = min(start+step,size)-1
        file = scratch / str(index)
        if not file.exists() or file.stat().st_size != end-start+1:
            transfer(url,start,end,file)
        return file
    count = (size+step-1)//step
    digest = hashlib.sha256()
    tmp = out.with_suffix(out.suffix+".smalljoining")
    partial = out.with_suffix(out.suffix+".seedpart")
    covered = partial.stat().st_size // step if partial.exists() else 0
    if partial.exists():
        with partial.open("rb") as src, tmp.open("wb") as dst:
            left = covered*step
            while left:
                block = src.read(min(left,1024*1024))
                if not block:
                    raise ValueError("partial file changed")
                dst.write(block)
                digest.update(block)
                left -= len(block)
    with tmp.open("ab" if covered else "wb") as f, ThreadPoolExecutor(max_workers=10) as pool:
        for i, file in enumerate(pool.map(part,range(covered,count)),start=covered):
            with file.open("rb") as stream:
                for block in iter(lambda: stream.read(1024*1024), b""):
                    f.write(block)
                    digest.update(block)
            file.unlink()
            if i%15==0 or i+1==count:
                print(f"{out.name}: {i+1}/{count}",flush=True)
    tmp.replace(out)
    (scratch/"size").unlink()
    scratch.rmdir()
    print(f"done {out.name} {size} sha256={digest.hexdigest()}",flush=True)

name = sys.argv[1]
items = JOBS[name]
for fname,url in items:
    path = ROOT/"models"/name/fname
    if path.exists():
        continue
    if fname in weights or fname.endswith(".gguf"):
        get((url,path))
    else:
        dst = path.with_suffix(path.suffix + ".tmp")
        subprocess.run(["curl.exe","-fsSL","--retry","2","--max-time","75","-o",str(dst),url],check=True)
        dst.replace(path)
