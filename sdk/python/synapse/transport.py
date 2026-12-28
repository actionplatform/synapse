import base64
import gzip
import http.client
import json
import os
import select
import socket
import threading
import time
from typing import Any, Dict, Optional, Tuple
from urllib.parse import unquote, urlsplit
from urllib.request import getproxies, proxy_bypass

from .errors import ServerError

COMPRESS_FROM = 4096
REPEATABLE = ("GET", "PUT")
ATTEMPTS = 6


def closed(connection: http.client.HTTPConnection) -> bool:
    """Whether the server hung up an idle connection: nothing else makes it readable."""
    if connection.sock is None:
        return True

    try:
        return bool(select.select([connection.sock], [], [], 0)[0])

    except (OSError, ValueError):
        return True


class Transport:
    """Sends the requests of the SDK to a server, over one connection per thread."""

    def __init__(self, url: str, token: str, timeout: float = 900) -> None:
        self.url = url.rstrip("/")
        self.token = token
        self.timeout = timeout
        self._local = threading.local()
        self._gzip = False

    def request(
        self, method: str, path: str, body: Optional[bytes] = None, content_type: str = "", repeatable: bool = False
    ) -> bytes:
        """Sends a request. `repeatable` says the server takes it twice as one."""
        headers = {"Authorization": f"Bearer {self.token}", "Accept-Encoding": "gzip"}

        if content_type:
            headers["Content-Type"] = content_type

        if body is not None and len(body) >= COMPRESS_FROM and self._gzip:
            packed = gzip.compress(body, 4)

            if len(packed) < len(body) // 10 * 9:
                body = packed
                headers["Content-Encoding"] = "gzip"

        url = f"{self.url}{path}"
        repeatable = repeatable or method in REPEATABLE

        for attempt in range(1, ATTEMPTS + 1):
            try:
                response, data = self._exchange(method, url, body, headers, repeatable)

            except ServerError:
                if not repeatable or attempt == ATTEMPTS:
                    raise

            else:
                if response.status != 503 or attempt == ATTEMPTS:
                    break

            time.sleep(min(attempt, 5))

        if response.getheader("Accept-Encoding") == "gzip":
            self._gzip = True

        if response.getheader("Content-Encoding") == "gzip":
            data = gzip.decompress(data)

        if not 200 <= response.status < 300:
            raise ServerError(response.status, data.decode("utf-8", "replace").strip())

        return data

    def _exchange(
        self, method: str, url: str, body: Optional[bytes], headers: Dict[str, str], repeatable: bool
    ) -> Tuple[http.client.HTTPResponse, bytes]:
        parts = urlsplit(url)
        target = f"{parts.path or '/'}?{parts.query}" if parts.query else parts.path or "/"

        for attempt in (1, 2):
            connection, reused, absolute, extra = self._connection(parts.scheme, parts.netloc)

            try:
                connection.request(method, url if absolute else target, body, {**headers, **extra})
                response = connection.getresponse()

                return response, response.read()

            except (OSError, http.client.HTTPException) as error:
                connection.close()

                if not reused or attempt == 2 or not repeatable or isinstance(error, socket.timeout):
                    raise ServerError(None, f"cannot reach {self.url}: {error}") from None

        raise AssertionError("unreachable")

    def _connection(self, scheme: str, netloc: str) -> Tuple[http.client.HTTPConnection, bool, bool, Dict[str, str]]:
        if getattr(self._local, "pid", None) != os.getpid():
            self._local.pid = os.getpid()
            self._local.kept = {}

        kept = self._local.kept.get((scheme, netloc))

        if kept and not closed(kept[0]):
            return kept[0], True, kept[1], kept[2]

        if kept:
            kept[0].close()

        connection, absolute, extra = self._open(scheme, netloc)
        self._local.kept[(scheme, netloc)] = (connection, absolute, extra)

        return connection, False, absolute, extra

    def _open(self, scheme: str, netloc: str) -> Tuple[http.client.HTTPConnection, bool, Dict[str, str]]:
        kinds = {"http": http.client.HTTPConnection, "https": http.client.HTTPSConnection}

        if scheme not in kinds or not netloc:
            raise ServerError(None, f"cannot reach {self.url}: not an http address")

        proxy = getproxies().get(scheme)

        if not proxy or proxy_bypass(netloc):
            return kinds[scheme](netloc, timeout=self.timeout), False, {}

        parts = urlsplit(proxy if "://" in proxy else f"http://{proxy}")
        address = parts.netloc.rsplit("@", 1)[-1]
        login = {}

        if parts.username:
            pair = f"{unquote(parts.username)}:{unquote(parts.password or '')}"
            login["Proxy-Authorization"] = f"Basic {base64.b64encode(pair.encode()).decode()}"

        connection = kinds[scheme](address, timeout=self.timeout)

        if scheme == "https":
            connection.set_tunnel(netloc, headers=login)

            return connection, False, {}

        return connection, True, login

    def json(
        self, method: str, path: str, payload: Optional[Dict[str, Any]] = None, repeatable: bool = False
    ) -> Any:
        body = None if payload is None else json.dumps(payload).encode()

        return json.loads(self.request(method, path, body, "application/json" if body else "", repeatable))
