#!/usr/bin/env python3
"""The dependency structure matrix (DSM) of the Rust code: which top-level module uses which, grouped
into the layers docs/ARCHITECTURE.md names (Layering), ordered from the bottom up. A use pointing up
a layer (or across to a sibling feature) is a violation: it makes a cycle. Standard library only.

  python3 tools/dsm/dsm.py               the numbers, and the worst violations
  python3 tools/dsm/dsm.py --check       fails if violations or the largest cycles grew past
                                         tools/dsm/baseline.json (a ratchet: only down)
  python3 tools/dsm/dsm.py --update      writes the baseline from this tree (after lowering them)
  python3 tools/dsm/dsm.py --svg FILE    the matrix as a picture (red: up, blue: down)
  python3 tools/dsm/dsm.py --module NAME who uses NAME (app/settings, core/store…), and what it uses
  python3 tools/dsm/dsm.py --impls       the files that still hold `impl Workspace` blocks, and how many

A module is a file or folder directly under src/ (app/…) or crates/core/src/ (core/…); a use is a
`crate::name`, `crate::{name, …}` or `fdl_core::name` outside tests. The root crate re-exports core's
modules, so an app `crate::store` is core/store. Counts are module pairs, not lines.
"""
import json, os, re, sys
from collections import Counter, defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
HERE = os.path.dirname(os.path.abspath(__file__))

# (layer, pattern), from the bottom up; a module takes the first that matches. Keep in step with
# docs/ARCHITECTURE.md (Layering). Feature layers of one level are listed one after the other: a use
# from a later one to an earlier one is counted as a violation only where `SIBLINGS` says so.
LAYERS = [
    ('核心·基础', r'core/(time|lang|paths|perf|app_dirs|proxy|emoji|palette|highlight|natural|spell|file_ids|vfs|order_key|hash|provenance|xml|drop_later|journal|image_bytes|disk|device|\(root\))$'),
    ('核心·实体', r'core/(model|props|comments|block_ref|diagram|picture|spacing|table_model|board_model|app_url|changes|library_paths|app_settings|object_model|doc_kind|feishu_link)$'),
    ('核心·画板引擎', r'core/board$'),
    ('核心·格式读写', r'core/(markdown|docxml|comment_sidecar|diff|merge|paste|html_page|template|guides|proofing|whiteboard|doc_stats|vault)$'),
    ('核心·编辑内核', r'core/editor$'),
    ('核心·数据库引擎', r'core/table$'),
    ('核心·文档库存储', r'core/(store|search|objects|meta|top_folders|shown|pins|lock|workspace|home|asset_users|versions|writers|data_images|object_codec|zip_export|siyuan|clip_html|merge_file|conflict_record|recovery|library_files|links)$'),
    ('核心·同步与历史', r'core/(sync_base|file_diff|history_ops|provenance_log|git_export|git_push|remote|control|mirror)$'),
    ('核心·接口', r'core/api$'),
    ('核心·其他', r'core/'),
    ('桌面·底层', r'app/(l10n|prefs|shell|devtools|platform|reduce_motion|assets|curl|url_session|logging|shortcuts|web_parts|crash|external_link|hotpatch|on_top|profile|zoom|nav_history|entries|disk_watch|local_files|show_aside|printing|siyuan|guides|android|ios_auth|ios_apple|agent_context|urls|pictures|clipboard|bidi|reminders)$'),
    ('桌面·设计系统', r'app/(design|ui|editor_ui|rich_text|theme|themes|input|fonts|font_\w+|emoji_style|toast|editor_theme|feishu_theme|thumb_style|regions|focus|highlight)$'),
    ('桌面·数据', r'app/(shared_store|page_order)$'),
    ('桌面·画板视图', r'app/board$'),
    ('桌面·编辑器视图', r'app/(editor|mermaid|spelling|typewriter|search|comments_page)$'),
    ('桌面·数据库视图', r'app/(table|folder_table)$'),
    ('桌面·存储接入', r'app/(local_folders|disk_poll|transfer|export|import_apps|import_sources|folder_zip|html|loading|onboarding)$'),
    ('桌面·侧栏与文件夹', r'app/(sidebar\w*|folders|folder_\w+|tabs|home\w*|tree\w*|move_dialog|trash|masonry|docmenu|docinfo|copy_path|pin_drag|quick_note|modes|assets_page|page_keys|lock_ui|restore|history\w*|file_history|thumb_text|templates)$'),
    ('桌面·同步界面', r'app/(cloud|profile\w*|mirror_settings|feishu)$'),
    ('桌面·移动与网页', r'app/(phone\w*|ios_\w+|web\w*)$'),
    ('桌面·AI 面板', r'app/(agent_\w+)$'),
    ('桌面·其他', r'app/'),
    ('桌面·外壳', r'app/(app|main|web|\(root\)|settings|render|window_control|native_header\w*|tray|single_instance|autostart|update|releases|selftest|big_alloc|changelog|usage)$'),
]
SHELL = '桌面·外壳'
# Layers side by side: a use between two of them, either way, is a violation too (engines don't use each other).
SIBLINGS = [{'核心·编辑内核', '核心·数据库引擎'}]
# Uses that go against the layering on purpose, each with its reason. They are drawn in the matrix but
# not counted as violations or cycles. Keep this short: a new entry needs a reason no hook can answer.
EXCEPTIONS = {
    ('app/editor', 'app/table'): 'A document embeds data tables (editor/datatable.rs) and a table opens '
        'its records\' notes as documents (记录详情, table/notes.rs): one view inside the other, both ways, '
        'by design. The table is the layer above; the embed is the exception.',
}
# Numbers that must stay under a ceiling, whatever the baseline.
# Fail at or above, whatever the baseline: the propagation cost; `impl Workspace` outside the window's
# own files, a `过渡` left behind, a paint priority outside design::layer and a downcast of a window's
# root to `Workspace`, held at none.
CEILINGS = {'propagation_cost': 20, 'workspace_impls_in_features': 1, 'transitional': 1, 'raw_priorities': 1, 'kit_outside_design': 1, 'root_downcasts': 1}

