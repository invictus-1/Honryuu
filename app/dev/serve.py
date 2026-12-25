"""Serves the window's page with made-up torrents, for design work: http://localhost:4183/ui/index.html
?lang=de in another language, ?lang=long in one with longer words, ?nice with names
that are all made up."""
import http.server
import json
import pathlib
import re
import urllib.parse

import speak

ROOT = pathlib.Path(__file__).parent.parent
TYPES = {'.js': 'text/javascript', '.css': 'text/css', '.html': 'text/html; charset=utf-8', '.woff2': 'font/woff2'}
CSP = json.loads((ROOT / 'tauri.conf.json').read_text('utf-8'))['app']['security']['csp']


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = urllib.parse.urlsplit(self.path).path
        file = ROOT / path[1:]
        if not re.fullmatch(r'/(ui|dev)/[\w/.-]+', path) or '..' in path or not file.is_file():
            return self.send_error(404)
        body = file.read_bytes()
        if path == '/ui/index.html':
            body = body.replace(b'<script src="waters.js">', b'<script src="../dev/mock.js"></script><script src="waters.js">')
        if path == '/ui/words-now.js':
            body = speak.words(self.headers, 'words', 'said')
        if path == '/dev/mock.js' and re.search('[?&]nice', self.headers.get('Referer', '')):
            body = speak.nice(body)
        self.send_response(200)
        self.send_header('Content-Type', TYPES.get(file.suffix, 'application/octet-stream'))
        self.send_header('Content-Length', str(len(body)))
        self.send_header('Content-Security-Policy', CSP)
        self.send_header('Cache-Control', 'no-store')
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


# With the usual five in line, a page loses some of its files as soon as two browsers ask.
http.server.ThreadingHTTPServer.request_queue_size = 100
http.server.ThreadingHTTPServer(('127.0.0.1', 4183), Page).serve_forever()
