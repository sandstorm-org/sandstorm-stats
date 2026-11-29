#!/usr/bin/env python3
"""Send a Sandstorm /fetchStats export to a collector using a Reporter webkey."""
import argparse
import hashlib
import json
import sys
from urllib.error import HTTPError, URLError
from urllib.parse import urlsplit
from urllib.request import HTTPRedirectHandler, Request, build_opener


class NoRedirect(HTTPRedirectHandler):
    # Neither the source URL nor the collector's bearer token should be forwarded.
    def redirect_request(self, *args):
        return None


def http_url(value):
    url = urlsplit(value)
    if url.scheme not in ("http", "https") or not url.hostname or url.username or url.password:
        raise ValueError("expected an HTTP(S) URL without embedded credentials")
    return url


def import_stats(source, webkey):
    source_url = http_url(source)
    collector = http_url(webkey)
    if not collector.fragment or collector.query or collector.path.rstrip("/") not in ("", "/data"):
        raise ValueError("expected a Reporter webkey ending in /#TOKEN or /data#TOKEN")
    endpoint = collector._replace(path="/data", fragment="").geturl()
    opener = build_opener(NoRedirect())
    with opener.open(source_url._replace(fragment="").geturl(), timeout=60) as response:
        reports = json.load(response)
    if not isinstance(reports, list):
        raise ValueError("expected a Sandstorm JSON array of reports")

    inserted = duplicates = 0
    for number, report in enumerate(reports, start=1):
        try:
            if not isinstance(report, dict):
                raise ValueError("expected a report object")
            # _id belongs to the export, not the sender's report payload.
            record_id = report.pop("_id", None)
            if report.get("requestId") is None:
                if not isinstance(record_id, str) or not record_id:
                    raise ValueError("missing both requestId and Sandstorm record _id")
                identity = json.dumps([source_url.hostname, record_id]).encode()
                report["requestId"] = "import-" + hashlib.sha256(identity).hexdigest()
            request = Request(endpoint, data=json.dumps(report, allow_nan=False).encode(), headers={
                "Content-Type": "application/json",
                "Authorization": "Bearer " + collector.fragment,
            })
            with opener.open(request, timeout=60) as response:
                receipt = json.load(response)
                if response.status == 201 and receipt.get("duplicate") is False:
                    inserted += 1
                elif response.status == 200 and receipt.get("duplicate") is True:
                    duplicates += 1
                else:
                    raise ValueError("unexpected collector receipt")
        except HTTPError as error:
            raise ValueError(f"report {number}: collector returned HTTP {error.code}") from None
        except (ValueError, AttributeError, OSError) as error:
            raise ValueError(f"report {number}: {error}") from None
    return inserted, duplicates


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stats_url", help="Sandstorm /fetchStats/TOKEN URL")
    parser.add_argument("collector_webkey", help="collector Reporter webkey")
    args = parser.parse_args()
    try:
        inserted, duplicates = import_stats(args.stats_url, args.collector_webkey)
    except HTTPError as error:
        sys.exit(f"Stats export returned HTTP {error.code}")
    except (ValueError, URLError, OSError) as error:
        sys.exit(str(error))
    print(f"{inserted} reports inserted, {duplicates} already present.")


if __name__ == "__main__":
    main()
