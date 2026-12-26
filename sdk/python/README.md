# Synapse Python SDK

Send tasks to a Synapse cluster and read the results as futures. Python 3.9 or newer, no dependencies.

The package is not published to a package index. Install it from the repository:

```bash
pip install ./sdk/python
```

## Quick start

```python
from synapse import Cluster

cluster = Cluster(url="http://127.0.0.1:7878", token="syn_admin_...")

job = cluster.map(
    "image-resize.wasm",
    ["image-01.png", "image-02.png", "image-03.png"],
    args=["/in", "/out", "256"],
    memory="256MB",
    retries=3,
)

for future in job.as_completed(timeout=600):
    print(sorted(future.result().outputs))
```

`url` and `token` fall back to the `SYNAPSE_SERVER` and `SYNAPSE_TOKEN` environment variables. The token is the admin token of the cluster.

See [the documentation page](../../docs/python-sdk.md) for every option and the limits of this version.

## Tests

```bash
cd sdk/python
python -m unittest
```

The tests against a real server start one with an agent. They run when `SYNAPSE_BIN` points to the `synapse` binary. `SYNAPSE_TEST_RESIZE` may point to the `image-resize` module to also test output files.
