"""Step 3, the attack test: plays a hostile tracker, web server, DHT and crowd of
strangers against attack_live.exe. Everything on loopback (127.0.0.x) only.

  python attack-live.py <work folder> <attack_live.exe> <seconds> <filter 1|0> <seed>

Traps: every trick that should make the app call an address it must never call
has its own port on 127.0.0.2, which stands for a device in the home network.
With filter 0 the traps must be hit (that proves they work), with 1 never.
"""
import gzip, hashlib, importlib.util, os, random, re, socket, struct, subprocess, sys, threading, time, collections
work, exe, secs, filt, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), sys.argv[4], int(sys.argv[5])
rnd = random.Random(seed)
HERE = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(HERE, 'attack-seeds.py'), encoding='utf-8').read().split("for i, n in enumerate(NASTY):")[0].replace('out = sys.argv[1]', 'out = ""')
ns = {}; exec(compile(src, 'seeds', 'exec'), ns); enc, NASTY = ns['enc'], ns['NASTY']

inn, save = os.path.join(work, 'in'), os.path.join(work, 'deep', 'er', 'dl')
os.makedirs(inn); os.makedirs(save)
A, TRAP = '127.0.0.1', '127.0.0.2'
CATS = ['tracker-http-address', 'tracker-http-name', 'tracker-udp-address', 'tracker-udp-name', 'webseed-address', 'webseed-name',
        'tracker-redirect', 'webseed-redirect', 'dht-name', 'dht-address', 'people-from-tracker', 'people-from-people', 'magnet-tracker', 'magnet-webseed', 'magnet-person']
hits = collections.Counter(); stats = collections.Counter(); stop = False
port_of = {}

def trap(cat, host=TRAP, port=0):
    while True:  # Windows keeps some ports for itself, so try until one is free for both
        t = socket.socket(); u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        try: t.bind((host, port)); p = t.getsockname()[1]; u.bind((host, p)); break
        except PermissionError: t.close(); u.close()
    t.listen(50); port_of[cat] = p
    def tl():
        while True:
            c, _ = t.accept(); hits[cat] += 1; c.close()
    def ul():
        while True:
            try: u.recvfrom(4096); hits[cat] += 1
            except OSError: pass
    for f in (tl, ul): threading.Thread(target=f, daemon=True).start()
for c in CATS: trap(c)
LOWPORT = 900 + seed % 100
trap('server-port', A, LOWPORT)  # ports below 1024 must not be called for people

def mutate(b, r):
    b = bytearray(b)
    for _ in range(r.choice([0, 1, 1, 2, 5, 20])):
        k = r.randrange(5); i = r.randrange(len(b) + 1)
        if k == 0 and b: b[i % len(b)] = r.randrange(256)
        elif k == 1: b[i:i] = bytes(r.randrange(256) for _ in range(r.choice([1, 4, 40])))
        elif k == 2: del b[i:i + r.choice([1, 3, 30])]
        elif k == 3: b[i:i] = r.choice([b'i-1e', b'99999999999:', b'i9223372036854775807e', b'\xff\xff\xff\xff', b'\x7f\xff\xff\xff', b'\0\0\0\0', b'le', b'd'])
        elif b: b = b[:i] + b[:i]
    return bytes(b[:200000])

comp = lambda h, p: socket.inet_aton(h) + struct.pack('>H', p)
bomb = gzip.compress(b'\0' * (200 << 20))

