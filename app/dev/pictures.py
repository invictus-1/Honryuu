"""Takes a picture of every water with made-up torrents. Needs dev/serve.py running and Edge.
python app/dev/pictures.py <folder>   one picture each, and all.png with all of them"""
import pathlib
import subprocess
import sys

from PIL import Image

EDGE = r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
WATERS = ['keiryu', 'koyo', 'hana', 'yuki', 'nami', 'hotaru', 'unga', 'yogan']

out = pathlib.Path(sys.argv[1]).resolve()
out.mkdir(parents=True, exist_ok=True)
for w in WATERS:
    subprocess.run([EDGE, '--headless=new', f'--user-data-dir={out / "profile"}', '--no-first-run', '--window-size=1240,800', '--force-device-scale-factor=1.5', '--virtual-time-budget=6000',
                    f'--screenshot={out / w}.png', f'http://localhost:4183/ui/index.html?light=up&water={w}'], capture_output=True, timeout=60, check=True)

W, H, GAP = 1180, 761, 24
every = Image.new('RGB', (2 * W + 3 * GAP, 4 * H + 5 * GAP), (20, 24, 28))
for i, w in enumerate(WATERS):
    every.paste(Image.open(out / f'{w}.png').convert('RGB').resize((W, H), Image.LANCZOS), (GAP + i % 2 * (W + GAP), GAP + i // 2 * (H + GAP)))
every.save(out / 'all.png')
