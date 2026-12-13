"""Makes up a qBittorrent for testing the move: its two files per torrent, the
downloaded files in several states, broken and malicious entries, and somebody
who has the rest. Only random data, never anything of a real qBittorrent.
make-old.py <new folder> [a folder with other things in it, for a few more files:
"Downloads" of a made-up user folder. Never the real one: the test gives the box
rights on what is chosen.]"""
import hashlib, os, pathlib, sys
out = pathlib.Path(sys.argv[1]).resolve()
out.mkdir(parents=True)
back = out / 'qBittorrent' / 'BT_backup'
peer = out / 'peer'
for d in (back, peer / 'seed', peer / 'seed-data', peer / 'fetch'): d.mkdir(parents=True)
P = 1 << 18


def b(x):
    if isinstance(x, (bool, int)): return b'i%de' % int(x)
    if isinstance(x, (str, pathlib.Path)): x = str(x).encode()
    if isinstance(x, bytes): return b'%d:%s' % (len(x), x)
    if isinstance(x, list): return b'l' + b''.join(map(b, x)) + b'e'
    return b'd' + b''.join(b(k) + b(x[k]) for k in sorted(x)) + b'e'


queue = []
made = []


def old(name, files, have=lambda i: True, folder='Films', disk=None, prio=None, shared=False, torrent=True, trackers=None, private=False, write=True, raw=None, extra=None, **more):
    """files: {path: pieces}, whole pieces each. have(piece): is it here already.
    disk: what the files are called on the disk, if not like in the torrent."""
    one = list(files) == [name]
    data = {f: os.urandom(n * P - 1000 * (i == len(files) - 1)) for i, (f, n) in enumerate(files.items())}
    whole = b''.join(data.values())
    info = {'name': name, 'piece length': P, 'pieces': b''.join(hashlib.sha1(whole[i:i + P]).digest() for i in range(0, len(whole), P))}
    if one: info['length'] = len(whole)
    else: info['files'] = [{'length': len(d), 'path': f.split('/')} for f, d in data.items()]
    if private: info['private'] = 1
    info.update(extra or {})
    ih = hashlib.sha1(b(info))
    home = folder if isinstance(folder, str) and (':' in folder or folder.startswith('\\')) else str(out / folder)
    if write:
        at = 0
        for i, (f, d) in enumerate(data.items()):
            p = pathlib.Path(home) / ((disk or {}).get(f) or (f if one else f'{name}/{f}'))
            mine = [k for k in range(at, at + files[f]) if have(k)]
            if mine:
                p.parent.mkdir(parents=True, exist_ok=True)
                with open(p, 'wb') as w:
                    for k in mine:
                        w.seek((k - at) * P)
                        w.write(whole[k * P:(k + 1) * P])
            at += files[f]
    if shared:
        (peer / 'seed' / f'{ih.hexdigest()}.torrent').write_bytes(b({'info': info}))
        for f, d in data.items():
            p = peer / 'seed-data' / (f if one else f'{name}/{f}')
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_bytes(d)
        with open(out / 'sums.txt', 'a', encoding='utf-8') as s:
            for f, d in data.items(): s.write(f'{hashlib.sha256(d).hexdigest()} {name}/{f}\n')
    n = len(info['pieces']) // 20
    r = {
        'file-format': 'libtorrent resume file', 'file-version': 1, 'libtorrent-version': '2.0.11.0', 'info-hash': ih.digest(), 'name': name,
        'save_path': home, 'qBt-savePath': home, 'qBt-category': '', 'qBt-tags': [], 'qBt-name': '', 'qBt-ratioLimit': -2000, 'qBt-seedingTimeLimit': -2, 'qBt-contentLayout': 'Original', 'qBt-firstLastPiecePriority': 0, 'qBt-seedStatus': 1,
        'paused': 0, 'auto_managed': 1, 'sequential_download': 0, 'added_time': 1760000000 + len(queue) * 5000, 'completed_time': 1760003000 + len(queue) if all(map(have, range(n))) else 0,
        'total_uploaded': 120_306_000_000_000 + len(queue) * 1_000_000_007, 'total_downloaded': len(whole), 'seeding_time': 5 * 365 * 86400, 'active_time': 6 * 365 * 86400, 'finished_time': 5 * 365 * 86400 + len(queue) * 86400, 'upload_rate_limit': 5000, 'download_rate_limit': 1, 'max_connections': 2,
        'pieces': bytes(1 if have(i) else 0 for i in range(n)), 'trackers': trackers or [], 'url-list': [], 'httpseeds': [], 'peers': b'\x01\x02\x03\x04\x1a\xe1', 'banned_peers': b'',
    }
    if disk: r['mapped_files'] = [disk.get(f, '') for f in files]
    if prio: r['file_priority'] = prio
    r.update(more)
    (back / f'{ih.hexdigest()}.fastresume').write_bytes(raw(b(r)) if raw else b(r))
    made.append((ih.hexdigest(), r))
    if torrent is not False:
        (back / f'{ih.hexdigest()}.torrent').write_bytes(torrent if isinstance(torrent, bytes) else b({'info': info, 'created by': 'qBittorrent', 'creation date': 1500000000 + len(queue) * 1000}))
    queue.append(ih.hexdigest())


