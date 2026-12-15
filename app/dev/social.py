"""Makes docs/social.jpg: the picture at the top of the README and for links. Needs Edge.
python app/dev/social.py"""
import http.server
import pathlib
import subprocess
import tempfile
import threading
import urllib.parse

from PIL import Image

EDGE = r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
APP = pathlib.Path(__file__).parent.parent
OUT = APP.parent / 'docs' / 'social.jpg'
TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html; charset=utf-8', '.woff2': 'font/woff2', '.svg': 'image/svg+xml', '.png': 'image/png'}

with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as tmp:
    tmp = pathlib.Path(tmp)

    class Page(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            path = urllib.parse.urlsplit(self.path).path
            file = tmp / 'window.png' if path == '/window.png' else APP / path[1:]
            if '..' in path or file.suffix not in TYPES or not file.is_file():
                return self.send_error(404)
            body = file.read_bytes()
            if path == '/ui/index.html':
                body = body.replace(b'<script src="waters.js">', b'<script src="../dev/mock.js"></script><script src="waters.js">')
            if path == '/dev/mock.js':
                body = body.replace(b'ProtonVPN', b'My VPN')  # no other company's name in the picture
            self.send_response(200)
            self.send_header('Content-Type', TYPES[file.suffix])
            self.send_header('Content-Length', str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Page)
    threading.Thread(target=server.serve_forever, daemon=True).start()

    def shoot(page, size, scale, file):
        subprocess.run([EDGE, '--headless=new', f'--user-data-dir={tmp / "profile"}', '--no-first-run', f'--window-size={size}', f'--force-device-scale-factor={scale}',
                        '--virtual-time-budget=6000', '--use-angle=swiftshader', '--enable-unsafe-swiftshader', f'--screenshot={file}', f'http://127.0.0.1:{server.server_port}{page}'], capture_output=True, timeout=90, check=True)

    shoot('/ui/index.html?water=keiryu&calm&n=7&light=up', '1080,720', 2, tmp / 'window.png')
    shoot('/dev/social.html', '1280,640', 2, tmp / 'social.png')
    OUT.parent.mkdir(exist_ok=True)
    Image.open(tmp / 'social.png').convert('RGB').resize((1280, 640), Image.LANCZOS).save(OUT, quality=92, optimize=True)
    print(OUT, OUT.stat().st_size)
