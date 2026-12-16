"""From a hybrid .torrent: a v1-only and a v2-only one, and the magnet link of each.
Also checks .torrent files saved by layers-check: does each v2 one hold all its piece layers?
scripts/v2fix.py make <hybrid.torrent> <out folder>      v2fix.py look <file>..."""
import hashlib, sys, pathlib

def dec(b, i=0):
    c = b[i:i+1]
    if c == b'i':
        e = b.index(b'e', i); return int(b[i+1:e]), e + 1
    if c in (b'l', b'd'):
        i += 1; out = [] if c == b'l' else {}
        while b[i:i+1] != b'e':
            if c == b'l':
                v, i = dec(b, i); out.append(v)
            else:
                k, i = dec(b, i); v, i = dec(b, i); out[k] = v
        return out, i + 1
    colon = b.index(b':', i); n = int(b[i:colon]); return b[colon+1:colon+1+n], colon + 1 + n

def enc(x):
    if isinstance(x, int): return b'i%de' % x
    if isinstance(x, bytes): return b'%d:%s' % (len(x), x)
    if isinstance(x, list): return b'l' + b''.join(map(enc, x)) + b'e'
    return b'd' + b''.join(enc(k) + enc(x[k]) for k in sorted(x)) + b'e'

def roots(tree, out):
    for k, v in tree.items():
        if k == b'' and isinstance(v, dict) and b'length' in v: out.append(v)
        elif isinstance(v, dict): roots(v, out)
    return out

def look(path):
    t, _ = dec(pathlib.Path(path).read_bytes())
    info = t[b'info']
    if b'file tree' not in info:
        return f'{path}: v1 only, fine'
    plen, layers = info[b'piece length'], t.get(b'piece layers', {})
    missing = [f for f in roots(info[b'file tree'], []) if f[b'length'] > plen and f[b'pieces root'] not in layers]
    short = [f for f in roots(info[b'file tree'], []) if f[b'length'] > plen and f[b'pieces root'] in layers and len(layers[f[b'pieces root']]) != 32 * -(-f[b'length'] // plen)]
    kind = 'hybrid' if b'pieces' in info else 'v2 only'
    return f'{path}: {kind}, files needing layers: {sum(1 for f in roots(info[b"file tree"], []) if f[b"length"] > plen)}, missing {len(missing)}, wrong length {len(short)}' + (' BAD' if missing or short else ' fine')

if sys.argv[1] == 'make':
    raw = pathlib.Path(sys.argv[2]).read_bytes(); t, _ = dec(raw); out = pathlib.Path(sys.argv[3])
    info = t[b'info']
    v1 = {b'info': {k: v for k, v in info.items() if k not in (b'file tree', b'meta version')}}
    v2 = {b'info': {k: v for k, v in info.items() if k not in (b'pieces', b'files', b'length')}, b'piece layers': t[b'piece layers']}
    for name, tt in (('v1', v1), ('v2', v2), ('hybrid', t)):
        b = enc(tt); (out / f'{name}.torrent').write_bytes(b) if name != 'hybrid' else None
        i = enc(tt[b'info'])
        links = []
        if b'pieces' in tt[b'info']: links.append('xt=urn:btih:' + hashlib.sha1(i).hexdigest())
        if b'file tree' in tt[b'info']: links.append('xt=urn:btmh:1220' + hashlib.sha256(i).hexdigest())
        (out / f'{name}.magnet').write_text('magnet:?' + '&'.join(links))
        print(name, look(out / f'{name}.torrent'))
else:
    for p in sys.argv[2:]: print(look(p))