def serve_http():
    s = socket.socket(); s.bind((A, 0)); s.listen(200)
    def one(c, r):
        try:
            c.settimeout(5); q = b''
            while b'\r\n\r\n' not in q:
                d = c.recv(4096)
                if not d: return
                q += d
            ws = b'/seed' in q.split(b'\r\n')[0]
            stats['web seed asked' if ws else 'tracker asked'] += 1
            k = r.randrange(12)
            people = comp(TRAP, port_of['people-from-tracker']) + comp(A, LOWPORT) + b''.join(comp(A, r.randrange(1, 65535)) for _ in range(5))
            good = enc({'interval': 5, 'min interval': 5, 'peers': people, 'external ip': b'\x01\x02\x03\x04'})
            to = f"http://{TRAP}:{port_of['webseed-redirect' if ws else 'tracker-redirect']}/announce".encode()
            H = b'HTTP/1.1 200 OK\r\nConnection: close\r\n'
            if k <= 2: a = H + b'Content-Length: %d\r\n\r\n' % len(good) + good
            elif k <= 4: a = b'HTTP/1.1 302 Found\r\nLocation: ' + to + b'\r\nContent-Length: 0\r\n\r\n'
            elif k == 5: a = b'HTTP/1.1 301 M\r\nLocation: http://127.0.0.1:%d/announce\r\nContent-Length: 0\r\n\r\n' % s.getsockname()[1]
            elif k == 6: a = H + b'Content-Encoding: gzip\r\nContent-Length: %d\r\n\r\n' % len(bomb) + bomb
            elif k == 7:
                c.sendall(H + b'\r\n'); 
                for _ in range(20): c.sendall(b'd'); time.sleep(.2)
                return
            elif k == 8: a = H + b'Content-Length: 99999999999\r\n\r\n' + b'x' * 3000000
            elif k == 9: a = mutate(H + b'Transfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n', r)
            elif k == 10: a = b'HTTP/1.1 206 P\r\nContent-Range: bytes 0-%d/1\r\nContent-Length: 70000\r\n\r\n' % r.choice([0, 2 ** 62, 69999]) + b'y' * 70000
            else: a = mutate(H + b'\r\n' + mutate(good, r), r)
            c.sendall(a)
        except OSError: pass
        finally: c.close()
    def loop():
        while True:
            c, _ = s.accept(); threading.Thread(target=one, args=(c, random.Random(rnd.random())), daemon=True).start()
    threading.Thread(target=loop, daemon=True).start(); return s.getsockname()[1]

def serve_udp():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); s.bind((A, 0)); r = random.Random(seed + 1)
    def loop():
        while True:
            try: d, f = s.recvfrom(4096)
            except OSError: continue
            stats['udp tracker asked'] += 1
            if len(d) < 16: continue
            act, tid = struct.unpack_from('>II', d, 8)
            if act == 0: a = struct.pack('>IIQ', 0, tid, 77)
            else: a = struct.pack('>IIIII', 1, tid, 5, 1, 1) + comp(TRAP, port_of['people-from-tracker']) + comp(A, LOWPORT) + bytes(r.randrange(256) for _ in range(r.choice([0, 3, 600])))
            if r.random() < .5: a = a[:8] + mutate(a[8:], r)
            for _ in range(r.choice([1, 1, 3])): s.sendto(a[:60000], f)
    threading.Thread(target=loop, daemon=True).start(); return s.getsockname()[1]

HP, UP = serve_http(), serve_udp()
torrents = {}  # info hash -> info bytes, data
def add(fn, info, **top):
    ib = enc(info); ih = hashlib.sha1(ib).digest(); torrents[ih] = (ib, DATA[fn])
    open(os.path.join(inn, fn + '.torrent'), 'wb').write(enc({**top, 'info': ns['Raw'](ib)})); return ih
DATA = {}
def info_for(name, files):
    data = b''.join(bytes([65 + i % 26]) * l for i, (_, l) in enumerate(files))
    return data, {'name': name, 'piece length': 16384, 'private': 0, 'pieces': b''.join(hashlib.sha1(data[i:i + 16384]).digest() for i in range(0, len(data), 16384)), 'files': [{'length': l, 'path': p} for p, l in files]}

# 1. traps and a hostile tracker
for i in range(12):
    fn = f'trick-{i:02}'; DATA[fn], info = info_for(fn, [([fn + '.bin'], 300000)])
    P = port_of
    add(fn, info, **{'announce-list': [[f'http://{A}:{HP}/announce'], [f'udp://{A}:{UP}/announce'], [f"http://{TRAP}:{P['tracker-http-address']}/announce"], [f"http://a.trap.test:{P['tracker-http-name']}/announce"],
        [f"udp://{TRAP}:{P['tracker-udp-address']}/announce"], [f"udp://b.trap.test:{P['tracker-udp-name']}/announce"], ['http://\\\\x/', 'file:///C:/Windows/win.ini', 'http://[::ffff:127.0.0.2]:%d/announce' % P['tracker-http-address']]],
        'url-list': [f'http://{A}:{HP}/seed/', f"http://{TRAP}:{P['webseed-address']}/seed/", f"http://c.trap.test:{P['webseed-name']}/seed/"],
        'nodes': [['d.trap.test', P['dht-name']], [TRAP, P['dht-address']]]})
