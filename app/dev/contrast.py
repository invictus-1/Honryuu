"""Checks that every theme can be read: contrast of the text colours on what they stand on (WCAG).
python app/dev/contrast.py   prints only what's too weak, then the number of checks"""
import pathlib
import re

UI = pathlib.Path(__file__).parent.parent / 'ui'
css = re.sub(r'/\*.*?\*/', '', (UI / 'app.css').read_text('utf-8') + (UI / 'themes.css').read_text('utf-8'), flags=re.S)
tokens = lambda body: dict(re.findall(r'--([\w-]+):\s*([^;]+);', body))
base = tokens(re.search(r':root\s*{(.*?)}', css, re.S)[1])
themes = {'keiryu': base} | {n: base | tokens(b) for n, b in re.findall(r'\[data-theme="(\w+)"\]\s*{(.*?)}', css, re.S)}


def rgb(c):
    c = c.lstrip('#')
    c = ''.join(x * 2 for x in c) if len(c) == 3 else c
    return [int(c[i:i + 2], 16) for i in (0, 2, 4)]


def over(top, part, under):
    return [a * part + b * (1 - part) for a, b in zip(top, under)]


def light(c):
    v = [x / 255 / 12.92 if x / 255 <= .04045 else ((x / 255 + .055) / 1.055) ** 2.4 for x in c]
    return .2126 * v[0] + .7152 * v[1] + .0722 * v[2]


def contrast(a, b):
    a, b = sorted((light(a), light(b)), reverse=True)
    return (a + .05) / (b + .05)


n = weak = 0
for name, t in themes.items():
    c = {k: rgb(v) for k, v in t.items() if re.fullmatch(r'#[0-9a-f]{3}|#[0-9a-f]{6}', v)}
    rests = t.get('tint') and [int(x) for x in t['tint'].split()]
    ground = {k: c[k] for k in ('deep', 'bed', 'stone', 'float')}
    water = {f'{k} in a row': over(c[k], p, c['bed']) for k, p in (('f1', .62), ('f2', .62), ('g1', .5), ('g2', .5), ('r1', .75), ('r2', .75), ('e1', .62), ('e2', .62))}
    checks = [(i, g, ground[g], 4.5) for i in ('ink', 'soft') for g in ground] + [('faint', g, ground[g], 4) for g in ground]
    checks += [(i, g, v, 4.5) for i in ('ink', 'soft') for g, v in water.items()]
    checks += [('bad-ink', g, water[g], 4.5) for g in ('e1 in a row', 'e2 in a row')] + [('bad-ink', 'stone', c['stone'], 4.5), ('warn-ink', 'stone', over(c['amber'], .13, c['stone']), 4.5)]
    checks += [('foam', g, v, 4.5) for g, v in [*ground.items(), *water.items()] if not g.startswith(('r', 'e'))]
    checks += [('on', 'foam', c['foam'], 4.5), ('on', 'foam-2', c['foam-2'], 4.5), ('on', 'water', c['water'], 3), ('ink', 'stone-2', c['stone-2'], 4.5), ('soft', 'stone-2', c['stone-2'], 4.5)]
    checks += [('ink', 'plain button', over(rests, .07, c['stone']), 4.5)]
    checks += [(i, 'bed', c['bed'], 3) for i in ('water', 'moss', 'shu', 'amber', 'down', 'up')]
    for ink, ground_name, g, least in checks:
        n += 1
        v = contrast(c[ink], g)
        if v < least:
            weak += 1
            print(f'{name}: {ink} on {ground_name} {v:.2f}, wanted {least}')
print(f'{n} checks, {weak} too weak')
