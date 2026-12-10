"""Compare deux bases AutoForum (py.db / rs.db) par clés naturelles."""
import json, sqlite3, sys

IGNORE = {
    'sites': {'id', 'last_update', 'last_duration', 'created_at'},
    'forums': {'id', 'site_id', 'last_crawled'},
    'threads': {'id', 'site_id', 'fetched_at'},
    'posts': {'id', 'thread_id', 'site_id', 'fetched_at'},
    'queue': {'id', 'site_id', 'added_at'},
}


def load(path):
    c = sqlite3.connect(path)
    c.row_factory = sqlite3.Row
    sites = {r['id']: r['url'] for r in c.execute('select id, url from sites')}
    threads = {r['id']: (sites[r['site_id']], r['canon']) for r in c.execute('select id, site_id, canon from threads')}
    out = {}
    for r in c.execute('select * from sites'):
        out[('sites', r['url'])] = dict(r)
    for r in c.execute('select * from forums'):
        out[('forums', sites[r['site_id']], r['canon'])] = dict(r)
    for r in c.execute('select * from threads'):
        out[('threads', sites[r['site_id']], r['canon'])] = dict(r)
    for r in c.execute('select * from posts'):
        d = dict(r)
        d['tags'] = json.loads(d['tags']) if d['tags'] else d['tags']
        out[('posts',) + threads[r['thread_id']] + (r['hash'],)] = d
    for r in c.execute('select * from queue'):
        d = dict(r)
        d['meta'] = json.loads(d['meta']) if d['meta'] else d['meta']
        out[('queue', sites[r['site_id']], r['canon'], r['kind'])] = d
    for r in c.execute('select * from site_state'):
        out[('site_state', sites[r['site_id']])] = {'data': json.loads(r['data'])}
    fts = {}
    for r in c.execute('select rowid, title, content, vehicle, tags from posts_fts'):
        fts[r[0]] = tuple(r[1:])
    for r in c.execute('select id, thread_id, hash from posts'):
        out[('fts',) + threads[r['thread_id']] + (r['hash'],)] = {'v': fts.get(r['id'])}
    out[('vocab',)] = {'terms': sorted(t for (t,) in c.execute('select term from vocab'))}
    return out


def same(a, b):
    if isinstance(a, float) or isinstance(b, float):
        try:
            return abs(float(a) - float(b)) < 1e-6
        except (TypeError, ValueError):
            return False
    return a == b


def main(pa, pb):
    A, B = load(pa), load(pb)
    diffs = 0
    for k in sorted(set(A) | set(B), key=repr):
        if k not in A or k not in B:
            diffs += 1
            print('ONLY', 'A' if k in A else 'B', k)
            continue
        ign = IGNORE.get(k[0], set())
        for col in A[k]:
            if col in ign:
                continue
            if not same(A[k][col], B[k].get(col)):
                diffs += 1
                print('DIFF', k, col, '\n   A:', repr(A[k][col])[:300], '\n   B:', repr(B[k].get(col))[:300])
    kinds = {}
    for k in A:
        kinds[k[0]] = kinds.get(k[0], 0) + 1
    print('rows A:', kinds, 'B:', len(B), 'differences:', diffs)


main(sys.argv[1], sys.argv[2])
