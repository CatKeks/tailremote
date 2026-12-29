// Experimental adapter, not imported by the live viewer. Opening this channel
// never requests a microphone or enables an audio device. Only a caller with an
// authenticated, explicitly authorized session and negotiated profile may use it.
import {decodePCM, encodePCM, negotiatePCM, packetBytes, samePCMFormat, pcmWireVersion, PCM_LONG_VERSION} from './pcm-audio-wire.js';

export const STUDIO_PCM_LABEL = 'studio-pcm-v2';
export const STUDIO_PCM_LONG_LABEL = 'studio-pcm-v3';

export function openStudioPCMChannel(pc, {local, remote, preferred, authorized = false, onPacket = null,
                                          maxBufferedPackets = 8} = {}) {
  const format = authorized === true ? negotiatePCM(local, remote, preferred) : null;
  if (!format) return null;
  if (!pc || typeof pc.createDataChannel !== 'function' ||
      !Number.isInteger(maxBufferedPackets) || maxBufferedPackets < 1 || maxBufferedPackets > 32 ||
      (onPacket !== null && typeof onPacket !== 'function')) throw new TypeError('Invalid Studio channel options');
  const channel = pc.createDataChannel(pcmWireVersion(format)===PCM_LONG_VERSION ? STUDIO_PCM_LONG_LABEL : STUDIO_PCM_LABEL, {ordered: false, maxRetransmits: 0});
  channel.binaryType = 'arraybuffer';
  let closed = false;
  const bytes = packetBytes(format);
  const limit = bytes * maxBufferedPackets;
  const handleMessage = ({data}) => {
    if (closed || channel.readyState !== 'open' || !onPacket) return;
    const packet = decodePCM(data, format);
    if (packet) onPacket(packet);
  };
  channel.addEventListener('message', handleMessage);

  const handleClose = () => {
    closed = true;
    channel.removeEventListener('message', handleMessage);
    channel.removeEventListener('close', handleClose);
  };
  channel.addEventListener('close', handleClose);

  return {
    format,
    channel,
    send(packet) {
      if (closed || channel.readyState !== 'open' || !samePCMFormat(format, packet?.format) ||
          !Number.isFinite(channel.bufferedAmount) || channel.bufferedAmount < 0 ||
          channel.bufferedAmount + bytes > limit) return false;
      const data = encodePCM(packet);
      try {
        channel.send(data);
        return true;
      } catch {
        // Browser state/backpressure can change after the precheck. Never queue a
        // second copy, retry stale real-time audio, or use the control channel.
        return false;
      }
    },
    close() {
      const alreadyClosed = closed;
      handleClose();
      if (!alreadyClosed && channel.readyState !== 'closed') channel.close();
    },
  };
}
