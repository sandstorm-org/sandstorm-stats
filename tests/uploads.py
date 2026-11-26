"""VM regression: incomplete uploads must not starve reads or bypass early auth."""
import http.client
import os
import socket
import subprocess
import sys
import tempfile
import time

with tempfile.TemporaryDirectory(prefix='stats-uploads-', dir='/var/tmp') as directory:
    process = subprocess.Popen([sys.argv[1]], env={**os.environ, 'STATS_DB': directory + '/db'})
    sockets = []
    def slow(permission):
        s = socket.create_connection(('127.0.0.1', 8000), timeout=15)
        s.sendall(('POST /data HTTP/1.1\r\nHost: localhost\r\nX-Sandstorm-Permissions: ' + permission +
                   '\r\nContent-Type: application/json\r\nContent-Length: 100\r\n\r\n{').encode())
        sockets.append(s)
        return s
    def status(s):
        response = http.client.HTTPResponse(s)
        response.begin()
        return response.status
    def get():
        c = http.client.HTTPConnection('127.0.0.1', 8000, timeout=2)
        c.request('GET', '/api/access')
        r = c.getresponse()
        r.read()
        result = r.status
        c.close()
        return result
    try:
        for _ in range(100):
            try:
                assert get() == 200
                break
            except OSError:
                time.sleep(.05)
        start = time.monotonic()
        for _ in range(20):
            assert status(slow('read')) == 403
        assert time.monotonic() - start < 5, 'authorization waited for upload timeout'
        pending = [slow('submit') for _ in range(16)]
        time.sleep(.1)
        assert status(slow('submit')) == 503
        assert get() == 200
        for s in pending:
            assert status(s) == 408
        # Slots have been released. A new complete report reaches validation.
        c = http.client.HTTPConnection('127.0.0.1', 8000, timeout=2)
        c.request('POST', '/data', body='{}', headers={'X-Sandstorm-Permissions':'submit', 'Content-Type':'application/json'})
        r = c.getresponse(); r.read(); assert r.status == 400; c.close()
        print('Early authorization, independent read slots, upload timeout, and slot release: passed')
    finally:
        for s in sockets:
            s.close()
        process.terminate()
        process.wait(timeout=5)
