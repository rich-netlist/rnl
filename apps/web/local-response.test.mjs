import { test } from "node:test";
import assert from "node:assert/strict";
import { localBytes, localIO, localJson } from "../viewer-ui/shells/local-response.js";

const unavailable = () => "offline";
function interrupted(status) {
  return new Response(new ReadableStream({
    start(controller) { controller.enqueue(new TextEncoder().encode("{")); },
    pull(controller) { controller.error(new TypeError("connection lost")); },
  }), { status });
}

test("a connection failure before or after the headers has the same message", async () => {
  await assert.rejects(localIO(() => Promise.reject(new TypeError()), unavailable), /offline/);
  for (const status of [200, 403]) {
    await assert.rejects(localJson(interrupted(status), unavailable), /offline/);
  }
  await assert.rejects(localBytes(interrupted(200), unavailable), /offline/);
});

test("empty successes, malformed JSON and HTTP errors remain distinct", async () => {
  assert.equal(await localJson(new Response(null, { status: 204 }), unavailable), null);
  await assert.rejects(localJson(new Response("{"), unavailable), SyntaxError);
  assert.equal(await localJson(new Response("bad", { status: 500 }), unavailable), null);
  const error = { error: "read only" };
  assert.deepEqual(await localJson(Response.json(error, { status: 403 }), unavailable), error);
});
