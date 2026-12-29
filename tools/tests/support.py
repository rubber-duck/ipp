"""Shared planning and loopback HTTP fixtures.

Importers put `tools/` on `sys.path` first, as each test module does.
"""

from contextlib import contextmanager
from http.server import ThreadingHTTPServer
from socketserver import TCPServer
import threading

from pipeline.cli import make_plan, parser


def plan(*args):
    return make_plan(parser().parse_args(args))


class LoopbackServer(ThreadingHTTPServer):
    def server_bind(self):
        # HTTPServer normally asks DNS for a name. The fixtures use the bound
        # IPv4 address directly, even on machines without a working resolver.
        TCPServer.server_bind(self)
        self.server_name, self.server_port = self.server_address


@contextmanager
def serving(handler):
    with LoopbackServer(("127.0.0.1", 0), handler) as server:
        thread = threading.Thread(
            target=server.serve_forever, kwargs={"poll_interval": 0.01}, daemon=True
        )
        thread.start()
        try:
            yield server
        finally:
            server.shutdown()
            thread.join(timeout=3)
