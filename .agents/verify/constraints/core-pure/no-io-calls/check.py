"""约束 core-pure/no-io-calls：对 aq-core 的非测试代码跑 clippy，本目录 clippy.toml 列的 IO、时间、进程、环境 API
和 unsafe 一律报出来。CLIPPY_CONF_DIR 指到本目录：仓库里任何 clippy.toml 都替换不了这份清单；
--force-warn：源码里的 #[allow(...)] / #[expect(...)] 压不住。
用法：在 git 顶层 python3 -I check.py。
退出码：0 过；1 拦（有命中）；2 检查出错（cargo、clippy 没装，编译不过，清单不在）。"""
import json, os, subprocess, sys

NAME = 'core-pure/no-io-calls'
LINTS = ['clippy::disallowed_methods', 'clippy::disallowed_types', 'clippy::disallowed_macros', 'unsafe_code']
HERE = os.path.dirname(os.path.abspath(__file__))
if not os.path.isfile(os.path.join(HERE, 'clippy.toml')):
    print(f'{NAME}: 约束目录里没有 clippy.toml', file=sys.stderr)
    sys.exit(2)
args = ['cargo', 'clippy', '-p', 'aq-core', '--lib', '--message-format=json', '--']
for l in LINTS:
    args += ['--force-warn', l]
env = {k: v for k, v in os.environ.items() if k not in ('RUSTFLAGS', 'CARGO_ENCODED_RUSTFLAGS', 'CLIPPY_ARGS')}
env['CLIPPY_CONF_DIR'] = HERE
try:
    r = subprocess.run(args, capture_output=True, text=True, env=env)
except FileNotFoundError:
    print(f'{NAME}: 没有 cargo', file=sys.stderr)
    sys.exit(2)
hits, errors, saw_core = [], [], False
for line in r.stdout.splitlines():
    try:
        m = json.loads(line)
    except ValueError:
        continue
    if m.get('reason') != 'compiler-message':
        continue
    if m.get('target', {}).get('name') == 'aq_core':
        saw_core = True
    d = m['message']
    code = (d.get('code') or {}).get('code', '')
    span = next((s for s in d.get('spans', []) if s.get('is_primary')), None)
    where = f"{span['file_name']}:{span['line_start']}" if span else '?'
    if code in LINTS:
        hits.append(f"{where} {code}: {d['message']}")
    elif d.get('level') == 'error':
        errors.append(f"{where} {d['message']}")
if r.returncode != 0 and not hits:
    print(f'{NAME}: clippy 失败：' + ('\n'.join(errors[:5]) or r.stderr.strip()[-500:]), file=sys.stderr)
    sys.exit(2)
if hits:
    print(f'{NAME}: aq-core 有 {len(hits)} 处调用了禁用的 API')
    print('\n'.join(sorted(set(hits))))
    sys.exit(1)
print(f'{NAME}: ok')