def test_only(root):
    """Files that are `#[cfg(test)] mod x;` of their parent: tests, not the architecture."""
    out = set()
    for dp, _, fs in os.walk(root):
        for f in fs:
            if not f.endswith('.rs'): continue
            here = dp if f in ('mod.rs', 'main.rs', 'lib.rs') else os.path.join(dp, f[:-3])
            for name in re.findall(r'#\[cfg\(test\)\]\s*(?:pub(?:\([^)]*\))? )?mod (\w+);', open(os.path.join(dp, f), errors='ignore').read()):
                out |= {os.path.join(here, f'{name}.rs'), os.path.join(here, name, 'mod.rs')}
    return out

def modules(root, side):
    out = defaultdict(list)
    tests = test_only(root)
    for dp, _, fs in os.walk(root):
        for f in fs:
            if not f.endswith('.rs') or os.path.join(dp, f) in tests: continue
            rel = os.path.relpath(os.path.join(dp, f), root).replace(os.sep, "/")
            if re.search(r'(^|/)(tests?|\w+_tests)\.rs$', rel) or '/tests/' in rel: continue
            top = rel.split('/')[0].removesuffix('.rs')
            out[f'{side}/{"(root)" if top in ("lib", "main") else top}'].append(os.path.join(dp, f))
    return out

def strip(text):
    """The code outside tests and comments."""
    text = re.sub(r'#\[cfg\(test\)\]\s*mod \w+\s*\{.*', '', text, flags=re.S)
    return re.sub(r'//[^\n]*', '', text)

def used(text):
    text = strip(text)
    for crate, body in re.findall(r'\b(crate|fdl_core)::\{([^}]*)\}', text):
        for name in re.findall(r'(?:^|,)\s*(\w+)', body): yield crate, name
    for crate, name in re.findall(r'\b(crate|fdl_core)::(\w+)', text): yield crate, name

def graph():
    core, app = modules(f'{ROOT}/crates/core/src', 'core'), modules(f'{ROOT}/src', 'app')
    names = lambda ms, side: {m.split('/', 1)[1] for m in ms}
    core_names, app_names = names(core, 'core'), names(app, 'app')
    edges = set()
    for side, ms in (('core', core), ('app', app)):
        for m, paths in ms.items():
            for p in paths:
                for crate, name in used(open(p, errors='ignore').read()):
                    if side == 'core' or crate == 'fdl_core':
                        to = f'core/{name}' if name in core_names else None
                    else:
                        to = f'app/{name}' if name in app_names else f'core/{name}' if name in core_names else None
                    if to and to != m: edges.add((m, to))
    return set(core) | set(app), edges

