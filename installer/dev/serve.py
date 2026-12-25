"""Serves the setup's page without installing anything, for design work: http://localhost:4184/
?remove shows the uninstaller, ?fail lets the work go wrong, ?old an update, ?slow takes its time. /ideas/ are the previews.
?lang=de in another language, ?lang=long in one with longer words."""
import http.server
import json
import pathlib
import re
import sys
import urllib.parse

ROOT = pathlib.Path(__file__).parent.parent
sys.path.insert(0, str(ROOT.parent / 'app' / 'dev'))
import speak
LOOK = [ROOT / 'ui', ROOT.parent / 'app' / 'ui']
IDEAS = ROOT.parent / 'notes' / 'installer-ideas'
TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html; charset=utf-8', '.woff2': 'font/woff2', '.png': 'image/png', '.webp': 'image/webp'}
CSP = json.loads((ROOT / 'tauri.conf.json').read_text('utf-8'))['app']['security']['csp']


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = urllib.parse.unquote(urllib.parse.urlsplit(self.path).path)
        name = 'index.html' if path == '/' else path[1:]
        csp = CSP
        if name.startswith('ideas/'):
            files, csp = [IDEAS / (name[6:] or 'Honryuu installer ideas.html')], None
        elif name.startswith('fonts/'):
            files = [ROOT / name, LOOK[1] / name]
        else:
            files = [ROOT / 'dev' / name] if name == 'mock.js' else [d / name for d in LOOK]
        file = next((f for f in files if f.is_file()), None)
        if not re.fullmatch(r'[\w /.-]*', name) or '..' in name or not file:
            return self.send_error(404)
        body = file.read_bytes()
        if name == 'index.html':
            body = body.replace(b'<script src="waters.js">', b'<script src="mock.js"></script><script src="waters.js">')
        if name == 'words-now.js':
            body = speak.words(self.headers, 'setup', 'setup')
        self.send_response(200)
        self.send_header('Content-Type', TYPES.get(file.suffix, 'application/octet-stream'))
        self.send_header('Content-Length', str(len(body)))
        if csp:
            self.send_header('Content-Security-Policy', csp)
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


# With the usual five in line, a page loses some of its files as soon as two browsers ask.
http.server.ThreadingHTTPServer.request_queue_size = 100
http.server.ThreadingHTTPServer(('127.0.0.1', 4184), Page).serve_forever()
