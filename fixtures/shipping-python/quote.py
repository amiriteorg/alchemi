import json


def fee(items):
    return 0 if items >= 4 else 5


def application(env, start_response):
    def send(data, status="200 OK"):
        start_response(status, [("Content-Type", "application/json")])
        return [json.dumps(data).encode()]

    route = (env["REQUEST_METHOD"], env["PATH_INFO"])
    if route == ("GET", "/zones/north") and env["QUERY_STRING"] == "unit=items":
        return send({"minimum": 4})
    if route != ("POST", "/quote"):
        return send({}, "404 Not Found")
    items = json.loads(env["wsgi.input"].read(int(env["CONTENT_LENGTH"])))["items"]
    if items < 1:
        return send({"error": "empty"}, "422 Unprocessable Entity")
    return send({"shipping": fee(items)})