old('Quiet River.mkv', {'Quiet River.mkv': 12}, shared=True, **{'qBt-category': 'Films', 'qBt-tags': ['Sunday', '川'], 'qBt-name': 'My own name for it', 'paused': 0, 'auto_managed': 0}, trackers=[['udp://tracker.invalid:1337/announce'], ['https://second.invalid/announce']])
old('Half Season', {'one.mkv': 30, 'two.mkv': 30, 'extras/three.mkv': 8, 'notes.txt': 1}, lambda i: i < 30 or (i < 60 and i % 2) , folder='Series', shared=True, prio=[4, 4, 0, 7],
    disk={'one.mkv': 'Half Season\\Episode 1.mkv', 'two.mkv': 'Half Season\\two.mkv.!qB', 'extras/three.mkv': 'Half Season\\extras\\three.mkv.!qB', 'notes.txt': 'Half Season\\notes.txt.!qB'}, sequential_download=1)
old('Flat Folder', {'a.flac': 3, 'sub/b.flac': 3}, folder='Music', disk={'a.flac': 'a.flac', 'sub/b.flac': 'sub\\b.flac'}, shared=True)
old('Private Lessons', {'lesson.mp4': 4}, private=True, trackers=[['https://private.invalid/SECRETKEY/announce']])
old('Paused Maple', {'maple.mkv': 20}, lambda i: i < 6, folder='Series', paused=1, auto_managed=0, shared=True, disk={'maple.mkv': 'Paused Maple\\maple.mkv.!qB'})
old('Only A Link', {'x': 2}, torrent=False, write=False, pieces=b'', **{'qBt-name': 'Only A Link'}, trackers=[['udp://tracker.invalid:1337/announce']])
old('Files Gone', {'gone.mkv': 5}, folder='Films', write=False, shared=True)
# A folder that holds other things too, like everybody's \"Downloads\".
if len(sys.argv) > 2:
    mixed = sys.argv[2]
    old('Honryuu test single.bin', {'Honryuu test single.bin': 4}, folder=mixed, shared=True)
    old('Honryuu test half.bin', {'Honryuu test half.bin': 6}, lambda i: i != 2, folder=mixed, shared=True, disk={'Honryuu test half.bin': 'Honryuu test half.bin.!qB'})
    old('Honryuu test set', {'a.bin': 3, 'b/c.bin': 3}, folder=mixed, shared=True)
    old('Honryuu test part', {'a.bin': 3, 'b/c.bin': 3}, lambda i: i != 5, folder=mixed, shared=True)
    # Called like a file of yours, but libtorrent would take the other name.
    (pathlib.Path(mixed) / 'taxes.pdf').write_text('private')
    old('taxes.pdf', {'taxes.pdf': 2}, folder=mixed, write=False, extra={'name.utf-8': 'movie.mkv'})
    old('letter.txt', {'letter.txt': 2}, lambda i: False, folder=mixed, write=False)
    (pathlib.Path(mixed) / 'letter.txt').write_text('private')
