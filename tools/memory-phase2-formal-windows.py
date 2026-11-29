"""Run the Windows Phase 2 binaries sequentially and sample their process trees."""
import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import statistics
import subprocess
import sys
import threading
import time

TEST_PREFIX = "memory::embedding::phase2_formal::phase2_formal_"
SCALES = (2000, 20000, 100000)


def run(psutil, binary, output, test, variables):
    log_path = output.with_suffix(".log")
    sampling = defaultdict(list)
    phase = "process_start"
    cpu_last = {}
    seen = {}
    start = time.perf_counter()
    cmd = [str(binary), f"{TEST_PREFIX}{test}", "--exact", "--ignored", "--nocapture", "--test-threads=1"]
    env = os.environ.copy()
    for key, value in variables.items():
        if value is None:
            env.pop(key, None)
        else:
            env[key] = value
    result = subprocess.Popen(cmd, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True, encoding="utf-8", errors="replace",
                              creationflags=subprocess.CREATE_NO_WINDOW)
    root = psutil.Process(result.pid)

    def log_output():
        nonlocal phase
        with log_path.open("w", encoding="utf-8") as log:
            for line in result.stdout:
                log.write(line)
                log.flush()
                if "FORMAL_PHASE " in line:
                    phase = line.split("FORMAL_PHASE ", 1)[1].strip()

    reader = threading.Thread(target=log_output, daemon=True)
    reader.start()
    try:
        while result.poll() is None:
            if time.perf_counter() - start > 900:
                raise TimeoutError(f"{test} exceeded 900 seconds; see {log_path}")
            try:
                descendants = root.children(recursive=True)
            except psutil.NoSuchProcess:
                break
            current = phase
            tree_rss = 0
            root_rss = 0
            child_rss = 0
            tree_cpu_delta = 0.0
            for proc in [root, *descendants]:
                try:
                    if proc.pid not in seen:
                        seen[proc.pid] = proc.name()
                    rss = proc.memory_info().rss
                    cpu = proc.cpu_times()
                    cpu = cpu.user + cpu.system
                except (psutil.NoSuchProcess, psutil.AccessDenied):
                    continue
                tree_rss += rss
                if proc.pid == root.pid:
                    root_rss = rss
                else:
                    child_rss += rss
                tree_cpu_delta += max(0.0, cpu - cpu_last.get(proc.pid, 0))
                cpu_last[proc.pid] = cpu
            sampling[current].append(
                (tree_rss, root_rss, child_rss, tree_cpu_delta, psutil.virtual_memory().available)
            )
            time.sleep(.05)
    finally:
        if result.poll() is None:
            for child in root.children(recursive=True):
                try:
                    child.kill()
                except psutil.NoSuchProcess:
                    pass
            result.kill()
        status = result.wait()
        reader.join()
        result.stdout.close()
    if status != 0 or "1 passed" not in log_path.read_text(encoding="utf-8"):
        raise RuntimeError(f"{test} exit {status}\n{log_path.read_text(encoding='utf-8')}")
    phases = {}
    for name, values in sampling.items():
        tree, host, children, cpu, available = zip(*values, strict=True)
        mib = 2**20
        phases[name] = {
            "samples": len(values), "tree_peak_mib": max(tree) / mib,
            "tree_median_mib": statistics.median(tree) / mib,
            "host_peak_mib": max(host) / mib, "children_peak_mib": max(children) / mib,
            "sampled_cpu_s": sum(cpu), "min_system_available_mib": min(available) / mib,
        }
    metrics = {"wall_s": time.perf_counter() - start, "sampling_period_ms": 50,
               "process_names": sorted(set(seen.values())), "phases": phases}
    output.with_suffix(".process.json").write_text(json.dumps(metrics, indent=2) + "\n", encoding="utf-8")
    print(f"{output.stem}: {status}, {metrics['wall_s']:.2f}s", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    parser.add_argument("model_dir", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("db_root", type=Path)
    parser.add_argument("--sizes", nargs="*", type=int, choices=SCALES, default=SCALES)
    parser.add_argument("--backfill", action="store_true")
    parser.add_argument("--default20k", action="store_true")
    args = parser.parse_args()
    sys.path.insert(0, str((args.model_dir / "runtime").resolve()))
    import psutil

    args.output.mkdir(parents=True, exist_ok=True)
    args.db_root.mkdir(parents=True, exist_ok=True)
    model_variables = {"HINO_MEMORY_EMBEDDING_DIR": str(args.model_dir.resolve()),
                       "HINO_MEMORY_EMBEDDING_PYTHON": sys.executable}
    if args.default20k:
        output = args.output / "default-20000.json"
        run(psutil, args.binary.resolve(), output, "default_scale", {
            "HINO_FORMAL_DB": str((args.db_root / "default-20000.sqlite").resolve()),
            "HINO_FORMAL_SCALE_OUT": str(output.resolve()),
            **dict.fromkeys(model_variables),
        })
    for size in args.sizes:
        db_path = args.db_root / f"scale-{size}.sqlite"
        for mode, test in (("app", "app_scale"), ("scan", "full_scan")):
            output = args.output / f"{mode}-{size}.json"
            env = {"HINO_FORMAL_DB": str(db_path.resolve()), "HINO_FORMAL_SCALE": str(size),
                   "HINO_FORMAL_SCALE_OUT": str(output.resolve()), **model_variables}
            run(psutil, args.binary.resolve(), output, test, env)
    if args.backfill:
        output = args.output / "backfill.json"
        args_binary = args.binary.resolve()
        run(psutil, args_binary, output, "backfill_sample",
            {"HINO_FORMAL_SCALE_OUT": str(output.resolve()), **model_variables})


if __name__ == "__main__":
    main()
