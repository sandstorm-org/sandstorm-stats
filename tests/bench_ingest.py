"""Run in the VM against the release binary; measures serial local HTTP ingestion.

python3 tests/bench_ingest.py /opt/sandstorm-stats/bin/sandstorm-stats
Fresh on-disk database per workload, normal WAL/FULL settings, 5 warmups,
100 measured new reports sharing the same app IDs and UTC report date.
"""
import datetime
import http.client
import json
import os
import statistics
import subprocess
import sys
import tempfile
import time

for count in (20, 100, 1000):
    with tempfile.TemporaryDirectory(prefix='stats-latency-', dir='/var/tmp') as directory:
        process = subprocess.Popen([sys.argv[1]], env={**os.environ, 'STATS_DB': directory + '/stats.sqlite3'})
        connection = http.client.HTTPConnection('127.0.0.1', 8000, timeout=30)
        try:
            for attempt in range(100):
                if process.poll() is not None:
                    raise RuntimeError('collector exited during startup')
                try:
                    connection.request('GET', '/api/access')
                    response = connection.getresponse()
                    response.read()
                    break
                except OSError:
                    connection.close()
                    time.sleep(.05)
            else:
                raise RuntimeError('collector startup timed out')
            apps = {f'app-{n:04d}': dict(grains=7, owners=3, sharedUsers=2,
                    appDemoUsers=0, deleted=1, demoed=0) for n in range(count)}
            snapshot = dict(activeUsers=3, activeGrains=7 * count, demoUsers=0, appDemoUsers=0, apps=apps)
            report = dict(timestamp=datetime.datetime.now(datetime.timezone.utc).isoformat(),
                          daily=snapshot, weekly=snapshot, monthly=snapshot, forever=snapshot)
            samples = []
            for n in range(105):
                report.update(requestId=f'request-{n}', serverId=f'server-{n}')
                body = json.dumps(report).encode()
                start = time.perf_counter()
                connection.request('POST', '/data', body=body,
                                   headers={'X-Sandstorm-Permissions': 'submit', 'Content-Type': 'application/json'})
                response = connection.getresponse()
                result = response.read()
                elapsed = (time.perf_counter() - start) * 1000
                assert response.status == 201, (response.status, result)
                if n >= 5:
                    samples.append(elapsed)
            ordered = sorted(samples)
            print(json.dumps(dict(apps_per_window=count, aggregate_updates=4*count+5,
                payload_bytes=len(body), samples=len(samples),
                median_ms=round(statistics.median(samples), 2), p95_ms=round(ordered[94], 2),
                max_ms=round(max(samples), 2))), flush=True)
        finally:
            connection.close()
            process.terminate()
            process.wait(timeout=10)
