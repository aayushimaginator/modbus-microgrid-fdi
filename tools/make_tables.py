import csv
import sys
from pathlib import Path

fig = Path(sys.argv[1]) if len(sys.argv) > 1 else Path("docs/figures")

SIGMAS = [0, 2, 5, 10, 20]
TIERS = ["blind", "replay", "ramp", "stealth", "collusion"]
MODES = ["undefended", "observer", "median", "fusion"]
TOPOLOGIES = ["complete", "chorded", "ring"]


def load():
    with open(fig / "plot1.csv") as f:
        cells = {(float(r["sigma_mhz"]), r["mode"], r["tier"]): r for r in csv.DictReader(f)}
    with open(fig / "plot2.csv") as f:
        rows2 = list(csv.DictReader(f))
    return cells, rows2


def num(x):
    return f"{float(x):.2f}"


def md(header, rows, left=2):
    align = [":---"] * left + ["---:"] * (len(header) - left)
    lines = ["| " + " | ".join(header) + " |", "| " + " | ".join(align) + " |"]
    lines += ["| " + " | ".join(r) + " |" for r in rows]
    return "\n".join(lines)


def table1(cells, column, modes):
    rows = []
    for tier in TIERS:
        for j, mode in enumerate(modes):
            vals = [num(cells[(float(s), mode, tier)][column]) for s in SIGMAS]
            rows.append([tier if j == 0 else "", mode] + vals)
    return md(["tier", "mode"] + [str(s) for s in SIGMAS], rows)


def table_alarms(cells):
    rows = []
    for mode in ["observer", "median", "fusion"]:
        vals = [cells[(float(s), mode, "stealth")]["alarmed"] for s in SIGMAS]
        rows.append([mode] + vals)
    return md(["mode"] + [str(s) for s in SIGMAS], rows, left=1)


def table2a(rows2):
    ns = [4, 6, 8, 10, 12]
    lookup = {(r["mode"], r["topology"], int(r["n"])): r["accuracy"] for r in rows2 if r["panel"] == "a"}
    rows = []
    for mode in ["observer", "median"]:
        for topo in TOPOLOGIES:
            vals = [num(lookup[(mode, topo, n)]) if (mode, topo, n) in lookup else "–" for n in ns]
            rows.append([mode if topo == "complete" else "", topo] + vals)
    return md(["mode", "topology"] + [str(n) for n in ns], rows)


def table2b(rows2):
    ks = list(range(1, 8))
    lookup = {(int(r["n"]), int(r["compromised"])): r["accuracy"] for r in rows2 if r["panel"] == "b"}
    rows = []
    for n in [6, 8, 12]:
        rows.append([str(n)] + [num(lookup[(n, k)]) if (n, k) in lookup else "–" for k in ks])
    return md(["n"] + [str(k) for k in ks], rows, left=1)


def tables():
    cells, rows2 = load()
    return {
        "undetected": table1(cells, "worst_undetected_mhz", MODES),
        "late": table1(cells, "worst_late_mhz", MODES),
        "peak": table1(cells, "worst_peak_mhz", ["median", "fusion"]),
        "stealth": table_alarms(cells),
        "attr_a": table2a(rows2),
        "attr_b": table2b(rows2),
    }


if __name__ == "__main__":
    for name, text in tables().items():
        print(f"<!-- {name} -->")
        print(text)
        print()
