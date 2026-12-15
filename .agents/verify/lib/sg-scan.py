"""用 ast-grep 扫 Rust 源码，供各 lint 约束的 check.sh 调用。
用法：python3 -I sg-scan.py <约束名> <ast-grep 约束文件> <允许清单文件或 -> <路径>...
允许清单：每行一个相对 git 顶层的文件路径（整个文件命中都不算违反），或「路径<TAB>命中原文的第一行」（只放过这一处），
# 开头是注释。
退出码：0 过；1 拦（有命中，或有 ast-grep-ignore 豁免注释，或要扫的路径不存在、一个 .rs 都没有）；2 检查出错（ast-grep 没装、出错）。
扫描范围取路径下全部 .rs（含被 git 忽略的、隐藏目录里的），只扣掉 target/。"""
import json, os, subprocess, sys

name, rule, allow_file, *paths = sys.argv[1:]
allow = set()
if allow_file != '-':
    allow = {l.rstrip('\n') for l in open(allow_file) if l.strip() and not l.startswith('#')}
missing = [p for p in paths if not os.path.exists(p)]
files = []
for p in paths:
    for root, dirs, fs in os.walk(p, followlinks=True):
        dirs[:] = [d for d in dirs if d != 'target']
        files += [os.path.join(root, f) for f in fs if f.endswith('.rs')]
if missing or not files:
    print(f'{name}: 要扫的路径不存在或没有 .rs 文件：{missing or paths}')
    sys.exit(1)
try:
    r = subprocess.run(['ast-grep', 'scan', '--rule', rule, '--json=stream', '--no-ignore', 'hidden', '--no-ignore', 'dot',
                        '--no-ignore', 'exclude', '--no-ignore', 'global', '--no-ignore', 'vcs', *sorted(files)],
                       capture_output=True, text=True)
except FileNotFoundError:
    print(f'{name}: 没有装 ast-grep', file=sys.stderr)
    sys.exit(2)
if r.returncode not in (0, 1) or any(l.startswith('ERROR') for l in r.stderr.splitlines()):
    print(f'{name}: ast-grep 出错：{r.stderr.strip()[:500]}', file=sys.stderr)
    sys.exit(2)
hits = []
for line in r.stdout.splitlines():
    m = json.loads(line)
    f = os.path.relpath(m['file'])
    if f in allow or f + '\t' + m['text'].splitlines()[0] in allow:
        continue
    hits.append(f"{f}:{m['range']['start']['line'] + 1} {m.get('message') or m['text'].splitlines()[0][:100]}")
for f in files:
    for i, l in enumerate(open(f, encoding='utf-8', errors='replace'), 1):
        if 'ast-grep-ignore' in l:
            hits.append(f'{os.path.relpath(f)}:{i} 豁免注释 ast-grep-ignore 不算数')
if hits:
    print(f'{name}: 找到 {len(hits)} 处违反')
    print('\n'.join(sorted(set(hits))))
    sys.exit(1)
print(f'{name}: ok ({len(files)} files)')
