"""Step 2, the leak test: searches one recording (see record.ps1) for anything
of the engine that left outside the VPN. Only reads files. Prints no addresses.

  python leakcheck.py <leak folder> <recording number> <engine pids,comma>
                      [--helper <pids>] [--names <word,word>]

Three independent looks:
  A  Windows' own notes: did an engine process send or receive anything with a
     local address that isn't the VPN's (or this PC talking to itself)?
  B  Names: did an engine process ask Windows to look up a name, or did anybody
     ask Windows for one of the trap names?
  C  The cable: every packet on the real network adapters. Flagged if it carries
     the VPN's inner address, a trap name, a torrent or DHT greeting, or goes
     to / comes from somebody the engine talks to - unless Windows' notes say
     that exact connection belongs to another program.

Set aside, never silently: greetings sent by the test helper, which plays the
stranger and uses the cable on purpose. They are counted and printed.
"""
import argparse, collections, csv, datetime, ipaddress, os, re, struct, sys

csv.field_size_limit(1 << 26)
VPN = {ipaddress.ip_address('10.2.0.2')}
GREETINGS = (b'BitTorrent protocol', b'd1:ad2:id20:', b'd1:rd2:id20:', b'd2:ip', b'info_hash=')


def when(filetime):
    t = datetime.datetime(1601, 1, 1, tzinfo=datetime.timezone.utc) + datetime.timedelta(microseconds=int(filetime) // 10)
    return t.astimezone().strftime('%H:%M:%S')


def ip(s):
    try:
        a = ipaddress.ip_address(s.strip().strip('"').strip('[]').split('%')[0])
        return getattr(a, 'ipv4_mapped', None) or a
    except ValueError:
        return None


def events(path):
    with open(path, encoding='utf-8', errors='replace', newline='') as f:
        for row in csv.reader(f, skipinitialspace=True):
            if len(row) < 20:
                continue
            if row[0].startswith('Microsoft-Windows-Kernel-Network'):
                what, d = row[1].strip(), row[19:]
                try:
                    pid, remote, local, rport, lport = int(d[0]), ip(d[2]), ip(d[3]), int(d[4]), int(d[5])
                except (ValueError, IndexError):
                    remote = local = None
                if remote is None or local is None:
                    yield ('odd', int(row[16]), what)
                    continue
                yield ('net', int(row[16]), pid, 17 if 'UDP' in what else 6, local, lport, remote, rport, what)
            elif row[0].startswith('Microsoft-Windows-DNS'):
                # The asking process, and for notes written by Windows' name
                # service, the process numbers it mentions.
                pids = {int(row[9], 16)} | {int(x) for x in row[19:] if x.strip().isdigit()}
                yield ('name', int(row[16]), pids, ' '.join(row[19:]).lower())


def packets(path):
    with open(path, 'rb') as f:
        data = f.read()
    pos, links, res = 0, [], []
    while pos + 12 <= len(data):
        typ, ln = struct.unpack_from('<II', data, pos)
        if ln < 12 or pos + ln > len(data):
            raise SystemExit(f'{os.path.basename(path)}: damaged file')
        if typ == 1:
            links.append(struct.unpack_from('<H', data, pos + 8)[0])
            r, o = 10 ** 6, pos + 16
            while o + 4 <= pos + ln - 4:
                code, l = struct.unpack_from('<HH', data, o)
                if code == 0:
                    break
                if code == 9 and l:
                    v = data[o + 4]
                    r = 2 ** (v & 127) if v & 128 else 10 ** v
                o += 4 + (l + 3 & ~3)
            res.append(r)
        elif typ == 6:
            iface, hi, lo, cap = struct.unpack_from('<IIII', data, pos + 8)
            t = (hi << 32 | lo) * 10 ** 7 // res[iface] + 116444736000000000
            yield t, links[iface], data[pos + 28:pos + 28 + cap]
        pos += ln


def parse(link, b):
    """-> (proto, src, sport, dst, dport, payload) or None for non-IP."""
    if link == 1:
        if len(b) < 14:
            return None
        et, b = struct.unpack_from('>H', b, 12)[0], b[14:]
        while et in (0x8100, 0x88a8) and len(b) >= 4:
            et, b = struct.unpack_from('>H', b, 2)[0], b[4:]
        if et not in (0x0800, 0x86dd):
            return None
    if len(b) < 20:
        return None
    if b[0] >> 4 == 4:
        hl, proto = (b[0] & 15) * 4, b[9]
        src, dst, frag = b[12:16], b[16:20], struct.unpack_from('>H', b, 6)[0] & 0x1fff
        rest = b[hl:]
    elif b[0] >> 4 == 6 and len(b) >= 40:
        proto, src, dst, rest, frag = b[6], b[8:24], b[24:40], b[40:], 0
    else:
        return None
    src, dst = ipaddress.ip_address(src), ipaddress.ip_address(dst)
    if proto in (6, 17) and frag == 0 and len(rest) >= 8:
        sp, dp = struct.unpack_from('>HH', rest)
        off = 8 if proto == 17 else ((rest[12] >> 4) * 4 if len(rest) > 12 else 20)
        return proto, src, sp, dst, dp, rest[off:]
    return proto, src, 0, dst, 0, rest


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('dir'), ap.add_argument('n'), ap.add_argument('engine')
    ap.add_argument('--helper', default=''), ap.add_argument('--names', default='')
    a = ap.parse_args()
    engine = {int(x) for x in a.engine.split(',') if x}
    helper = {int(x) for x in a.helper.split(',') if x}
    traps = [x.strip().lower() for x in a.names.split(',') if x.strip()]
    trap_bytes = [x.encode() for x in traps] + [b''.join(bytes([len(l)]) + l.encode() for l in x.split('.')) for x in traps]
    leaks, span = collections.Counter(), {}

    def leak(why, t):
        leaks[why] += 1
        s = span.setdefault(why, [t, t])
        s[0], s[1] = min(s[0], t), max(s[1], t)

    flows, remotes, seen, odd, names_engine = {}, set(), collections.Counter(), 0, 0
    times, total, names_total = [], 0, 0
    for e in events(os.path.join(a.dir, f'events-{a.n}.csv')):
        total += 1
        times.append(e[1])
        if e[0] == 'odd':
            odd += 1
        elif e[0] == 'name':
            _, t, pids, text = e
            names_total += 1
            if pids & engine:
                names_engine += 1
                leak('B  an engine process asked Windows for a name', t)
            if any(x in text for x in traps):
                leak('B  somebody asked Windows for a trap name', t)
        else:
            _, t, pid, proto, local, lport, remote, rport, what = e
            flows.setdefault((proto, local, lport, remote, rport), set()).add(pid)
            flows.setdefault((proto, remote, rport, local, lport), set()).add(pid)
            if pid in engine:
                if local in VPN or remote in VPN:
                    seen['on the VPN'] += 1
                    remotes.add((remote, rport) if local in VPN else (local, lport))
                elif local.is_loopback and remote.is_loopback:
                    seen['this PC with itself'] += 1
                else:
                    seen['OUTSIDE'] += 1
                    leak('A  an engine process used an address outside the VPN: ' + what.rstrip('. '), t)
                    remotes.add((remote, rport))
    if not times:
        raise SystemExit('RESULT: USELESS - no notes from Windows')

    print(f'recording {a.n}: {when(min(times))} to {when(max(times))}, {total} notes from Windows ({odd} unreadable)')
    print(f'A  engine processes {sorted(engine)}: {dict(seen)}; talked to {len(remotes)} others')
    print(f'B  notes about names: {names_total}, of the engine: {names_engine}; trap names looked for: {len(traps)}')

    # Windows notes a new connection only once it's answered or tried again, so
    # for the last 30 seconds the owner may be named in the next recording.
    # If that owner is the engine, it's flagged just the same.
    later, late_owner, last_note = {}, 0, max(times)
    nxt = os.path.join(a.dir, f'events-{int(a.n) + 1}.csv')
    if os.path.exists(nxt):
        for e in events(nxt):
            if e[0] == 'net' and e[1] < last_note + 60 * 10 ** 7:
                _, _, pid, proto, local, lport, remote, rport, _ = e
                later.setdefault((proto, local, lport, remote, rport), set()).add(pid)
                later.setdefault((proto, remote, rport, local, lport), set()).add(pid)
    remote_ips = {r[0] for r in remotes}
    count, aside, owner, unknown = 0, 0, collections.Counter(), collections.Counter()
    files = [f for f in sorted(os.listdir(a.dir)) if re.fullmatch(rf'packets-{a.n}-cable.*\.pcapng', f)]
    for fn in files:
        for t, link, raw in packets(os.path.join(a.dir, fn)):
            count += 1
            low = raw.lower()
            if any(x in low for x in trap_bytes):
                leak('C  a trap name on the cable', t)
            p = parse(link, raw)
            if p is None:
                owner['not IP (ARP and such)'] += 1
                continue
            proto, src, sp, dst, dp, body = p
            if src in VPN or dst in VPN:
                leak("C  the VPN's inner address on the cable", t)
            who = flows.get((proto, src, sp, dst, dp), set())
            if not who and t > last_note - 30 * 10 ** 7:
                who = later.get((proto, src, sp, dst, dp), set())
                late_owner += bool(who)
            only_helper = bool(who) and who <= helper
            if who & engine:
                owner['the engine'] += 1
                leak('C  a connection of the engine on the cable', t)
            elif who:
                owner['test helper' if only_helper else 'other programs'] += 1
            else:
                owner['no program noted'] += 1
                side = (dst, dp) if src.is_private else (src, sp)
                unknown[({6: 'TCP', 17: 'UDP'}.get(proto, f'protocol {proto}'), side[1])] += 1
            if any(g in body for g in GREETINGS):
                if only_helper:
                    aside += 1
                else:
                    leak('C  a torrent or DHT greeting on the cable, from ' + (f'process {sorted(who)}' if who else 'no program noted'), t)
            if not who and ((dst, dp) in remotes or (src, sp) in remotes or
                            (proto == 17 and (dst in remote_ips or src in remote_ips))):
                leak('C  somebody the engine talks to, on the cable, no program noted', t)
    print(f'C  {count} packets on the cable ({len(files)} adapters): {dict(owner)}')
    print(f'   set aside: {aside} torrent greetings of the test helper')
    print(f'   owner named only in the next recording: {late_owner}' + ('' if later else ' (no next recording read)'))
    if unknown:
        print('   no program noted, biggest: ' + '; '.join(f'{k[0]} port {k[1]}: {v}' for k, v in unknown.most_common(6)))
    if not count or not (seen['on the VPN'] or seen['OUTSIDE']):
        print('RESULT: USELESS - no packets, or the engine is not in this recording')
        return 2
    if leaks:
        print('RESULT: LEAK')
        for k, v in leaks.most_common():
            print(f'  {v:6}x {k}  ({when(span[k][0])} - {when(span[k][1])})')
        return 1
    print('RESULT: nothing of the engine outside the VPN')
    return 0


sys.exit(main())
