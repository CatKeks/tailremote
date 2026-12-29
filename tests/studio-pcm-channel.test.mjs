import test from 'node:test';
import assert from 'node:assert/strict';
import {openStudioPCMChannel, STUDIO_PCM_LABEL} from '../web/studio-pcm-channel.js';
import {PCM_VERSION, PCM_SAMPLES, encodePCM, decodePCM, packetBytes} from '../web/pcm-audio-wire.js';

const profile = {rate: 44100, bits: 24};
const caps = {pcmVersion: PCM_VERSION, enabled: true, formats: [profile]};
const opts = {local: caps, remote: caps, preferred: profile, authorized: true};
const packet = {format: profile, sequence: 17, frameStart: 2040n, samples: new Int32Array(PCM_SAMPLES)};
packet.samples[0] = -8388608;
packet.samples[1] = 8388607;

function fakePeer() {
  const listeners = new Map();
  const sent = [];
  const channel = {
    readyState: 'connecting', bufferedAmount: 0, sent,
    addEventListener(name, fn) {
      if (!listeners.has(name)) listeners.set(name, new Set());
      listeners.get(name).add(fn);
    },
    removeEventListener(name, fn) {listeners.get(name)?.delete(fn);},
    emit(name, event) {for (const fn of [...(listeners.get(name) ?? [])]) fn(event);},
    send(data) {sent.push(data);},
    close() {this.readyState = 'closed'; this.emit('close', {});},
  };
  const calls = [];
  const pc = {createDataChannel(label, config) {calls.push({label, config}); return channel;}};
  return {pc, calls, channel};
}

test('does not create channel without affirmative authorization and exact negotiated profile', () => {
  const peer = fakePeer();
  assert.equal(openStudioPCMChannel(peer.pc, {...opts, authorized: false}), null);
  assert.equal(openStudioPCMChannel(peer.pc, {...opts, authorized: 1}), null);
  assert.equal(openStudioPCMChannel(peer.pc, {...opts, remote: null}), null);
  assert.equal(openStudioPCMChannel(peer.pc, {...opts, preferred: {rate: 48000, bits: 16}}), null);
  assert.deepEqual(peer.calls, []);
});

test('dedicated channel is unordered/no-retransmit and sends exact signed PCM', () => {
  const peer = fakePeer();
  const adapter = openStudioPCMChannel(peer.pc, opts);
  assert.deepEqual(peer.calls, [{label: STUDIO_PCM_LABEL, config: {ordered: false, maxRetransmits: 0}}]);
  assert.equal(peer.channel.binaryType, 'arraybuffer');
  assert.equal(adapter.send(packet), false); // connecting
  peer.channel.readyState = 'open';
  assert.equal(adapter.send(packet), true);
  assert.deepEqual(decodePCM(peer.channel.sent[0], profile), packet);
  assert.equal(adapter.send({...packet, format: {rate: 48000, bits: 24}}), false);
  const invalid = {...packet, samples: packet.samples.slice()};
  invalid.samples[0] = -8388609;
  assert.throws(() => adapter.send(invalid), RangeError);
  assert.equal(peer.channel.sent.length, 1);
});

test('browser backpressure and send failure drop the packet without retry', () => {
  const peer = fakePeer();
  const adapter = openStudioPCMChannel(peer.pc, {...opts, maxBufferedPackets: 2});
  peer.channel.readyState = 'open';
  const bytes = packetBytes(profile);
  peer.channel.bufferedAmount = bytes + 1;
  assert.equal(adapter.send(packet), false);
  peer.channel.bufferedAmount = bytes;
  assert.equal(adapter.send(packet), true);
  peer.channel.send = () => {throw new Error('closed by browser');};
  assert.equal(adapter.send(packet), false);
  assert.equal(peer.channel.sent.length, 1);
});

test('receive validates format/version and stops dispatch on close', () => {
  const peer = fakePeer();
  const received = [];
  const adapter = openStudioPCMChannel(peer.pc, {...opts, onPacket: p => received.push(p)});
  const encoded = encodePCM(packet);
  peer.channel.emit('message', {data: encoded});
  assert.equal(received.length, 0);
  peer.channel.readyState = 'open';
  peer.channel.emit('message', {data: 'click'});
  peer.channel.emit('message', {data: encoded.slice(0, -1)});
  peer.channel.emit('message', {data: encodePCM({...packet, format: {rate: 48000, bits: 24}})});
  peer.channel.emit('message', {data: encoded});
  assert.deepEqual(received, [packet]);
  adapter.close();
  peer.channel.readyState = 'open'; // stale event from retired channel
  peer.channel.emit('message', {data: encoded});
  assert.equal(received.length, 1);
  assert.equal(adapter.send(packet), false);
});

test('remote close also disconnects callback and disables future sends', () => {
  const peer = fakePeer();
  const adapter = openStudioPCMChannel(peer.pc, {...opts, onPacket: () => assert.fail('stale packet')});
  peer.channel.readyState = 'open';
  peer.channel.close();
  peer.channel.readyState = 'open';
  peer.channel.emit('message', {data: encodePCM(packet)});
  assert.equal(adapter.send(packet), false);
});
