"""约束 core-pure/no-io-deps：读 cargo metadata 给出的 aq-core 直接依赖（按真实包名，`package =` 改名的也认得），
普通依赖和 build 依赖只能是 allow.txt 列的 crate。
用法：python3 -I check.py [metadata.json]（不给文件就在 git 顶层跑 cargo metadata --no-deps：只读清单，不解析、不改 Cargo.lock）。
退出码：0 过；1 拦（有不在清单里的依赖，或找不到 aq-core）；2 检查出错（cargo metadata 失败、输出解析不了）。"""
import json, os, subprocess, sys

NAME = 'core-pure/no-io-deps'
here = os.path.dirname(os.path.abspath(__file__))
allow = {l.strip() for l in open(os.path.join(here, 'allow.txt')) if l.strip() and not l.startswith('#')}
if len(sys.argv) > 1:
    text = open(sys.argv[1]).read()
else:
    r = subprocess.run(['cargo', 'metadata', '--format-version', '1', '--no-deps', '--offline'], capture_output=True, text=True)
    if r.returncode != 0:
        print(f'{NAME}: cargo metadata 失败：{r.stderr.strip()[:300]}', file=sys.stderr)
        sys.exit(2)
    text = r.stdout
try:
    m = json.loads(text)
    core = [p for p in m['packages'] if p['name'] == 'aq-core']
except (ValueError, KeyError, TypeError) as e:
    print(f'{NAME}: cargo metadata 的输出解析不了：{e}', file=sys.stderr)
    sys.exit(2)
if len(core) != 1:
    print(f'{NAME}: 工作区里找不到唯一的 aq-core（找到 {len(core)} 个）')
    sys.exit(1)
bad = []
for d in core[0]['dependencies']:
    if d['kind'] != 'dev' and d['name'] not in allow:
        bad.append(f"crates/aq-core/Cargo.toml {d['name']}（{d['kind'] or 'normal'}）不在允许清单里")
if bad:
    print(f'{NAME}: aq-core 有 {len(bad)} 个不在允许清单里的依赖')
    print('\n'.join(sorted(bad)))
    sys.exit(1)
print(f'{NAME}: ok')
