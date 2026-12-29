import assert from "node:assert/strict";
import test from "node:test";
import { BulkReadClient } from "../src/bulk-reads.js";
import { HostWireReader, HostWireWriter } from "../src/host-protocol.js";

function reader(length: number) {
  const sent: Uint8Array[] = [];
  const client = new BulkReadClient(
    () => 7n,
    (request) => {
      sent.push(request);
      const input = new HostWireReader(request);
      input.raw(4);
      input.u64();
      const id = input.u64();
      const read = input.u64();
      const operation = input.u8();
      const output = new HostWireWriter();
      output.raw(Uint8Array.of(73, 80, 68, 83));
      output.u64(7n);
      output.u64(id);
      output.u64(read);
      if (operation === 0) {
        const offset = Number(input.u64());
        const count = Math.min(65536, length - offset);
        output.u8(0);
        output.u64(BigInt(offset));
        output.u8(offset + count === length ? 1 : 0);
        output.bytes(new Uint8Array(count).fill(offset / 65536 + 1));
      } else output.u8(1);
      queueMicrotask(() => client.receive(output.finish()));
    },
  );
  return {
    client,
    sent,
    descriptor: {
      reference: { connection: 7n, read: 3n },
      length: BigInt(length),
    },
  };
}

test("shared reader pipelines only eight chunks and acknowledges EOF after the final yielded window is consumed", async () => {
  const { client, sent, descriptor } = reader(10 * 65536 + 3);
  const iterator = client.chunks(descriptor);
  const first = await iterator.next();
  assert.equal(first.value?.length, 65536);
  assert.equal(sent.length, 8);
  assert.ok(sent.every((request) => request[28] === 0));
  let bytes = first.value!.length;
  for await (const chunk of iterator) bytes += chunk.length;
  assert.equal(bytes, Number(descriptor.length));
  const operations = sent.map((request) => request[28]);
  assert.deepEqual(operations, [...Array(8).fill(0), 1, 0, 0, 0, 1]);
  const acknowledgements = sent
    .filter((request) => request[28] === 1)
    .map((request) => {
      const reader = new HostWireReader(request);
      reader.raw(29);
      return [reader.u64(), reader.u8()];
    });
  assert.deepEqual(acknowledgements, [
    [8n * 65536n, 0],
    [descriptor.length, 1],
  ]);
  assert.equal(sent.filter((request) => request[28] === 2).length, 0);
  client.close(new Error("done"));
});

test("aborting at the final yield cannot acknowledge EOF", async () => {
  const { client, sent, descriptor } = reader(1);
  const controller = new AbortController();
  const iterator = client.chunks(descriptor, { signal: controller.signal });
  await iterator.next();
  controller.abort();
  await assert.rejects(iterator.next(), { name: "AbortError" });
  assert.deepEqual(
    sent.map((request) => request[28]),
    [0, 2],
  );
  client.close(new Error("done"));
});

test("returning a window iterator abandons unread content and rejects foreign connection references", async () => {
  const { client, sent, descriptor } = reader(3 * 65536);
  const iterator = client.chunks(descriptor);
  await iterator.next();
  await iterator.next();
  await iterator.return(undefined);
  assert.deepEqual(
    sent.map((request) => request[28]),
    [0, 0, 0, 2],
  );
  await assert.rejects(
    client.release({ connection: 8n, read: 3n }),
    /another connection/,
  );
  client.close(new Error("done"));
});

test("unknown totals stream until EOF and local allocation limits release unread ownership", async () => {
  const { client, sent, descriptor } = reader(65539);
  const bytes = await client.readAll(
    { reference: descriptor.reference },
    { maxBytes: 65539 },
  );
  assert.equal(bytes.length, 65539);
  assert.equal(bytes[0], 1);
  assert.equal(bytes[65536], 2);
  assert.equal(sent.filter((request) => request[28] === 0).length, 2);
  await assert.rejects(
    client.readAll(descriptor, { maxBytes: 1 }),
    /byte budget/,
  );
  assert.equal(sent.at(-1)![28], 2);
  client.close(new Error("done"));
});
