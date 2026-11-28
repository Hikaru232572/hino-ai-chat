import re, sys
from pathlib import Path
p=Path(sys.argv[1])
fences=0
table_width=None
issues=[]
for i,line in enumerate(p.read_text(encoding="utf-8").splitlines(),1):
    if re.match(r"^\s*(?:```|~~~)",line):
        fences ^= 1
        continue
    if fences:
        continue
    if re.fullmatch(r"\s*(?:undefined|null|NaN|TODO|TBD|FIXME|None|<placeholder>)\s*",line,re.I):
        issues.append((i,"orphan token"))
    if line.count("`") % 2:
        issues.append((i,"unpaired inline backtick"))
    if re.sub(r"`[^`]*`", "", line).count("**") % 2:
        issues.append((i,"unpaired strong emphasis"))
    if line.startswith("|") and line.rstrip().endswith("|"):
        cells=line.strip()[1:-1].split("|")
        if table_width is None:
            table_width=len(cells)
        if table_width != len(cells) or any(not c.strip() for c in cells):
            issues.append((i,"malformed or empty table cell"))
    else:
        table_width=None
if fences:
    issues.append((0,"unclosed fenced block"))
if issues:
    print(issues)
    sys.exit(1)
print("Document lint passed")
