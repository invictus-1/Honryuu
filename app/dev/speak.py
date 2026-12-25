"""The words for a page that's only looked at in a browser: ?lang=de in its address, or ?lang=long for a made-up language
that is 40 % longer than English. The app does the same in app/src/words.rs."""
import json
import pathlib
import re
import urllib.parse

LANG = pathlib.Path(__file__).parent.parent / 'lang'
NAMES = json.loads(pathlib.Path(__file__).with_name('names.json').read_text('utf-8'))


def nice(mock):
    """mock.js for pictures that are shown: every name in the list made up, and no company's."""
    mock, n = re.subn(r'const names = \[.*\];', lambda _: f'const names = {json.dumps(NAMES, ensure_ascii=False)};', mock.decode())
    assert n == 1
    return mock.replace('ProtonVPN', 'My VPN').replace('Big Buck Bunny 2008 1080p', NAMES[0]).encode()


def longer(text):
    """"Settings" becomes "Settingseti": every word stays a word, the places stay places."""
    bare = text.split('||')[0]
    return re.sub(r'\{\w+\}|[A-Za-z]+', lambda m: m[0] if m[0][0] == '{' else m[0] + (m[0].lower() * 2)[1:1 + round(len(m[0]) * .4)], bare)


def words(headers, words, said):
    """words-now.js for the page that asks for it."""
    lang = urllib.parse.parse_qs(urllib.parse.urlsplit(headers.get('Referer', '')).query).get('lang', [''])[0]
    if lang != 'long' and not (re.fullmatch('[a-z]{2}', lang) and (LANG / f'{lang}.json').is_file()):
        return b'window.WORDS = {};\n'
    made = json.loads((LANG / f'{"de" if lang == "long" else lang}.json').read_text('utf-8'))
    if lang == 'long':
        made = {part: {k: [longer(k)] * 2 if isinstance(v, list) else longer(k) for k, v in texts.items()} for part, texts in made.items()}
    return ('window.WORDS = ' + json.dumps({'lang': 'de' if lang == 'long' else lang, 'choice': '', 'words': made[words], 'said': made[said]}, ensure_ascii=False) + ';\n').encode()
