// Makes the one-file setup: the setup program with Honryuu's files on its end. See src/payload.rs.
//   node installer/pack.mjs <where to put it> [<folder with the programs> --testing]
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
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
const list = Buffer.from(JSON.stringify(files.map(([name, data]) => ({ name, size: data.length, sha256: createHash('sha256').update(data).digest('hex') }))));
const packed = zstdCompressSync(Buffer.concat(files.map((f) => f[1])), { params: { [constants.ZSTD_c_compressionLevel]: 19, [constants.ZSTD_c_checksumFlag]: 1 } });
const tail = Buffer.alloc(12);
tail.writeBigUInt64LE(BigInt(setup.length), 0);
tail.writeUInt32LE(list.length, 8);
const whole = Buffer.concat([setup, packed, list, tail, Buffer.from('HONRYUP1')]);
writeFileSync(out, whole);
console.log(`${out}: ${(whole.length / 1048576).toFixed(1)} MB${testing ? ' (test build)' : ''}, SHA-256 ${createHash('sha256').update(whole).digest('hex')}`);
