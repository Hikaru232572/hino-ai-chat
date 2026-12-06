// The host protocol uses little-endian signed mono PCM at 24 kHz.
class RealtimePcmProcessor extends AudioWorkletProcessor {
  frame = new ArrayBuffer(1920);
  view = new DataView(this.frame);
  offset = 0;

  process(inputs) {
    const channel = inputs[0]?.[0];
    if (!channel) return true;
    for (const sample of channel) {
      const value = Math.max(-1, Math.min(1, sample));
      this.view.setInt16(this.offset, Math.round(value * (value < 0 ? 32768 : 32767)), true);
      this.offset += 2;
      if (this.offset === this.frame.byteLength) {
        this.port.postMessage(this.frame, [this.frame]);
        this.frame = new ArrayBuffer(1920);
        this.view = new DataView(this.frame);
        this.offset = 0;
      }
    }
    return true;
  }
}
registerProcessor("hino-realtime-pcm", RealtimePcmProcessor);
