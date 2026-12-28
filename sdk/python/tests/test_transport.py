import gzip
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from synapse import ServerError
from synapse.transport import Transport

TEXT = b"a" * 65536


class Answering(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    peers = []
    received = []

    def do_GET(self):
        self.peers.append(self.client_address)

        if self.path == "/missing":
            self._answer(404, b"no such thing", {})

        else:
            self._answer(200, gzip.compress(TEXT), {"Content-Encoding": "gzip", "Accept-Encoding": "gzip"})

        if self.path == "/hang-up":
            self.close_connection = True

    def do_PUT(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.received.append((self.headers.get("Content-Encoding"), body))
        self._answer(200, b"", {})

    def _answer(self, status, body, headers):
        self.send_response(status)

        for name, value in {**headers, "Content-Length": str(len(body))}.items():
            self.send_header(name, value)

        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class TransportTest(unittest.TestCase):
    def setUp(self):
        Answering.peers = []
        Answering.received = []
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Answering)
        self.server.daemon_threads = True
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.transport = Transport(f"http://127.0.0.1:{self.server.server_port}", "t" * 40, timeout=5)

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()

    def test_reuses_the_connection_and_reads_gzip(self):
        for _ in range(3):
            self.assertEqual(self.transport.request("GET", "/"), TEXT)

        self.assertEqual(len(set(Answering.peers)), 1)

    def test_keeps_the_connection_after_a_refusal(self):
        with self.assertRaises(ServerError) as refused:
            self.transport.request("GET", "/missing")

        self.assertEqual((refused.exception.status, refused.exception.reason), (404, "no such thing"))
        self.transport.request("GET", "/")
        self.assertEqual(len(set(Answering.peers)), 1)

    def test_connects_again_after_the_server_hangs_up(self):
        self.transport.request("GET", "/hang-up")

        self.assertEqual(self.transport.request("GET", "/"), TEXT)
        self.assertEqual(len(set(Answering.peers)), 2)

    def test_compresses_only_after_the_server_accepts_it(self):
        self.transport.request("PUT", "/", TEXT)
        self.transport.request("GET", "/")
        self.transport.request("PUT", "/", TEXT)

        first, second = Answering.received

        self.assertEqual(first, (None, TEXT))
        self.assertEqual((second[0], gzip.decompress(second[1])), ("gzip", TEXT))


if __name__ == "__main__":
    unittest.main()
