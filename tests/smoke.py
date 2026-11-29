"""Run inside the VM: python3 tests/smoke.py /opt/sandstorm-stats/bin/sandstorm-stats."""
import json
import os
import subprocess
import sqlite3
import sys
import tempfile
import time
import urllib.error
import urllib.request


def call(path, permission='', data=None):
    body = json.dumps(data).encode() if data is not None else None
    req = urllib.request.Request('http://127.0.0.1:8000' + path, data=body,
                                 headers={'X-Sandstorm-Permissions': permission, 'Content-Type': 'application/json'})
    try:
        with urllib.request.urlopen(req, timeout=5) as response:
            return response.status, response.read()
    except urllib.error.HTTPError as e:
        return e.code, e.read()


with tempfile.TemporaryDirectory(prefix='stats-smoke-') as directory:
    env = {**os.environ, 'STATS_DB': directory + '/stats.sqlite3'}
    process = subprocess.Popen([sys.argv[1]], env=env)
    try:
        for attempt in range(50):
            try:
                call('/api/access')
                break
            except OSError:
                time.sleep(.1)
        s = dict(activeUsers=4, activeGrains=8, demoUsers=0, appDemoUsers=0, apps={})
        report = dict(futureField={'kept': True}, requestId='smoke', timestamp='2026-01-02T10:00:00Z', daily=s, weekly=s, monthly=s, forever=s)
        assert call('/data', 'read', report)[0] == 403
        assert call('/data', 'submit', report)[0] == 201
        assert call('/data', 'submit', report)[0] == 200
        assert call('/api/v1/aggregate', 'submit')[0] == 403
        code, raw = call('/api/v1/aggregate?from=2026-01-02&to=2026-01-02', 'read')
        assert code == 200 and json.loads(raw)['series'][0]['stats']['activeUsers'] == 4
        assert call('/')[0] == 403
        assert call('/', 'submit')[0] == 200
        assert call('/index.html')[0] == 404
        assert call('/%2e%2e/index.html')[0] == 404
        assert call('/missing.js')[0] == 404
        assert call('/', 'read')[0] == 200
        assert call('/app.js')[0] == 200
        assert call('/style.css')[0] == 200
        process.terminate()
        process.wait(timeout=5)
        with sqlite3.connect(env['STATS_DB']) as conn:
            raw = conn.execute('SELECT payload FROM raw_reports').fetchone()[0]
            assert json.loads(raw)['futureField'] == {'kept': True}
            conn.execute('UPDATE totals SET users=99')
        check = subprocess.run([sys.argv[1], 'check', '2026-01-02', '2026-01-02'], env=env, capture_output=True)
        assert check.returncode == 1 and not json.loads(check.stdout)['matches']
        subprocess.run([sys.argv[1], 'rebuild', '2026-01-02', '2026-01-02'], env=env, check=True, capture_output=True)
        with sqlite3.connect(env['STATS_DB']) as conn:
            assert conn.execute("SELECT users FROM totals WHERE window='daily'").fetchone()[0] == 4
            conn.execute('UPDATE raw_reports SET expires_at=0')
        for args in [['typo'], ['check', 'invalid', '2026-01-02'], ['check', '2026-01-03', '2026-01-02']]:
            invalid = subprocess.run([sys.argv[1], *args], env=env, capture_output=True)
            assert invalid.returncode != 0
            with sqlite3.connect(env['STATS_DB']) as conn:
                assert conn.execute('SELECT COUNT(*) FROM raw_reports').fetchone()[0] == 1
        check = subprocess.run([sys.argv[1], 'check', '2026-01-02', '2026-01-02'], env=env, check=True, capture_output=True)
        assert json.loads(check.stdout)['matches']
        with sqlite3.connect(env['STATS_DB']) as conn:
            assert conn.execute('SELECT COUNT(*) FROM raw_reports').fetchone()[0] == 1
        pruned = subprocess.run([sys.argv[1], 'prune'], env=env, check=True, capture_output=True)
        assert json.loads(pruned.stdout)['deleted'] == 1
        with sqlite3.connect(env['STATS_DB']) as conn:
            assert conn.execute('SELECT COUNT(*) FROM raw_reports').fetchone()[0] == 0
            assert conn.execute('SELECT COUNT(*) FROM reports').fetchone()[0] == 1
        refused = subprocess.run([sys.argv[1], 'rebuild', '2026-01-02', '2026-01-02'], env=env, capture_output=True)
        assert refused.returncode != 0 and b'unavailable' in refused.stderr
        process = subprocess.Popen([sys.argv[1]], env=env)
        for attempt in range(50):
            try:
                code, raw = call('/data', 'submit', report)
                break
            except OSError:
                time.sleep(.1)
        assert code == 200 and json.loads(raw)['duplicate']
        print('HTTP permissions, original JSON, CLI check/rebuild, retention, post-expiry retries, and restart: passed')
    finally:
        process.terminate()
        process.wait(timeout=5)