def layer(m):
    if re.match(LAYERS[-1][1], m): return SHELL
    for name, pattern in LAYERS:
        if re.match(pattern, m): return name
    return '桌面·其他'

ORDER = [n for n, _ in LAYERS]

def bad(a, b):
    """A use from layer `a` to layer `b` that breaks the layering: up, or across to a sibling."""
    return ORDER.index(b) > ORDER.index(a) or any(a in g and b in g and a != b for g in SIBLINGS)

def components(nodes, edges):
    """Tarjan's strongly connected components, iteratively."""
    out, index, low, stack, on, n = [], {}, {}, [], set(), [0]
    succ = defaultdict(list)
    for a, b in edges: succ[a].append(b)
    for root in sorted(nodes):
        if root in index: continue
        work = [(root, iter(succ[root]))]; index[root] = low[root] = n[0]; n[0] += 1; stack.append(root); on.add(root)
        while work:
            v, it = work[-1]
            w = next(it, None)
            if w is None:
                work.pop()
                if work: low[work[-1][0]] = min(low[work[-1][0]], low[v])
                if low[v] == index[v]:
                    c = set()
                    while True:
                        x = stack.pop(); on.discard(x); c.add(x)
                        if x == v: break
                    out.append(c)
            elif w not in index:
                index[w] = low[w] = n[0]; n[0] += 1; stack.append(w); on.add(w); work.append((w, iter(succ[w])))
            elif w in on: low[v] = min(low[v], index[w])
    return out

# The window's own files, where `impl Workspace` belongs: putting the window together and drawing it
# (app.rs, regions, focus), its tabs and where a page opens (tabs, nav_history, local_files: files and
# links opened here), its keys (page_keys), its window commands (on_top, zoom, sidebar_slide) and the
# place it was left in (restore), the open page's versions (versions: one viewed in its place, restored), its confirmation dialog (confirm: what features ask first, answered), the windows it opens (quick_note: a quick note's, a page's own), the open page's mode, lock and meta (page), the
# preferences followed in every window and the 设置 view it switches to (settings: its pages are
# `settings::view`'s), and what it holds of the library, following the changes features make and
# it makes itself (session, and src/app/session/).
def shell_file(f): return f in SHELL_FILES or f.startswith('src/app/session/')

SHELL_FILES = {f'src/app/{n}.rs' for n in ('tabs', 'regions', 'focus', 'on_top', 'zoom', 'sidebar_slide', 'nav_history', 'page_keys', 'restore', 'local_files', 'page', 'session', 'quick_note', 'settings', 'confirm', 'versions', 'phone')} | {'src/app.rs'}