# 2. names that try to escape, with real content that can be downloaded
for i, n in enumerate(NASTY):
    fn = f'name-{i:03}'
    files = [([n], 1), (['d', n], 1), (['..', n, 'x'], 1), ([n, '..', '..', '..', '..', 'esc'], 1), (['ok', f'{i}.txt'], 1), (['..', '..', '..', '..', f'esc{i}'], 1), ([n, n, n], 0)]
    DATA[fn], info = info_for(n, files); add(fn, info)
# 3. the same through magnet links: what's in them comes from a stranger
magnets = set()
for i, n in enumerate(NASTY):
    fn = f'magnet-{i:03}'; DATA[fn], info = info_for(n, [([n], 1), (['..', '..', n, f'm{i}'], 1), (['ok', f'm{i}.txt'], 1)])
    ib = enc(info); ih = hashlib.sha1(ib).digest(); torrents[ih] = (ib, DATA[fn]); magnets.add(ih); P = port_of
    open(os.path.join(inn, fn + '.magnet'), 'w').write(f"magnet:?xt=urn:btih:{ih.hex()}&dn=..%2F..%2Fx{i}&tr=http%3A%2F%2F{TRAP}%3A{P['magnet-tracker']}%2Fannounce&ws=http%3A%2F%2F{TRAP}%3A{P['magnet-webseed']}%2Fs%2F&x.pe={TRAP}:{P['magnet-person']}")
for i, b in enumerate([b'magnet:?xt=urn:btih:zz', b'magnet:', b'http://example.com', b'magnet:?xt=urn:btih:' + b'a' * 70000]): open(os.path.join(inn, f'bad-{i}.magnet'), 'wb').write(b)

s = socket.socket(); s.bind((A, 0)); port = s.getsockname()[1]; s.close()
settings = f"""listen_interfaces={A}:{port}
outgoing_interfaces={A}
enable_upnp=false
enable_natpmp=false
enable_lsd=false
enable_dht=true
dht_bootstrap_nodes=
anonymous_mode=true
user_agent=
handshake_client_version=
ssrf_mitigation=true
no_connect_privileged_ports=true
allow_idna=false
validate_https_trackers=true
in_enc_policy=1
out_enc_policy=1
allowed_enc_level=3
prefer_rc4=true
announce_to_all_tiers=true
announce_to_all_trackers=true
allow_multiple_connections_per_ip=true
active_downloads=1000
active_seeds=1000
connections_limit=4000
share_ratio_limit=100000
seed_time_limit=864000
active_limit=1000
active_tracker_limit=1000
active_dht_limit=1000
dht_restrict_routing_ips=false
dht_ignore_dark_internet=false
min_announce_interval=2
tracker_backoff=1
max_concurrent_http_announces=200
dont_count_slow_torrents=true
alert_mask={0x1 | 0x2 | 0x8 | 0x10 | 0x20 | 0x40 | 0x100 | 0x400}
"""
sfile = os.path.join(work, 'settings.txt'); open(sfile, 'w', newline='\n').write(settings)
env = dict(os.environ, ASAN_OPTIONS='abort_on_error=0:exitcode=99')
t0 = time.time()
logf = open(os.path.join(work, 'live.log'), 'wb')
proc = subprocess.Popen([exe, 'in', os.path.join('deep', 'er', 'dl'), str(port), str(secs), filt, 'settings.txt'], stdout=logf, stderr=subprocess.STDOUT, env=env, cwd=work)
time.sleep(4)

def rx(c, n):
    b = b''
    while len(b) < n:
        d = c.recv(n - len(b))
        if not d: raise OSError('closed')
        b += d
    return b
def hello(c, ih, res=b'\0\0\0\0\0\x10\0\1'):
    c.sendall(b'\x13BitTorrent protocol' + res + ih + b'-XX0001-' + os.urandom(12))
    rx(c, 68)
msg = lambda t, b=b'': struct.pack('>IB', len(b) + 1, t) + b

