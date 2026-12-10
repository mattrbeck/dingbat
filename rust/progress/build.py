#!/usr/bin/env python3
"""Regenerates rust/progress/index.html from status.json and the source tree.

status.json holds what cannot be counted: per-module port state, the phase
list, target results, findings and the log. Line counts come from the tree.
"""
import html, json, pathlib, subprocess, datetime

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
st = json.loads((HERE / "status.json").read_text())

GROUPS = [("common", "Shared modules"), ("gb", "Game Boy / Color core"),
          ("gba", "Game Boy Advance core"), ("nds", "DS core"),
          ("frontend", "Front ends"), ("tests", "Tests and benchmarks"),
          ("tools", "Tools"), ("server", "Signaling server")]
STATES = {"todo": "Not started", "wip": "In progress", "ported": "Ported",
          "verified": "Parity verified", "skip": "Stays / not needed"}

def lines(p):
    try: return sum(1 for _ in open(p, errors="replace"))
    except OSError: return 0

mods = {}
for g, _ in GROUPS:
    for p in sorted((REPO / "src/dingbat" / g).rglob("*.nim")):
        rel = str(p.relative_to(REPO / "src/dingbat"))
        mods[rel] = {"group": g, "nim": lines(p)}
for extra in ["dingbat.nim", "dingbat_wasm.nim", "dingbat_ios.nim", "dingbat_nds_wasm.nim"]:
    mods["../" + extra] = {"group": "frontend", "nim": lines(REPO / "src" / extra)}
def add_tree(group, paths):
    for p in paths:
        mods["../../" + str(p.relative_to(REPO))] = {"group": group, "nim": lines(p)}
add_tree("tests", sorted((REPO / "tests").glob("*.nim")) + sorted((REPO / "tests/fuzz").glob("*.nim")))
add_tree("tools", sorted((REPO / "tools").rglob("*.nim")))
add_tree("server", sorted((REPO / "web/signaling").glob("*.nim")))

CRATES = {"common": ["dingbat-core/src/common"], "frontend": ["dingbat-desktop/src", "dingbat-desktop/src/sys"],
          "tests": ["dingbat-tests/src/bin", "dingbat-desktop/src/bin", "dingbat-tests/src/support"],
          "tools": ["dingbat-tools/src/bin", "dingbat-tests/src/bin"], "server": ["dingbat-signaling/src"]}
def find_rust(rel, group):
    """A file with no entry in status.json: look for the Rust file of the same name."""
    stem = pathlib.Path(rel).stem
    for d in CRATES.get(group, []):
        for cand in (f"crates/{d}/{stem}.rs", f"crates/{d}/{stem}/main.rs"):
            if (REPO / "rust" / cand).exists(): return cand
    return ""

for rel, m in mods.items():
    o = st["modules"].get(rel, {})
    m["rust"] = o.get("rust", "") or find_rust(rel, m["group"])
    m["state"] = o.get("state", st.get("default_state", {}).get(m["group"], "todo") if m["rust"] else "todo")
    m["note"] = o.get("note", "")
    m["rs"] = lines(REPO / "rust" / m["rust"]) if m["rust"] else 0

def esc(s): return html.escape(str(s))

def group_rows(g):
    out = []
    for rel, m in mods.items():
        if m["group"] != g: continue
        name = rel.replace("../", "")
        out.append(f'<tr class="s-{m["state"]}"><td class="path">{esc(name)}</td>'
                   f'<td class="num">{m["nim"]:,}</td>'
                   f'<td><span class="pill {m["state"]}">{STATES[m["state"]]}</span></td>'
                   f'<td class="path">{esc(m["rust"])}</td>'
                   f'<td class="num">{(format(m["rs"], ",") if m["rs"] else "")}</td>'
                   f'<td class="note">{esc(m["note"])}</td></tr>')
    return "\n".join(out)

def tally(g=None):
    sel = [m for m in mods.values() if (g is None or m["group"] == g) and m["state"] != "skip"]
    total = sum(m["nim"] for m in sel)
    done = sum(m["nim"] for m in sel if m["state"] in ("ported", "verified"))
    ver = sum(m["nim"] for m in sel if m["state"] == "verified")
    wip = sum(m["nim"] for m in sel if m["state"] == "wip")
    return total, done, ver, wip

