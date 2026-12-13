import http.client
import re
import threading
from wsgiref.simple_server import make_server


def observe(handler, requests):
    results = []
    with make_server("127.0.0.1", 0, handler) as server:
        thread = threading.Thread(target=server.serve_forever, args=(0.05,), daemon=True)
        thread.start()
        try:
            for step in requests:
                headers = {"Accept": "application/json", "Connection": "close"}
                body = step["body"]
                if body is not None:
                    headers["Content-Type"] = "application/json"
                    body = body.encode("utf-8")
                conn = http.client.HTTPConnection("127.0.0.1", server.server_port, timeout=2)
                try:
                    conn.request(step["method"], step["path"], body, headers)
                    response = conn.getresponse()
                    raw = response.read(16385)
                    if len(raw) > 16384 or response.length:
                        raise ValueError("Invalid response size")
                    types = response.headers.get_all("Content-Type", [])
                    media = types[0].split(";")[0].strip().lower() if len(types) == 1 else ""
                    is_json = re.fullmatch(r"application/(?:[a-z0-9._+-]+\+)?json", media)
                    kind = ("json" if is_json else "other") if raw else "empty"
                    value = json.loads(raw.decode("utf-8")) if kind == "json" else None
                    results.append([response.status, kind, value])
                finally:
                    conn.close()
        finally:
            server.shutdown()
            thread.join()
    return results