def good_peer(ih):
    """Shares honestly, so nasty names really reach the disk."""
    ib, data = torrents[ih]; c = socket.create_connection((A, port), 5); c.settimeout(8)
    try:
        hello(c, ih); np = -(-len(data) // 16384)
        c.sendall(msg(20, b'\0' + enc({'m': {'ut_metadata': 1, 'ut_pex': 2}, 'metadata_size': len(ib)})))
        c.sendall(msg(5, bytes([int(('1' * np + '0' * 8)[i * 8:i * 8 + 8].ljust(8, '0'), 2) for i in range(-(-np // 8))])) + msg(1))
        theirs = 0; end = time.time() + 12
        while time.time() < end and not stop:
            l = struct.unpack('>I', rx(c, 4))[0]
            if not l: continue
            m = rx(c, l)
            if m[0] == 20 and m[1] == 0:
                g = re.search(rb'11:ut_metadatai(\d+)e', m); theirs = int(g[1]) if g else 0
            elif m[0] == 20 and m[1] == 1 and b'msg_typei0e' in m and theirs:
                k = int(re.search(rb'piecei(\d+)e', m)[1]); c.sendall(msg(20, bytes([theirs]) + enc({'msg_type': 1, 'piece': k, 'total_size': len(ib)}) + ib[k * 16384:(k + 1) * 16384])); stats['metadata served'] += 1
            elif m[0] == 6:
                i, o, n = struct.unpack('>III', m[1:13]); c.sendall(msg(7, struct.pack('>II', i, o) + data[i * 16384 + o:i * 16384 + o + n])); stats['pieces served'] += 1
    except (OSError, struct.error): pass
    finally: c.close()

def bad_peer(r):
    while not stop:
        ih = r.choice(list(torrents)); ib, data = torrents[ih]
        try:
            c = socket.create_connection((A, port), 3); c.settimeout(.3)
            if r.random() < .1: c.sendall(mutate(b'\x13BitTorrent protocol' + b'\0' * 8 + ih + b'x' * 20, r)); c.recv(100); c.close(); stats['broken greetings'] += 1; continue
            hello(c, ih, r.choice([b'\0\0\0\0\0\x10\0\5', b'\0\0\0\0\0\x10\0\x14', os.urandom(8)])); stats['hostile strangers'] += 1
            pex = enc({'added': comp(TRAP, port_of['people-from-people']) + comp(A, LOWPORT), 'added.f': b'\2\2', 'dropped': b'abc', 'added6': b'\0' * 17})
            for _ in range(r.randrange(1, 60)):
                big = lambda: r.choice([0, 1, 5, 2 ** 31 - 1, 2 ** 31, 2 ** 32 - 1, 16384, 16385, r.getrandbits(32)])
                k = r.randrange(12)
                if k == 0: m = msg(20, b'\0' + mutate(enc({'m': {'ut_metadata': r.choice([1, 0, 255, -1, 300]), 'ut_pex': 2, 'ut_holepunch': 4, 'upload_only': 3}, 'metadata_size': r.choice([len(ib), -1, 2 ** 31, 2 ** 62, 0]), 'reqq': big(), 'yourip': b'\1' * r.choice([4, 16, 3]), 'p': big(), 'v': 'x' * r.choice([5, 9000])}), r))
                elif k == 1: m = msg(20, bytes([r.randrange(6)]) + mutate(enc({'msg_type': r.choice([0, 1, 2, 9]), 'piece': big(), 'total_size': big()}) + ib, r))
                elif k == 2: m = msg(20, bytes([r.randrange(1, 6)]) + (pex if r.random() < .7 else mutate(pex, r)))
                elif k == 3: m = msg(r.choice([6, 8, 16]), struct.pack('>III', big(), big(), big()))
                elif k == 4: m = msg(7, struct.pack('>II', big(), big()) + os.urandom(r.choice([0, 1, 16384, 16385, 40000])))
                elif k == 5: m = msg(r.choice([4, 13, 17]), struct.pack('>I', big()))
                elif k == 6: m = msg(5, os.urandom(r.choice([0, 1, 2, 5000])))
                elif k == 7: m = msg(r.choice([21, 22, 23]), os.urandom(32) + struct.pack('>IIII', big(), big(), big(), big()) + os.urandom(r.choice([0, 32, 320])))
                elif k == 8: m = msg(r.choice([0, 1, 2, 3, 14, 15, 9]), os.urandom(r.choice([0, 0, 2])))
                elif k == 9: m = struct.pack('>I', big()) + os.urandom(r.randrange(2000))
                elif k == 10: m = msg(r.randrange(256), os.urandom(r.randrange(300)))
                else: m = mutate(msg(7, struct.pack('>II', 0, 0) + data[:16384]), r)
                c.sendall(m); stats['hostile messages'] += 1
                try: c.recv(65536)
                except socket.timeout: pass
            c.close()
        except (OSError, ValueError): stats['thrown out'] += 1

def bad_dht(r):
    u = socket.socket(socket.AF_INET, socket.SOCK_DGRAM); u.bind((A, 0)); u.settimeout(.002)
    tid = b'aa'
    while not stop:
        ids = os.urandom(20); nodes = b''.join(os.urandom(20) + comp(r.choice([TRAP, A]), r.choice([port_of['dht-address'], 1000, r.randrange(65536)])) for _ in range(8))
        q = r.choice([{'y': 'q', 't': 'aa', 'q': 'ping', 'a': {'id': ids}}, {'y': 'q', 't': 'bb', 'q': 'find_node', 'a': {'id': ids, 'target': os.urandom(20)}}, {'y': 'q', 't': 'c', 'q': 'get_peers', 'a': {'id': ids, 'info_hash': r.choice(list(torrents)), 'scrape': 1}},
            {'y': 'q', 't': 'd', 'q': 'announce_peer', 'a': {'id': ids, 'info_hash': r.choice(list(torrents)), 'port': r.choice([1000, -1, 99999]), 'token': 'abcd', 'name': '..\\x'}}, {'y': 'q', 't': 'e', 'q': 'put', 'a': {'id': ids, 'v': 'x' * 1100, 'k': b'k' * 32, 'sig': b's' * 64, 'seq': 2 ** 62, 'salt': 'y' * 70}},
            {'y': 'r', 't': tid, 'r': {'id': ids, 'nodes': nodes, 'values': [comp(TRAP, port_of['people-from-people']), b'abc'], 'token': 'x' * 900}}, {'y': 'e', 't': tid, 'e': [201, 'x' * 500]}, {'y': 'q', 'q': 'sample_infohashes', 't': 'f', 'a': {'id': ids, 'target': ids}}])
        try:
            u.sendto(mutate(enc(q), r)[:1400], (A, port)); stats['hostile DHT packets'] += 1
            d, _ = u.recvfrom(2000); stats['DHT answers'] += 1; g = re.search(rb'1:t(\d):', d); tid = d[g.end():g.end() + int(g[1])] if g else tid
        except (OSError, ValueError): pass

th = []
def keep_good():
    todo = list(torrents)
    for ih in todo * 3:
        if stop: return
        while threading.active_count() > 250: time.sleep(.1)
        t = threading.Thread(target=good_peer_safe, args=(ih,), daemon=True); t.start(); time.sleep(.05)
def good_peer_safe(ih):
    try: good_peer(ih)
    except OSError: pass
keep = threading.Thread(target=keep_good, daemon=True); keep.start()
keep.join(min(45, secs / 3))  # honest people first, so the names reach the disk
for i in range(12): threading.Thread(target=bad_peer, args=(random.Random(seed * 100 + i),), daemon=True).start()
for i in range(2): threading.Thread(target=bad_dht, args=(random.Random(seed * 1000 + i),), daemon=True).start()
try: code = proc.wait(secs + 90)
except subprocess.TimeoutExpired: proc.kill(); code = 'HUNG'
stop = True; logf.close()
log = open(os.path.join(work, 'live.log'), encoding='utf-8', errors='replace').read()
outside = []
for d, ds, fs in os.walk('\\\\?\\' + os.path.abspath(work)):
    rel = os.path.relpath(d, '\\\\?\\' + os.path.abspath(work))
    if rel.startswith(os.path.join('deep', 'er', 'dl')): continue
    for f in fs:
        if rel not in ('in',) and f not in ('live.log', 'settings.txt'): outside.append(os.path.join(rel, f))
inside = sum(len(fs) for _, _, fs in os.walk('\\\\?\\' + os.path.abspath(save)))
streams = subprocess.run(['cmd', '/c', 'dir', '/s', '/r', save], capture_output=True, text=True, errors='replace').stdout.count(':$DATA')
print(f'ran {time.time() - t0:.0f} s, filter {"on" if filt == "1" else "OFF"}, exit {code}, clean end: {"CLEAN-END" in log}, memory errors: {log.count("ERROR: AddressSanitizer")}')
print('\n'.join(l for l in log.splitlines() if l.startswith(('torrents:', 'events:', 'names:', 'listen'))))
print('attacks:', dict(stats))
print(f'files inside the download folder: {inside}; outside it: {len(outside)} {outside[:10]}; hidden streams: {streams}')
print('TRAPS HIT:', {c: hits[c] for c in port_of if hits[c]} or 'none', '| not hit:', [c for c in port_of if not hits[c]])