def measure():
    nodes, edges = graph()
    counted = edges - set(EXCEPTIONS)
    pairs = Counter((layer(a), layer(b)) for a, b in edges if layer(a) != layer(b))
    up = Counter((layer(a), layer(b)) for a, b in counted if bad(layer(a), layer(b)))
    cyc = lambda side: max((len(c) for c in components({n for n in nodes if n.startswith(side)}, {e for e in counted if e[0].startswith(side) and e[1].startswith(side)})), default=0)
    succ = defaultdict(set)
    for a, b in edges: succ[a].add(b)
    reach = 0
    for n in nodes:
        seen, todo = {n}, [n]
        while todo:
            for w in succ[todo.pop()] - seen: seen.add(w); todo.append(w)
        reach += len(seen)
    into = Counter(b for _, b in edges)
    # `Workspace` (app.rs) is the shell's: a module outside the shell layer that writes `impl Workspace`
    # or names it (`app::Workspace`) is reaching into the window instead of sending it a command.
    ws = re.compile(r'\bimpl(?:<[^>]*>)?\s+Workspace\b|\bapp::Workspace\b')
    apps = modules(f'{ROOT}/src', 'app')
    outside = sorted(m for m, paths in apps.items() if layer(m) != SHELL and any(ws.search(strip(open(p, errors='ignore').read())) for p in paths))
    # Inside the shell too, `impl Workspace` is for the window itself (putting it together, its layout, routing):
    # a feature holds its own state in an entity of its own and asks the window through events or commands.
    # The blocks left, counted down to that (docs/ARCHITECTURE.md, Layering); those outside the
    # window's own files (SHELL_FILES) counted down to none.
    impls = re.compile(r'^\s*impl(?:<[^>]*>)?\s+(?:crate::app::)?Workspace\b', re.M)
    blocks = Counter({os.path.relpath(p, ROOT).replace(os.sep, "/"): len(impls.findall(strip(open(p, errors='ignore').read()))) for ps in apps.values() for p in ps})
    # A step of a refactor that leaves the code in between says so (`// 过渡: …`, what it waits for);
    # none may stay behind: counted, and held at none.
    marks = sum(open(os.path.join(dp, f), errors='ignore').read().count('过渡:') for top in ('src', 'crates') for dp, _, fs in os.walk(os.path.join(ROOT, top)) if '/target' not in dp for f in fs if f.endswith('.rs'))
    # An overlay's paint order is a step of design::layer's ladder, named there: a priority written
    # anywhere else (a number, a variable) is counted, and held at none.
    pri = re.compile(r'\bwith_priority\(\s*(?!(?:crate::|super::)?(?:design::)?layer::)')
    raw = sum(len(pri.findall(strip(open(os.path.join(dp, f), errors='ignore').read()))) for dp, _, fs in os.walk(os.path.join(ROOT, 'src')) for f in fs if f.endswith('.rs') and os.path.join(dp, f) != os.path.join(ROOT, 'src/design/layer.rs'))
    # GPUI Kit (gpui-component, gpui-base) is the design system's: Quiet's components are built on it
    # and the rest of the app uses those (`design::kit`), so no module outside that layer names it.
    kit = re.compile(r'\bgpui_(?:component|base)\b')
    kit_out = sorted(m for m, paths in apps.items() if layer(m) != '桌面·设计系统' and any(kit.search(strip(open(p, errors='ignore').read())) for p in paths))
    # A window's root is GPUI Kit's `Root` (design::kit::open): a downcast of it to the view it shows
    # finds nothing. The shell's windows are found through `app::{Win, workspaces, ws_in}`, which go
    # through `design::kit`; a downcast to `Workspace` (or `Self` in app.rs) anywhere is counted, held at none.
    dc = re.compile(r'\.downcast::<\s*(?:Self|(?:crate::)?(?:app::)?Workspace)\s*>')
    downcasts = sum(len(dc.findall(strip(open(os.path.join(dp, f), errors='ignore').read()))) for dp, _, fs in os.walk(os.path.join(ROOT, 'src')) for f in fs if f.endswith('.rs'))
    return {
        'modules': len(nodes), 'module_edges': len(edges), 'layer_edges': sum(pairs.values()), 'violations': sum(up.values()),
        'largest_cycle_app': cyc('app/'), 'largest_cycle_core': cyc('core/'),
        'propagation_cost': round(100 * reach / len(nodes) ** 2, 1),
        'shell_used_by': sum(1 for a, b in edges if layer(b) == SHELL and layer(a) != SHELL),
        'settings_used_by': into['app/settings'], 'app_used_by': into['app/app'],
        'workspace_outside_shell': len(outside),
        'workspace_impls': sum(blocks.values()), 'workspace_impl_files': sum(1 for v in blocks.values() if v),
        'workspace_impls_in_features': sum(v for f, v in blocks.items() if not shell_file(f)),
        'transitional': marks, 'raw_priorities': raw,
        'kit_outside_design': len(kit_out), 'root_downcasts': downcasts,
    }, pairs, up, edges, blocks

RATCHET = ('violations', 'largest_cycle_app', 'largest_cycle_core', 'shell_used_by', 'workspace_outside_shell', 'workspace_impls', 'workspace_impl_files', 'workspace_impls_in_features', 'transitional')

