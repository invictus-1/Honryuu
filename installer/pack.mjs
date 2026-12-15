// Makes the one-file setup: the setup program with Honryuu's files on its end. See src/payload.rs.
//   node installer/pack.mjs <where to put it> [<folder with the programs> --testing]
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { constants, zstdCompressSync } from 'node:zlib';

const root = new URL('..', import.meta.url);
const read = (p) => readFileSync(new URL(p, root));
const [out, from] = process.argv.slice(2), testing = process.argv.includes('--testing');
const program = (name, where) => (from && testing ? readFileSync(`${from}/${name}`) : read(`${where}/${name}`));
const files = [
  ['Honryuu.exe', program('honryuu.exe', 'app/target/release')],
  ['honryuu-engine.exe', program('honryuu-engine.exe', 'target/release')],
  ['licenses/Honryuu.txt', read('LICENSE')],
  ['licenses/Others.txt', read('licenses/others.txt')],
];
const setup = program('honryuu-setup.exe', 'app/target/release');
// What the tests use has a debug port and takes a made-up place. It must never get out.
for (const [name, data] of [...files, ['the setup', setup]])
  if (/remote-debugging-port|HONRYUU_PROFILE|HONRYUU_QBT|HONRYUU_TEST_INSTALL/.test(data.toString('latin1')) !== testing && /exe|setup/.test(name) && (!testing || name !== 'honryuu-engine.exe')) throw new Error(`${name} is ${testing ? 'not ' : ''}a test build`);
// Built without scripts/cargo.ps1 they'd tell everybody the Windows name of whoever built them, or lack the protections.
const CFG = 0x4000, NX = 0x100, ASLR = 0x60;
const told = (data) => ['latin1', 'utf16le'].some((code) => [data, data.subarray(1)].some((d) => {
  const text = d.toString(code).toLowerCase(), home = code === 'latin1' ? Buffer.from(homedir()).toString('latin1') : homedir();
  return /[a-z]:[\\/]+users[\\/]/.test(text) || [home, home.replaceAll('\\', '/')].some((h) => text.includes(h.toLowerCase()));
}));
for (const [name, data] of testing ? [] : [...files.filter(([n]) => n.endsWith('.exe')), ['the setup', setup]]) {
  if (told(data)) throw new Error(`${name} contains a folder of this PC. Build it with scripts/cargo.ps1 and, for the C++ part, scripts/build-openssl.cmd and build-engine.cmd.`);
  const all = CFG | NX | ASLR;
  if ((data.readUInt16LE(data.readUInt32LE(0x3c) + 94) & all) !== all) throw new Error(`${name} was built without the flags in .cargo/config.toml`);
}
const packed = zstdCompressSync(Buffer.concat(files.map((f) => f[1])), { params: { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_checksumFlag]: 1 } });
let list = JSON.stringify(files.map(([name, data]) => ({ name, size: data.length, sha256: createHash('sha256').update(data).digest('hex') })));
// A whole number of 8 bytes, so a code signature needs no padding before it (the setup copes with some anyway).
list = Buffer.from(list.padEnd(list.length + ((8 - ((setup.length + packed.length + list.length + 20) % 8)) % 8)));
const tail = Buffer.alloc(12);
tail.writeBigUInt64LE(BigInt(setup.length), 0);
tail.writeUInt32LE(list.length, 8);
const whole = Buffer.concat([setup, packed, list, tail, Buffer.from('HONRYUP1')]);
writeFileSync(out, whole);
console.log(`${out}: ${(whole.length / 1048576).toFixed(1)} MB${testing ? ' (test build)' : ''}, SHA-256 ${createHash('sha256').update(whole).digest('hex')}`);
