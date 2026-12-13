"""Makes dummy torrents with made-up names and checksums for the window's tests.
make-dummies.py <new folder> <how many>"""
import hashlib, os, pathlib, random, sys
out, n = pathlib.Path(sys.argv[1]), int(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
r = random.Random(5)
def b(x):
    if isinstance(x, int): return b'i%de' % x
    if isinstance(x, str): x = x.encode()
    if isinstance(x, bytes): return b'%d:%s' % (len(x), x)
    if isinstance(x, list): return b'l' + b''.join(map(b, x)) + b'e'
    return b'd' + b''.join(b(k) + b(x[k]) for k in sorted(x)) + b'e'
A = 'quiet river stone lantern maple heron mist bridge cedar moon rain copper harbour willow frost amber'.split()
B = 'songs archive lectures field-recordings pictures maps films letters'.split()
ODD = ['<img src=x onerror=alert(1)>', '川の流れ 第三巻', '"><script>document.title="broken"</script>', 'ünïcödé 🦀', 'a' * 180, "'; DROP TABLE torrents; --", 'x  many   spaces', '%s%n%x', 'مرحبا بالعالم', '&amp;&lt;b&gt;']
for i in range(n):
    name = f'{r.choice(A)} {r.choice(A)} {r.choice(B)} {i}' if i >= len(ODD) else ODD[i] + f' {i}'
    piece = 1 << r.choice([16, 18, 20])
    pieces = r.randint(1, 60)
    size = pieces * piece - r.randint(0, piece - 1)
    info = {'name': name, 'piece length': piece, 'pieces': os.urandom(20 * pieces)}
    if i % 3:
        info['length'] = size
    else:
        k = r.randint(2, 12)
        cut = sorted(r.sample(range(1, size), k - 1)) if size > k else [1]
        info['files'] = [{'length': y - x, 'path': [f'part {j}', f'file {j}.' + r.choice(['mp4', 'txt', 'flac', 'exe', 'mp4.exe'])]} for j, (x, y) in enumerate(zip([0] + cut, cut + [size]))]
    (out / f'{i:05}.torrent').write_bytes(b({'info': info}))
