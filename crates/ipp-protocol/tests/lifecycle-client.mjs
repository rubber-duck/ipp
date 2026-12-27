// Exercise a combined lifetime and field member over the generated client transport.
import assert from "node:assert/strict";
import test from "node:test";
import {
  encodeManifestLayout,
  generateClient,
  hostAnnouncement,
  manifestVariant,
  replyToHostCreate,
} from "./generated-client.mjs";

const client = await generateClient("lifecycle");
const { codec } = client;
const layout = (name, values) => encodeManifestLayout(client, name, values);
const tag = (name) => manifestVariant(client, name);

function response(request_id, record) {
  return layout("response-lifecycle-watch", {
    session: 7n,
    request_id,
    tick: 0n,
    tag: tag("RESPONSE_LIFECYCLE_WATCH"),
    world: layout("world-reference", { id: 1n, incarnation: 1n }),
    output: 9n,
    record,
  }).bytes;
}

async function connect() {
  let handler;
  const sent = [];
  const client = await codec.IppClient.connectTransport(
    {
      start(events) {
        handler = events;
        events.ready();
      },
      send(bytes) {
        if (replyToHostCreate(bytes, handler)) return;
        sent.push(bytes.slice());
        if (sent.length === 1) {
          const reply = hostAnnouncement(codec);
          handler.message(reply);
        }
      },
      async close() {},
    },
    { selectedSystems: [], logLevel: "off" },
  );
  return { client, sent, emit: (bytes) => handler.message(bytes) };
}

function lastRequestId(sent) {
  const bytes = sent.at(-1);
  return new DataView(
    bytes.buffer,
    bytes.byteOffset,
    bytes.byteLength,
  ).getBigUint64(8, true);
}

test("combined watch activates before the promise resolves and retires after queued deletions", async () => {
  const { client, sent, emit } = await connect();
  const target = {
    kind: "component",
    entity: 9n,
    component: codec.Scalar.id,
    fields: [codec.Scalar.fields.value.offset],
  };
  const generation = 4n;
  const ack = (add) =>
    response(
      lastRequestId(sent),
      layout("lifecycle-watch-ack", {
        tag: tag("LIFECYCLE_WATCH_ACK"),
        action: tag(add ? "LIFECYCLE_WATCH_ADD" : "LIFECYCLE_WATCH_REMOVE"),
        cut: layout("lifecycle-watch-cut", {
          sequence: add ? 1n : 3n,
          tick: 3n,
        }),
        result: layout("lifecycle-watch-applied", {
          tag: tag("LIFECYCLE_MEMBERSHIP_APPLIED"),
          baselines: [
            layout("lifecycle-watch-baseline", {
              generation,
              target: layout("lifecycle-watch-target", {
                entity: target.entity,
                component: target.component,
                lifetime: true,
                fields: target.fields,
              }),
              lifetime: add
                ? layout("lifecycle-lifetime-component", {
                    tag: tag("LIFECYCLE_LIFETIME_COMPONENT"),
                    entity_live: true,
                    incarnation: 0n,
                  })
                : layout("lifecycle-lifetime-removed", {
                    tag: tag("LIFECYCLE_LIFETIME_REMOVED"),
                  }),
            }),
          ],
        }),
      }),
    );
  try {
    const events = [];
    const pending = client.watchLifecycle([target], (event) =>
      events.push(event),
    );
    emit(ack(true));
    emit(
      response(
        0n,
        layout("lifecycle-watch-value-record", {
          tag: tag("LIFECYCLE_WATCH_VALUE_RECORD"),
          generation,
          tick: 3n,
          values: null,
        }),
      ),
    );
    assert.equal(events[0].kind, "value");
    assert.equal(events[0].values, null);
    const watch = await pending;
    assert.deepEqual(watch.baselines[0].target, target);
    const removed = watch.remove();
    emit(
      response(
        0n,
        layout("lifecycle-watch-event", {
          tag: tag("LIFECYCLE_WATCH_EVENT"),
          generation,
          tick: 3n,
          sequence: 2n,
          observation: layout("lifecycle-entity", {
            tag: tag("LIFECYCLE_ENTITY_DELETED"),
            entity: 9n,
          }),
        }),
      ),
    );
    emit(ack(false));
    await removed;
    assert.equal(events.length, 2);
    assert.equal(events[1].observation.change, "deleted");
    assert.deepEqual(events[0].member, events[1].member);
    assert.equal((await watch.closed).kind, "removed");
  } finally {
    await client.close();
  }
});
