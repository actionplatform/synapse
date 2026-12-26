import http.client
import json
import time
import urllib.error
import urllib.request

from .errors import ServerError

ATTEMPTS = 6


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, request, fp, code, msg, headers, newurl):
        return None


class Transport:
    def __init__(self, url, token, timeout):
        self.url = url.rstrip("/")
        self.timeout = timeout
        self._token = token
        self._opener = urllib.request.build_opener(_NoRedirect)

    def request(self, method, path, body=None, content_type=None):
        headers = {"Authorization": f"Bearer {self._token}"}

        if content_type:
            headers["Content-Type"] = content_type

        for attempt in range(1, ATTEMPTS + 1):
            request = urllib.request.Request(self.url + path, data=body, headers=headers, method=method)

            try:
                with self._opener.open(request, timeout=self.timeout) as response:
                    return response.read()

            except urllib.error.HTTPError as error:
                reason = error.read().decode("utf-8", "replace").strip()

                if error.code != 503 or attempt == ATTEMPTS:
                    raise ServerError(error.code, reason) from None

            except (OSError, http.client.HTTPException) as error:
                if method != "GET" or attempt == ATTEMPTS:
                    raise ServerError(None, f"cannot reach {self.url}: {error}") from None

            time.sleep(min(attempt, 5))

    def json(self, method, path, value=None):
        if value is None:
            return json.loads(self.request(method, path))

        body = json.dumps(value).encode()

        return json.loads(self.request(method, path, body, "application/json"))
