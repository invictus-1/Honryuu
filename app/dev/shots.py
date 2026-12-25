"""Makes the screenshots in the README, all with made-up torrents. Needs Edge, nothing else.
python app/dev/shots.py [name ...]   into docs/, all of them or only these"""
import http.server
import pathlib
import subprocess
import sys
import tempfile
import threading
import urllib.parse

from PIL import Image

import speak

EDGE = r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
APP = pathlib.Path(__file__).parent.parent
DOCS = APP.parent / 'docs'
TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html; charset=utf-8', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png'}
WATERS = ['keiryu', 'koyo', 'hana', 'yuki', 'nami', 'hotaru', 'unga', 'yogan']

# name: the page's address, and what to click once it stands
SHOTS = {
    'window': ('water=koyo&light=up&n=12', []),
    'add': ('water=keiryu&light=up&n=12', ['#b-add']),
    'statistics': ('water=nami&light=up&n=12&before', ['#menu [data-k="go stats"]']),
    'no-vpn': ('water=hana&light=no-vpn&n=12', []),
}

# The made-up list has some nasty names for testing, and other companies' names. Not for pictures.
BETTER = [
    (b'Some Series, Season 1', b'Field recordings, summer'),
    (b'Season 1\\\\Episode ${i + 1}.mkv', b'Day 1\\\\River ${i + 1}.flac'),
    (b'Extras\\\\Trailer.mp4.exe', b'Extras\\\\Cover.jpg.exe'),
]
CLICK = b"""
addEventListener("load", () => { const todo = new URLSearchParams(location.search).getAll("click");
  if (todo.length) document.head.append(Object.assign(document.createElement("style"), { textContent: "*, ::before, ::after { animation-duration: 0s !important; transition-duration: 0s !important; }" }));
  todo.forEach((s, i) => setTimeout(() => { const b = document.querySelector(s); if (b) b.click(); else document.title = "nothing to click: " + s; }, 1000 + i * 700)); });
"""


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        file = APP / path[1:]
        if '..' in path or file.suffix not in TYPES or not file.is_file() and path != '/ui/words-now.js':
            return self.send_error(404)
        body = file.read_bytes() if file.is_file() else b''
        if path == '/ui/index.html':
            body = body.replace(b'<script src="waters.js">', b'<script src="../dev/mock.js"></script><script src="waters.js">')
        if path == '/ui/words-now.js':
            body = b'window.WORDS = {};'
        if path == '/dev/mock.js':
            body = speak.nice(body)
            for old, new in BETTER:
                assert old in body, old
                body = body.replace(old, new)
            body += CLICK
        self.send_response(200)
        self.send_header('Content-Type', TYPES[file.suffix])
        self.send_header('Content-Length', str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Page)
threading.Thread(target=server.serve_forever, daemon=True).start()
wanted = sys.argv[1:] or [*SHOTS, 'waters']
DOCS.mkdir(exist_ok=True)

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    tmp = pathlib.Path(tmp)

    def shoot(ask, clicks, file, size='1200,760'):
        more = ''.join('&click=' + urllib.parse.quote(c) for c in clicks)
        subprocess.run([EDGE, '--headless=new', f'--user-data-dir={tmp / "profile"}', '--no-first-run', f'--window-size={size}', '--force-device-scale-factor=1.5', '--virtual-time-budget=9000', '--use-angle=swiftshader', '--enable-unsafe-swiftshader',
                        f'--screenshot={file}', f'http://127.0.0.1:{server.server_port}/ui/index.html?calm&{ask}{more}'], capture_output=True, timeout=90, check=True)
        return Image.open(file).convert('RGB')

    for name, (ask, clicks) in SHOTS.items():
        if name in wanted:
            shoot(ask, clicks, tmp / f'{name}.png').save(DOCS / f'{name}.jpg', quality=90, optimize=True)
    if 'waters' in wanted:
        w, h, gap = 780, 494, 16
        every = Image.new('RGB', (2 * w + gap, 4 * h + 3 * gap), (13, 17, 23))
        for i, water in enumerate(WATERS):
            every.paste(shoot(f'water={water}&light=up&n=7', [], tmp / f'{water}.png').resize((w, h), Image.LANCZOS), (i % 2 * (w + gap), i // 2 * (h + gap)))
        every.save(DOCS / 'waters.jpg', quality=88, optimize=True)