def svg(pairs, numbers, path):
    names = [n for n in ORDER if any(n in k for k in pairs)]
    i, cell, left, top = {n: k for k, n in enumerate(names)}, 34, 150, 170
    w = left + cell * len(names) + 20
    out = [f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{w + 30}" font-family="PingFang SC, Hiragino Sans GB, sans-serif" font-size="11">',
           f'<rect width="100%" height="100%" fill="#fff"/><text x="10" y="20" font-size="13">依赖结构矩阵：行依赖列，蓝＝向下（合规），红＝向上（违规）。违规 {numbers["violations"]}/{numbers["layer_edges"]}，最大环 桌面 {numbers["largest_cycle_app"]}、核心 {numbers["largest_cycle_core"]}，传播代价 {numbers["propagation_cost"]}%</text>']
    for n, k in i.items():
        out.append(f'<text x="{left - 6}" y="{top + k * cell + cell * .6}" text-anchor="end">{n}</text>')
        out.append(f'<text transform="translate({left + k * cell + cell * .6},{top - 6}) rotate(-60)">{n}</text>')
        out.append(f'<rect x="{left + k * cell}" y="{top + k * cell}" width="{cell}" height="{cell}" fill="#d9d9d9"/>')
    for (a, b), v in pairs.items():
        r, c = i[a], i[b]
        col = '#c0392b' if c > r else '#2e86c1'
        out.append(f'<rect x="{left + c * cell}" y="{top + r * cell}" width="{cell}" height="{cell}" fill="{col}" fill-opacity="{min(1, .25 + v / 25):.2f}"/>')
        out.append(f'<text x="{left + c * cell + cell / 2}" y="{top + r * cell + cell * .62}" text-anchor="middle" fill="#fff">{v}</text>')
    out.append('</svg>')
    open(path, 'w').write('\n'.join(out))

def main():
    numbers, pairs, up, edges, blocks = measure()
    base_path = os.path.join(HERE, 'baseline.json')
    if '--svg' in sys.argv: svg(pairs, numbers, sys.argv[sys.argv.index('--svg') + 1])
    if '--module' in sys.argv:
        m = sys.argv[sys.argv.index('--module') + 1]
        print(f'{m} ({layer(m)}) is used by:'); [print(f'  {a} ({layer(a)})') for a, b in sorted(edges) if b == m]
        print(f'{m} uses:'); [print(f'  {b} ({layer(b)})') for a, b in sorted(edges) if a == m]
        return
    if '--impls' in sys.argv:
        for f, n in sorted(blocks.items()):
            if n: print(f'{n:3}  {f}' + ('  (the window\'s own)' if shell_file(f) else ''))
        print(f'{numbers["workspace_impls"]} blocks in {numbers["workspace_impl_files"]} files'); return
    print(json.dumps(numbers, ensure_ascii=False))
    ups = sorted(f'{a} → {b}' for a, b in edges - set(EXCEPTIONS) if bad(layer(a), layer(b)))
    if '--update' in sys.argv:
        open(base_path, 'w').write(json.dumps({**{k: numbers[k] for k in RATCHET}, 'uses_up': ups}, indent=1, ensure_ascii=False) + '\n'); print('baseline written'); return
    if '--check' in sys.argv:
        base = json.load(open(base_path))
        worse = [f'{k}: {numbers[k]} > {base[k]}' for k in RATCHET if numbers[k] > base.get(k, numbers[k])]
        worse += [f'{k}: {numbers[k]} ≥ {v} (the ceiling)' for k, v in CEILINGS.items() if numbers[k] >= v]
        if worse:
            print('dsm: the layering got worse (docs/ARCHITECTURE.md, Layering):\n  ' + '\n  '.join(worse), file=sys.stderr)
            new = [u for u in ups if u not in set(base.get('uses_up', []))]
            if new: print('  new uses pointing up a layer (move the code down, or send a command: shell.rs):\n    ' + '\n    '.join(new), file=sys.stderr)
            sys.exit(1)
        better = [k for k in RATCHET if numbers[k] < base.get(k, numbers[k])]
        if better: print(f'dsm: better than the baseline ({", ".join(better)}): lower it with `python3 tools/dsm/dsm.py --update`')
        return
    for (a, b), v in sorted(up.items(), key=lambda kv: -kv[1])[:15]: print(f'  {a} → {b}: {v}')
    for (a, b), why in EXCEPTIONS.items(): print(f'  exception {a} → {b}: {why}')

main()
