"""Compare deux sorties : compare.py cas.json py.json rs.json"""
import json, sys
cases = json.load(open(sys.argv[1])); A = json.load(open(sys.argv[2])); B = json.load(open(sys.argv[3]))
IGN = {"elapsed_ms", "mt_ms"}
def diff(a, b, path, out):
    if len(out) > 12:
        return
    if isinstance(a, dict) and isinstance(b, dict):
        for k in sorted(set(a) | set(b)):
            if k in IGN:
                continue
            if k not in a or k not in b:
                out.append(f"{path}.{k}: clé absente ({'py' if k not in a else 'rs'})"); continue
            diff(a[k], b[k], f"{path}.{k}", out)
    elif isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b):
            out.append(f"{path}: longueur py={len(a)} rs={len(b)}")
        for i, (x, y) in enumerate(zip(a, b)):
            diff(x, y, f"{path}[{i}]", out)
    elif isinstance(a, (int, float)) and isinstance(b, (int, float)) and not isinstance(a, bool):
        if abs(a - b) > 0.051:
            out.append(f"{path}: py={a} rs={b}")
    elif a != b:
        out.append(f"{path}: py={str(a)[:300]!r}\n{' '*(len(path)+2)}rs={str(b)[:300]!r}")
bad = 0
for c, a, b in zip(cases, A, B):
    out = []
    diff(a, b, "", out)
    if out:
        bad += 1
        print("=" * 100); print(json.dumps(c, ensure_ascii=False)); print("\n".join(out[:12]))
print(f"\n{bad} cas différents sur {len(cases)}")
