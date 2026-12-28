import gzip
import threading
import unittest
from unittest import mock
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

        elif self.path == "/moved":
            self._answer(302, b"", {"Location": "/elsewhere"})

        elif self.path == "/busy" or (self.path == "/busy-once" and len(self.peers) == 1):
            self._answer(503, b"try again", {})

        else:
            self._answer(200, gzip.compress(TEXT), {"Content-Encoding": "gzip", "Accept-Encoding": "gzip"})

        if self.path == "/hang-up":
            self.close_connection = True

    def do_PUT(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.received.append((self.headers.get("Content-Encoding"), body))
        self._answer(200, b"", {})

    def do_POST(self):
        self.peers.append(self.client_address)
        self._answer(503, b"try again", {})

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

    def test_refuses_a_redirect(self):
        with self.assertRaises(ServerError) as refused:
            self.transport.request("GET", "/moved")

        self.assertEqual(refused.exception.status, 302)
        self.assertEqual(len(Answering.peers), 1)

    def test_tries_again_after_a_503(self):
        with mock.patch("synapse.transport.time.sleep"):
            self.assertEqual(self.transport.request("GET", "/busy-once"), TEXT)

        self.assertEqual(len(Answering.peers), 2)

    def test_gives_up_after_six_503(self):
        for method in ("GET", "POST"):
            Answering.peers = []

            with mock.patch("synapse.transport.time.sleep"), self.assertRaises(ServerError) as refused:
                self.transport.request(method, "/busy")

            self.assertEqual(refused.exception.status, 503)
            self.assertEqual(len(Answering.peers), 6)

    def test_compresses_only_after_the_server_accepts_it(self):
        self.transport.request("PUT", "/", TEXT)
        self.transport.request("GET", "/")
        self.transport.request("PUT", "/", TEXT)

        first, second = Answering.received

        self.assertEqual(first, (None, TEXT))
        self.assertEqual((second[0], gzip.decompress(second[1])), ("gzip", TEXT))


if __name__ == "__main__":
    unittest.main()