core_total, core_done, core_ver, core_wip = tally()
rs_total = sum(lines(p) for p in (REPO / "rust/crates").rglob("*.rs"))
unsafe_core = 0
unsafe_all = 0
for p in (REPO / "rust/crates").rglob("*.rs"):
    n = sum(1 for l in open(p) if "unsafe {" in l or "unsafe fn" in l or "unsafe extern" in l)
    unsafe_all += n
    if "dingbat-core" in str(p): unsafe_core += n

def bar(total, ver, done, wip):
    if not total: return ""
    f = lambda v: f"{100 * v / total:.2f}%"
    return (f'<div class="bar" role="img" aria-label="{done:,} of {total:,} lines ported">'
            f'<i class="b-ver" style="width:{f(ver)}"></i>'
            f'<i class="b-done" style="width:{f(done - ver)}"></i>'
            f'<i class="b-wip" style="width:{f(wip)}"></i></div>')

sections = []
for g, title in GROUPS:
    total, done, ver, wip = tally(g)
    pct = f"{100 * done / total:.0f}%" if total else ""
    sections.append(f'''<section class="group"><header><h3>{esc(title)}</h3>
<span class="count">{done:,} / {total:,} Nim lines ported · {pct}</span></header>
{bar(total, ver, done, wip)}
<div class="scroll"><table><thead><tr><th>Nim module</th><th class="num">Lines</th><th>State</th><th>Rust module</th><th class="num">Lines</th><th>Notes</th></tr></thead>
<tbody>{group_rows(g)}</tbody></table></div></section>''')

phases = "\n".join(
    f'<li class="{p["state"]}"><span class="pill {p["state"]}">{ {"done":"Done","wip":"In progress","todo":"Next"}[p["state"]] }</span>'
    f'<div><b>{esc(p["title"])}</b><p>{esc(p["detail"])}</p></div></li>' for p in st["phases"])
targets = "\n".join(
    f'<tr><td>{esc(t["name"])}</td><td class="path">{esc(t["triple"])}</td>'
    + "".join(f'<td><span class="pill {("verified" if v == "yes" else "todo" if v == "no" else "wip")}">{esc(v)}</span></td>' for v in (t["builds"], t["links"], t["runs"]))
    + f'<td class="note">{esc(t["note"])}</td></tr>' for t in st["targets"])
findings = "\n".join(f'<li><b>{esc(f["title"])}</b> {esc(f["body"])}</li>' for f in st["findings"])
log = "\n".join(f'<li><time>{esc(e["when"])}</time><span>{esc(e["what"])}</span></li>' for e in reversed(st["log"]))
results = "\n".join(
    "<tr>" + "".join(f'<td class="{"num" if i in (1, 2) else "note" if i == 5 else ""}">{esc(c)}</td>' for i, c in enumerate(r)) + "</tr>"
    for r in st.get("results", []))
def table(key):
    t = st.get(key)
    if not t: return ""
    head = "".join(f"<th>{esc(h)}</th>" for h in t["head"])
    rows = "\n".join("<tr>" + "".join(f"<td>{esc(c)}</td>" for c in r) + "</tr>" for r in t["rows"])
    return (f'<div><h2>{esc(t["title"])}</h2><p class="note">{esc(t["note"])}</p></div>'
            f'<div class="scroll"><table><thead><tr>{head}</tr></thead><tbody>{rows}</tbody></table></div>')
verdict = "\n".join(f'<li><b>{esc(v["title"])}</b> {esc(v["body"])}</li>' for v in st.get("verdict", []))
now = datetime.datetime.now().strftime("%Y-%m-%d %H:%M")
head = subprocess.run(["git", "-C", str(REPO), "rev-parse", "--short", "HEAD"], capture_output=True, text=True).stdout.strip()

