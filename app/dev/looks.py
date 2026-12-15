"""Pictures of one window or message in every water. Needs dev/serve.py running and Edge.
python app/dev/looks.py <folder> <query> [width height]
e.g. "show=limits", "choose=2", "show=toasts" with 700 600 for a narrow window."""
import pathlib
import subprocess
import sys

from PIL import Image

EDGE = r'C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe'
WATERS = ['keiryu', 'koyo', 'hana', 'yuki', 'nami', 'hotaru', 'unga', 'yogan']

out = pathlib.Path(sys.argv[1]).resolve()
query = sys.argv[2]
w, h = (int(sys.argv[3]), int(sys.argv[4])) if len(sys.argv) > 4 else (1240, 800)
out.mkdir(parents=True, exist_ok=True)
for water in WATERS:
    # --inprivate and a profile of its own: it never tries to sign in with the Windows account.
    # Reduced motion: the picture shows windows finished, not halfway in.
    subprocess.run([EDGE, '--headless=new', '--inprivate', f'--user-data-dir={out / "profile"}', '--no-first-run', '--force-prefers-reduced-motion', f'--window-size={w},{h}', '--force-device-scale-factor=1',
                    '--virtual-time-budget=8000', f'--screenshot={out / water}.png', f'http://localhost:4183/ui/index.html?light=up&water={water}&{query}'], capture_output=True, timeout=90, check=True)

GAP = 16
every = Image.new('RGB', (4 * w + 5 * GAP, 2 * h + 3 * GAP), (20, 24, 28))
for i, water in enumerate(WATERS):
    every.paste(Image.open(out / f'{water}.png').convert('RGB'), (GAP + i % 4 * (w + GAP), GAP + i // 4 * (h + GAP)))
every.save(out / 'all.png')