# From here on: nothing of it may come over.
bad = dict(write=False)
old('No Drive', {'x': 2}, folder='Q:\\Torrents', **bad)
old('On The Network', {'x': 2}, folder='\\\\192.0.2.1\\share\\torrents', **bad)
old('On The Network Too', {'x': 2}, folder='//192.0.2.1/share/torrents', **bad)
old('Into Documents', {'x': 2}, folder=str(pathlib.Path(sys.argv[2]).parent / 'Documents') if len(sys.argv) > 2 else 'Q:\\Documents', **bad)
old('Into Windows', {'x': 2}, folder='C:\\Windows\\System32', **bad)
old('Whole Drive', {'x': 2}, folder='C:\\', **bad)
old('Climbs Out', {'x': 2, 'y': 2}, disk={'x': '..\\..\\..\\Startup\\run.bat'}, **bad)
old('Climbs Out Slash', {'x': 2, 'y': 2}, disk={'x': '../../run.bat'}, **bad)
old('Somewhere Else', {'x': 2, 'y': 2}, disk={'y': 'C:\\Windows\\Temp\\y'}, **bad)
old('Device Name', {'x': 2, 'y': 2}, disk={'y': 'sub\\NUL.txt'}, **bad)
old('Cut Off', {'x': 2}, raw=lambda r: r[:200], **bad)
old('Torrent Is Junk', {'x': 2}, torrent=b'd4:infod4:name' + b'\xff' * 900, **bad)
old('Torrent Is Text', {'x': 2}, torrent=b'hello', **bad)
old('Deep', {'x': 2}, raw=lambda r: r[:-1] + b'1:z' + b'l' * 200000 + b'e' * 200000 + b'e', **bad)
old('Torrent Is Deep', {'x': 2}, torrent=b'd4:infod1:a' + b'l' * 45 + b'e' * 45 + b'ee', **bad)
old('Line Break', {'x': 2}, folder=str(out / 'Films') + '\nforced=1', **bad)
# The progress of another torrent: must not be believed.
old('Wrong Progress', {'wrong.mkv': 3}, folder='Films', write=False, **{'info-hash': b'\x11' * 20})


def qt(table):
    """A table in an .ini, as Qt writes it."""
    raw = (28).to_bytes(4, 'big') + len(table).to_bytes(4, 'big')
    for k, v in table.items(): raw += (2 * len(k)).to_bytes(4, 'big') + k.encode('utf-16-be') + (4).to_bytes(4, 'big') + v.to_bytes(8, 'big')
    s, number = '', False
    for c in raw:
        was, number = number, True
        if c == 0: s += '\\0'
        elif c < 32 or c > 126 or (was and chr(c) in '0123456789abcdefABCDEF'): s += f'\\x{c:x}'
        else: s, number = s + ('\\' if chr(c) in '"\\' else '') + chr(c), False
    return f'@Variant({s})'


(back.parent / 'qBittorrent-data.ini').write_text('[Stats]\nAllStats=' + qt({'AlltimeDL': 41_234_567_890_123, 'AlltimeUL': 187_654_321_098_765}) + '\n', encoding='utf-8')
(out / 'numbers.tsv').write_text(''.join(f"{i}\t{r['added_time']}\t{r['completed_time']}\t{r['total_downloaded']}\t{r['total_uploaded']}\t{r['finished_time']}\n" for i, r in made))
(back / 'queue').write_text('\n'.join(reversed(queue[:10])))
print(len(queue), 'made up')
