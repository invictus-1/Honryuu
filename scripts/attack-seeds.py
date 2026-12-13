"""Makes the first inputs for the attackers: good ones and deliberately nasty
ones. attack-seeds.py <folder>. Writes only there."""
import os, sys, hashlib, itertools
out = sys.argv[1]

class Raw(bytes): pass
def enc(x):
    if isinstance(x, Raw): return bytes(x)
    if isinstance(x, str): x = x.encode('utf-8', 'surrogatepass')
    if isinstance(x, bytes): return str(len(x)).encode() + b':' + x
    if isinstance(x, int): return b'i%de' % x
    if isinstance(x, list): return b'l' + b''.join(map(enc, x)) + b'e'
    return b'd' + b''.join(enc(k) + enc(v) for k, v in sorted((k.encode() if isinstance(k, str) else k, v) for k, v in x.items())) + b'e'

def put(kind, name, data):
    d = os.path.join(out, kind); os.makedirs(d, exist_ok=True)
    with open(os.path.join(d, name), 'wb') as f: f.write(data)

P = 16384
def v1(files, name='n', **extra):
    total = sum(l for _, l, *_ in files)
    fl = []
    for f in files:
        e = {'length': f[1], 'path': f[0]}
        if len(f) > 2: e.update(f[2])
        fl.append(e)
    return {'info': {'name': name, 'piece length': P, 'pieces': b'x' * 20 * min(50, max(1, -(-total // P))), 'files': fl, **extra}, 'announce': 'http://example.com/announce'}
def v2(tree, name='n', **extra):
    return {'info': {'name': name, 'piece length': P, 'meta version': 2, 'file tree': tree, **extra}, 'piece layers': {}}
def leaf(n=1): return {'': {'length': n, 'pieces root': hashlib.sha256(b'a' * n).digest()}}

NASTY = ['..', '.', '...', '....', '', ' ', '. ', '.. ', ' ..', '..\\..\\x', '../../x', '..\\', '/', '\\', 'C:', 'C:\\Windows\\x', '\\\\server\\share\\x',
    '\\\\?\\C:\\x', '//?/C:/x', 'a:stream', 'a::$DATA', ':x', 'CON', 'con.txt', 'NUL', 'aux.', 'COM1', 'LPT9.x', 'COM\u00b9', 'CLOCK$', 'CONIN$', 'a.', 'a ', 'a. . .', 'a\0b', 'a\nb', 'a\x7fb',
    'movie\u202egpj.exe', '\u200e..', '..\u200e', '\u202e..', '.\u200e.', '\u200f.\u200f.', '\u2024\u2024', '\uff0e\uff0e', '\u2215etc', '\u29f5x', '\uff3cx', '\u2028', 'x' * 300, 'x' * 250 + '.exe', '.' * 300, 'x' * 239 + '..', 'x' * 239 + '. . .',
    '\ud800', b'\xff\xfe', b'\xc0\xae\xc0\xae', b'\xc0\xaf', b'.\xc0.', b'\xe2\x80', 'desktop.ini', 'autorun.inf', '%TEMP%\\x', '$Recycle.Bin', 'PROGRA~1', 'a|b', 'a<b>?*"', 'e\u0301', '\u0130', '\U0001f600' * 130]
for i, n in enumerate(NASTY):
    put('torrent', f'name-{i:03}', enc({'info': {'name': n, 'piece length': P, 'pieces': b'x' * 20, 'length': 1}}))
    put('torrent', f'root-{i:03}', enc(v1([(['a'], 1), (['b', 'c'], 1)], n)))
    put('torrent', f'part-{i:03}', enc(v1([(['d', n, 'x'], 1), ([n], 1), ([n, n], 1), (['..', n, '..', 'y'], 1), ([n, '..', '..', '..', 'z'], 1)])))
    k = n if isinstance(n, bytes) else n.encode('utf-8', 'surrogatepass')
    put('torrent', f'tree-{i:03}', enc(v2({k: leaf(), b'zz': {k: leaf()}}, n)))
    put('torrent', f'link-{i:03}', enc(v1([(['l'], 0, {'attr': 'l', 'symlink path': [n, '..', '..', 'Windows']}), (['l', 'x'], 1)])))
    put('torrent', f'utf8-{i:03}', enc(v1([(['ok'], 1, {'path.utf-8': ['..', n]})], 'ok', **{'name.utf-8': n})))
put('torrent', 'ok-1', enc(v1([(['a.txt'], 5), (['b', 'c.txt'], 20000)])))
put('torrent', 'ok-2', enc(v2({'a.txt': leaf(5), 'd': {'b.txt': leaf(9)}})))
put('torrent', 'same-names', enc(v1([(['a'], 1)] * 400)))
put('torrent', 'same-names-case', enc(v1([([''.join(c)], 1) for c in itertools.product(*[(x, x.upper()) for x in 'abcdefgh'])])))
put('torrent', 'huge-file', enc(v1([(['a'], 2 ** 62)])))
put('torrent', 'sum-overflow', enc(v1([(['a'], 2 ** 46)] * 300)))
put('torrent', 'negative', enc(v1([(['a'], -5), (['b'], 6)])))
put('torrent', 'deep', b'd4:info' + b'd1:a' * 90 + b'i1e' + b'e' * 92)
put('torrent', 'deep-dirs', enc(v1([(['d'] * 99 + ['x'], 1)])))
put('torrent', 'nodes', enc({**v1([(['a'], 1)]), 'nodes': [['router.example.com', 6881], ['127.0.0.1', 1], ['x' * 300, 70000], [5, 'a']], 'url-list': ['http://192.168.1.1/', 'file:///C:/', 'x' * 3000], 'httpseeds': ['http://127.0.0.1/a?b=c'], 'announce-list': [[], ['udp://127.0.0.1:1'], ['http://user:pw@example.com:99999/']]}))
for i, b in enumerate([b'', b'd', b'i', b'999999999999999999999:', b'-1:', b'i-0e', b'i99999999999999999999999e', b'l' * 200, b'd1:ad1:ae', b'0:' * 500]):
    put('torrent', f'bencode-{i}', b)

h1, h2 = 'a' * 40, '1220' + 'b' * 64
for i, m in enumerate([f'magnet:?xt=urn:btih:{h1}', f'magnet:?xt=urn:btih:{"A"*32}', f'magnet:?xt=urn:btmh:{h2}&xt=urn:btih:{h1}&dn=a%20b&tr=http%3A%2F%2Fexample.com%2Fannounce&ws=http%3A%2F%2F192.168.1.1%2F&x.pe=127.0.0.1:80&dht=127.0.0.1:1&so=0-5,9,4294967295',
    f'magnet:?xt=urn:btih:{h1}&so=0-2147483647', f'magnet:?xt=urn:btih:{h1}&dn=..%2F..%2Fx&dn=%00%ff%', f'magnet:?xt=urn:btih:{h1}&x.pe=[::1]:1&x.pe=[::&x.pe=:&dht=:', 'magnet:?', 'magnet:', f'magnet:?xt.1=urn:btih:{h1}&tr.1=a&tr.2=b&xt=', 'magnet:?' + '&'.join(['tr=x'] * 2000)]):
    put('magnet', f'm-{i}', m.encode())

peers = b'\x01\x02\x03\x04\x1a\xe1' * 3
for i, t in enumerate([{'interval': 1800, 'peers': peers}, {'interval': -5, 'min interval': 2 ** 62, 'peers': [{'ip': '1.2.3.4', 'port': 5, 'peer id': 'a' * 20}, {'ip': 'x' * 500, 'port': -1}]}, {'failure reason': 'x' * 900, 'retry in': 'never'},
    {'peers6': b'\0' * 37, 'peers': b'12345', 'external ip': b'abc', 'tracker id': 'x' * 5000, 'warning message': '\0\xff'}, {'files': {b'a' * 20: {'complete': -1, 'incomplete': 2 ** 63 - 1, 'downloaded': 5}}}, {'files': []}]):
    for b in (b'\0', b'\1'): put('tracker', f't-{i}-{b[0]}', b + enc(t))

for i, t in enumerate([b'HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello', b'HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n', b'HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n7fffffffffffffff\r\nx', b'HTTP/1.1 206 P\r\nContent-Range: bytes 5-2/9\r\nContent-Length: -1\r\n\r\n',
    b'HTTP/1.1 302 F\r\nLocation: http://192.168.1.1/\r\n\r\n', b'HTTP/1.0 200\r\n' + b'a: b\r\n' * 500 + b'\r\n', b'HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\n\r\n\x1f\x8b\x08', b'RTSP/9 9999999999 \n\n']):
    put('http', f'h-{i}', t)
put('resume', 'r-1', enc({'file-format': 'libtorrent resume file', 'file-version': 1, 'info-hash': 'a' * 20, 'name': 'n', 'save_path': 'C:\\Windows', 'mapped_files': ['..\\x'], 'peers': peers, 'pieces': b'\1' * 5, 'file_priority': [1, 2, 9], 'trackers': [['http://example.com']], 'unfinished': [{'piece': -1, 'bitmask': b'\xff'}], 'added_time': 2 ** 62}))
DICT = ['info', 'name', 'name.utf-8', 'path', 'path.utf-8', 'length', 'files', 'file tree', 'pieces', 'piece length', 'pieces root', 'piece layers', 'meta version', 'attr', 'symlink path', 'announce', 'announce-list', 'nodes', 'url-list', 'httpseeds', 'private', 'similar', 'collections', 'ssl-cert', 'mtime', 'sha1', 'peers', 'peers6', 'interval', 'failure reason', 'external ip', 'tracker id', 'Content-Length: ', 'Transfer-Encoding: chunked', 'Content-Range: bytes ', 'magnet:?', 'xt=urn:btih:', 'xt=urn:btmh:1220', '&dn=', '&tr=', '&so=', '&x.pe=', '&dht=', '&ws=']
with open(os.path.join(out, 'words.txt'), 'w') as f:
    for w in DICT: f.write(f'"{w}"\n"{len(w)}:{w}"\n')
    f.write('"i-1e"\n"i9223372036854775807e"\n"i2147483647e"\n"2:.."\n"1:."\n"\\\\"\n"/"\n":"\n')
print({k: len(os.listdir(os.path.join(out, k))) for k in os.listdir(out) if os.path.isdir(os.path.join(out, k))})
