from .pricing import compute


class Routes:
    def get(self, path):
        def register(handler):
            self.handler = handler
            return handler
        return register


app = Routes()


@app.get("/PRIVATE_VALUE")
def total():
    return compute(2)
