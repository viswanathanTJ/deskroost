"""Made-up files for one pretend PC: seed.py NAME FOLDER PORT"""
import json, os, random, subprocess, sys, time
from datetime import datetime, timezone
name, root, port = sys.argv[1], sys.argv[2], int(sys.argv[3])
home = f"{root}/home"; random.seed(name); now = time.time()
def put(path, text):
    os.makedirs(os.path.dirname(f"{home}/{path}"), exist_ok=True); open(f"{home}/{path}", "w").write(text)
def iso(t): return datetime.fromtimestamp(t, timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.000Z")
lark = name == "lark"
os_name = ("Ubuntu 26.04 LTS", "ubuntu") if lark else ("Fedora Linux 44", "fedora")
open(f"{root}/os-release", "w").write(f'PRETTY_NAME="{os_name[0]}"\nNAME="{os_name[0]}"\nID={os_name[1]}\n')
port_here = port if lark else port + 1
more = "" if lark else 'more_hubs = ["/opt/other/deskroost/hub.sock"]\n'
put(".config/deskroost/config.toml", f'[hub]\norigins = ["http://127.0.0.1:{port_here}"]\ntcp = "127.0.0.1:{port_here}"\nweb_dir = "/opt/app/web"\n\n[agent]\ntmux = "default"\n{more}')
put(".demorc", r"PS1='\[\e[32m\]sam@\h\[\e[0m\]:\[\e[34m\]\w\[\e[0m\]$ '" + "\n")
put(".tmux.conf", 'set -g base-index 1\nset -g default-command "bash --rcfile /home/sam/.demorc"\nset -g allow-rename off\nset -g mouse on\n')
def talk(chat, cwd):
    """The conversation itself, as the chat page shows it."""
    rows, last = [], None
    def add(kind, content, **more):
        nonlocal last
        uuid = f"{chat}-{len(rows)}"
        rows.append(json.dumps({"type": kind, "uuid": uuid, "parentUuid": last, "timestamp": iso(now - 600 + len(rows) * 4), "cwd": cwd, "message": {"content": content}, **more}, separators=(",", ":")) + "\n"); last = uuid
    def step(name, given, out):
        call = f"c{len(rows)}"
        add("assistant", [{"type": "tool_use", "id": call, "name": name, "input": given}])
        add("user", [{"type": "tool_result", "tool_use_id": call, "content": out}])
    say = lambda t: add("assistant", [{"type": "text", "text": t}])
    # What Claude writes between its steps is kept as a thought.
    between = lambda t: add("assistant", [{"type": "thinking", "thinking": t + "\n\n", "signature": ""}], thinkingDisplay="updates")
    if chat == "orders":
        for n in range(1, 60):
            add("user", f"Question {n} about the orders page: which part is slow?"); say(f"Part {n} is fine. It answers in **{n + 20} ms** and needs no change.\n\n- one query\n- `{n}` rows")
        add("user", "Orders are slow when a customer has many of them. Find out why and fix it.")
        step("Read", {"file_path": f"{cwd}/src/orders/list.rs"}, "148 lines"); step("Grep", {"pattern": "order_items"}, "9 matches")
        between("One query runs per order to load its items. For 400 orders that is **401 queries**. I'll load all items in a single one.")
        step("Edit", {"file_path": f"{cwd}/src/orders/list.rs", "old_string": "let ids = ids(&orders);\nfor order in &mut orders {\n    order.items = items_of(&db, order.id).await?;\n}", "new_string": "let ids = ids(&orders);\nlet items = items_of_all(&db, &ids).await?;\nattach(&mut orders, items);"}, "ok")
        step("Bash", {"command": "cargo test orders", "description": "Run the tests of the orders"}, "test result: ok. 23 passed; 0 failed")
        say("All tests pass.\n\n| Orders | Before | Now |\n|---|---:|---:|\n| 40 | 0.4 s | 30 ms |\n| 400 | 3.8 s | 90 ms |\n\n```rust\nlet items = items_of_all(&db, &ids).await?;\nattach(&mut orders, items);\n```\n\nNow measuring it with 400 orders.")
    elif chat == "checkout":
        add("user", "Add Apple Pay to the checkout page"); step("Edit", {"file_path": f"{cwd}/src/checkout/PayButton.tsx", "old_string": "<Card />", "new_string": "<Card />\n<ApplePay />"}, "ok"); say("The payment form is ready and its tests pass.")
    return "".join(rows)
projects = {"shop-api": ("orders", "claude-opus-5-6", 9), "shop-web": ("checkout", "claude-sonnet-5-6", 6), "handbook": ("docs", "claude-haiku-5-5", 3), "csv-parser": ("parser", "claude-opus-5-6", 4)} if lark else {"recommender": ("nightly", "claude-opus-5-6", 5)}
for p, (chat, model, weight) in projects.items():
    cwd = f"/home/sam/code/{p}"; rows = []
    for day in range(13, -1, -1):
        for i in range(weight * random.randint(3, 9)):
            t = now - day * 86400 - random.random() * 9 * 3600
            rows.append((t, {"type": "assistant", "timestamp": iso(t), "cwd": cwd, "sessionId": f"demo-{chat}", "message": {"id": f"{p}-{day}-{i}", "model": model, "usage": {"input_tokens": random.randint(5, 900), "output_tokens": random.randint(200, 4200), "cache_read_input_tokens": random.randint(20000, 120000), "cache_creation_input_tokens": random.randint(500, 9000)}}}))
    put(f".claude/projects/{cwd.replace('/', '-')}/demo-{chat}.jsonl", "".join(json.dumps(r) + "\n" for _, r in sorted(rows, key=lambda r: r[0])) + talk(chat, cwd))
    put(f"code/{p}/README.md", f"# {p}\n\nMade up for the demo.\n")
put("Documents/release-notes.md", "# Release day\n\n- [x] Orders load 40 times faster\n- [x] Apple Pay in the checkout\n- [ ] Write the announcement\n- [ ] Tell the support team\n\nTyped from another room.\n")
put(".claude.json", json.dumps({"cachedUsageUtilization": {"fetchedAtMs": int(now * 1000), "utilization": {"five_hour": {"utilization": 46, "resets_at": iso(now + 2.2 * 3600)}, "seven_day": {"utilization": 38, "resets_at": iso(now + 3.4 * 86400)}}}}))
for path, mb in {"code/shop-web/node_modules/.cache/pack.bin": 90, "code/shop-api/target/debug/shop-api": 160, "code/csv-parser/target/release/csv": 60, "Videos/team-demo.mp4": 140, "Downloads/ubuntu.iso": 220, "Pictures/holiday/2026.zip": 75, ".cache/browser/data.bin": 85, "Documents/budget.ods": 2, "Documents/notes.md": 1}.items():
    os.makedirs(os.path.dirname(f"{home}/{path}"), exist_ok=True); subprocess.run(["fallocate", "-l", f"{mb}M", f"{home}/{path}"], check=True)
for p, log in {"shop-api": ["Add orders endpoint", "Check stock before payment", "Paginate customers", "Log slow queries", "Return 404 for unknown orders"]}.items():
    git = ["git", "-C", f"{home}/code/{p}", "-c", "user.name=Sam", "-c", "user.email=sam@example.com", "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null"]
    subprocess.run([*git, "init", "-q", "-b", "main"], check=True)
    for m in log: subprocess.run([*git, "commit", "-q", "--allow-empty", "-m", m], check=True)