page = f'''<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Dingbat Rust Port Progress</title>
<meta name="claude:search" content="Progress tracker for porting the dingbat Game Boy, GBA and DS emulator from Nim to Rust. Shows phases, per-module port state with line counts, which build targets link and run, architectural findings and a work log. A status dashboard with tables and progress bars.">
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=IBM+Plex+Mono:wght@400;500&family=IBM+Plex+Sans:wght@400;500;600&family=IBM+Plex+Sans+Condensed:wght@600&display=swap">
<style>
:root {{
  /* Layout: one column, summary tiles, then phases beside targets, then module tables. */
  --paper: #f3f4f7; --panel: #ffffff; --ink: #1c2233; --muted: #5d657a; --rule: #d9dce6;
  --accent: #b4471a; --good: #1f7a4d; --warn: #a56a00; --idle: #7a8194;
  --good-bg: #dff1e7; --warn-bg: #f7ebcf; --idle-bg: #e7e9f0; --accent-bg: #f6e1d6;
  --display: "IBM Plex Sans Condensed", "Arial Narrow", sans-serif;
  --body: "IBM Plex Sans", system-ui, sans-serif;
  --mono: "IBM Plex Mono", ui-monospace, Menlo, monospace;
}}
@media (prefers-color-scheme: dark) {{ :root:not([data-theme="light"]) {{
  --paper: #14171f; --panel: #1c202b; --ink: #e6e8ef; --muted: #9aa1b4; --rule: #2e3443;
  --accent: #e8824f; --good: #5fc790; --warn: #e0b04a; --idle: #8a91a5;
  --good-bg: #183a2a; --warn-bg: #3d3113; --idle-bg: #272c39; --accent-bg: #40261a;
  color-scheme: dark; }} }}
:root[data-theme="dark"] {{
  --paper: #14171f; --panel: #1c202b; --ink: #e6e8ef; --muted: #9aa1b4; --rule: #2e3443;
  --accent: #e8824f; --good: #5fc790; --warn: #e0b04a; --idle: #8a91a5;
  --good-bg: #183a2a; --warn-bg: #3d3113; --idle-bg: #272c39; --accent-bg: #40261a;
  color-scheme: dark; }}
* {{ box-sizing: border-box; }}
body {{ margin: 0; background: var(--paper); color: var(--ink); font: 15px/1.5 var(--body); }}
main {{ max-width: 1180px; margin: 0 auto; padding: 28px 20px 60px; display: flex; flex-direction: column; gap: 26px; }}
h1, h2, h3 {{ font-family: var(--display); font-weight: 600; margin: 0; text-wrap: balance; letter-spacing: .01em; }}
h1 {{ font-size: 30px; }} h2 {{ font-size: 20px; }} h3 {{ font-size: 17px; }}
p {{ margin: 0; }}
.top {{ display: flex; flex-wrap: wrap; gap: 8px 24px; align-items: baseline; justify-content: space-between; border-bottom: 2px solid var(--accent); padding-bottom: 12px; }}
.top .meta {{ color: var(--muted); font: 13px var(--mono); }}
.now {{ max-width: 75ch; }}
.tiles {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(170px, 1fr)); gap: 12px; }}
.tile {{ background: var(--panel); border: 1px solid var(--rule); border-radius: 6px; padding: 12px 14px; }}
.tile b {{ display: block; font: 600 26px var(--display); font-variant-numeric: tabular-nums; }}
.tile span {{ color: var(--muted); font-size: 13px; }}
.two {{ display: grid; grid-template-columns: repeat(auto-fit, minmax(340px, 1fr)); gap: 26px; align-items: start; }}
.two > div {{ min-width: 0; display: flex; flex-direction: column; gap: 10px; }}
ol.phases, ul.findings, ul.log {{ list-style: none; margin: 0; padding: 0; display: flex; flex-direction: column; gap: 10px; }}
ol.phases li {{ display: grid; grid-template-columns: 96px 1fr; gap: 10px; align-items: start; }}
ol.phases p, .note {{ color: var(--muted); font-size: 13.5px; }}
ul.findings li {{ background: var(--panel); border: 1px solid var(--rule); border-left: 3px solid var(--accent); border-radius: 4px; padding: 9px 12px; max-width: 95ch; }}
ul.log li {{ display: grid; grid-template-columns: 120px 1fr; gap: 10px; font-size: 13.5px; }}
ul.log time {{ color: var(--muted); font: 12.5px var(--mono); }}
.pill {{ display: inline-block; font: 500 12px var(--mono); padding: 2px 8px; border-radius: 99px; white-space: nowrap; background: var(--idle-bg); color: var(--idle); }}
.pill.done, .pill.verified {{ background: var(--good-bg); color: var(--good); }}
.pill.ported {{ background: var(--accent-bg); color: var(--accent); }}
.pill.wip {{ background: var(--warn-bg); color: var(--warn); }}
.group {{ display: flex; flex-direction: column; gap: 8px; }}
.group header {{ display: flex; flex-wrap: wrap; gap: 4px 16px; align-items: baseline; justify-content: space-between; }}
.count {{ color: var(--muted); font: 13px var(--mono); }}
.bar {{ display: flex; height: 8px; background: var(--idle-bg); border-radius: 4px; overflow: hidden; }}
.bar i {{ display: block; height: 100%; }} .b-ver {{ background: var(--good); }} .b-done {{ background: var(--accent); }} .b-wip {{ background: var(--warn); }}
.scroll {{ overflow-x: auto; background: var(--panel); border: 1px solid var(--rule); border-radius: 6px; }}
table {{ border-collapse: collapse; width: 100%; font-size: 13.5px; }}
th, td {{ text-align: left; padding: 5px 10px; border-bottom: 1px solid var(--rule); vertical-align: top; }}
th {{ font: 500 12px var(--mono); color: var(--muted); }}
tr:last-child td {{ border-bottom: 0; }}
.path {{ font: 12.5px var(--mono); white-space: nowrap; }}
.num {{ text-align: right; font-variant-numeric: tabular-nums; font-family: var(--mono); font-size: 12.5px; }}
tr.s-todo .path:first-child {{ color: var(--muted); }}
.legend {{ display: flex; flex-wrap: wrap; gap: 8px; }}
</style></head><body><main>
<div class="top"><h1>Dingbat Rust port</h1><span class="meta">updated {now} · commit {head}</span></div>
<p class="now"><b>Now:</b> {esc(st["now"])}</p>
<div class="tiles">
<div class="tile"><b>{100 * core_done / core_total:.1f}%</b><span>of Nim lines ported ({core_done:,} / {core_total:,})</span></div>
<div class="tile"><b>{100 * core_ver / core_total:.1f}%</b><span>parity-verified against the Nim original</span></div>
<div class="tile"><b>{rs_total:,}</b><span>lines of Rust written</span></div>
<div class="tile"><b>{unsafe_core}</b><span>unsafe sites in the core ({unsafe_all:,} in the C-boundary layers)</span></div>
<div class="tile"><b>{esc(st["targets_ok"])}</b><span>targets building</span></div>
</div>
<div class="two">
<div><h2>Phases</h2><ol class="phases">{phases}</ol></div>
<div><h2>Targets</h2><div class="scroll"><table><thead><tr><th>Target</th><th>Rust triple</th><th>Builds</th><th>Links</th><th>Runs</th><th>Notes</th></tr></thead><tbody>{targets}</tbody></table></div>
<h2 style="margin-top:14px">Work log</h2><ul class="log">{log}</ul></div>
</div>
<div><h2>Evaluation</h2><p class="note">Each Rust core against its Nim original: every frame's pixels and the whole save state must be byte-identical.</p></div>
<div class="scroll"><table><thead><tr><th>Core</th><th class="num">ROMs run</th><th class="num">Identical</th><th>Speed, Rust vs Nim</th><th>Audio</th><th>Notes</th></tr></thead><tbody>{results}</tbody></table></div>
<ul class="findings">{verdict}</ul>
{table("round5")}
{table("final")}
{table("round4")}
{table("threads")}
{table("pergame")}
{table("tune")}
{table("cycles")}
{table("idiom")}
{table("suite")}
{table("bench")}
{table("components")}
<div><h2>Findings and rough edges</h2></div>
<ul class="findings">{findings}</ul>
<div><h2>Modules</h2><p class="note">Every Nim source file and where it stands. The bars show verified, ported and in-progress lines.</p></div>
<div class="legend">{"".join(f'<span class="pill {k}">{v}</span>' for k, v in STATES.items())}</div>
{"".join(sections)}
</main></body></html>'''
(HERE / "index.html").write_text(page)
print(f"core {core_done}/{core_total} ported, {core_ver} verified; rust {rs_total} lines; unsafe core {unsafe_core} ffi {unsafe_all - unsafe_core}")
