import assert from "node:assert/strict";
import { test } from "node:test";

import { Client, Rejected } from "../../src/worker/client.js";
import { File, Quota } from "../../src/worker/files.js";

test("a shorter or removed file gives its bytes back", () => {
  const quota = new Quota(100);
  const file = new File(quota, new Uint8Array(60));

  file.resize(10);
  assert.equal(quota.left, 90);

  file.resize(30);
  assert.deepEqual(file.bytes(), new Uint8Array(30));

  file.release();
  assert.equal(quota.left, 100);
});

test("a request lost on the network is sent again, a refused one is not", async () => {
  const client = new Client("http://127.0.0.1:1", "", "11".repeat(32));
  const { signal } = new AbortController();
  let calls = 0;

  const answer = await client.persist(async () => {
    calls += 1;

    if (calls === 1) {
      throw new TypeError("fetch failed");
    }

    return "sent";
  }, signal);

  assert.equal(answer, "sent");
  assert.equal(calls, 2);
  await assert.rejects(client.persist(async () => Promise.reject(new Rejected(409)), signal), Rejected);
});
