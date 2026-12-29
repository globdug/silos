// Many distributions build WebKitGTK without WebRTC, and Teams then stops on
// "can't make or receive calls" once loaded. These stand in for the missing
// objects so that it can finish starting. They carry no media: calls still
// don't work.
(function () {
  if (window.RTCPeerConnection) return;
  if (!/(^|\.)teams\.(cloud\.microsoft|microsoft\.com|live\.com)$/.test(location.hostname)) return;

  const SDP = [
    'v=0', 'o=- 0 0 IN IP4 127.0.0.1', 's=-', 't=0 0',
    'm=audio 9 UDP/TLS/RTP/SAVPF 111', 'c=IN IP4 0.0.0.0', 'a=mid:0', 'a=rtpmap:111 opus/48000/2',
    'm=video 9 UDP/TLS/RTP/SAVPF 102', 'c=IN IP4 0.0.0.0', 'a=mid:1', 'a=rtpmap:102 H264/90000',
  ].join('\r\n') + '\r\n';

  const capabilities = (kind) => ({
    codecs: kind === 'audio' ? [{ mimeType: 'audio/opus', clockRate: 48000, channels: 2 }]
      : kind === 'video' ? [{ mimeType: 'video/H264', clockRate: 90000 }]
      : [],
    headerExtensions: [],
  });

  class Sender {
    static getCapabilities(kind) { return capabilities(kind); }
    constructor(track) { this.track = track || null; }
    async replaceTrack(track) { this.track = track; }
    getParameters() { return { encodings: [], codecs: [], headerExtensions: [] }; }
    async setParameters() {}
    setStreams() {}
    async getStats() { return new Map(); }
  }

  class Receiver {
    static getCapabilities(kind) { return capabilities(kind); }
    constructor() { this.track = null; }
    async getStats() { return new Map(); }
  }

  class Transceiver {
    constructor(track) {
      this.sender = new Sender(track);
      this.receiver = new Receiver();
      this.direction = 'sendrecv';
      this.currentDirection = null;
      this.mid = null;
    }
    setCodecPreferences() {}
    stop() { this.direction = 'stopped'; }
  }

  class DataChannel extends EventTarget {
    constructor(label) {
      super();
      this.label = label;
      this.readyState = 'connecting';
      this.bufferedAmount = 0;
    }
    send() {}
    close() { this.readyState = 'closed'; }
  }

  class SessionDescription {
    constructor(init) { Object.assign(this, init); }
    toJSON() { return { type: this.type, sdp: this.sdp }; }
  }

  class IceCandidate {
    constructor(init) { Object.assign(this, init); }
  }

  class PeerConnection extends EventTarget {
    constructor(config) {
      super();
      this.config = config || {};
      this.transceivers = [];
      this.localDescription = null;
      this.remoteDescription = null;
      this.signalingState = 'stable';
      this.connectionState = 'new';
      this.iceConnectionState = 'new';
      this.iceGatheringState = 'new';
    }
    emit(name, extra) {
      const event = Object.assign(new Event(name), extra);
      this.dispatchEvent(event);
      if (typeof this['on' + name] === 'function') this['on' + name](event);
    }
    async createOffer() { return { type: 'offer', sdp: SDP }; }
    async createAnswer() { return { type: 'answer', sdp: SDP }; }
    async setLocalDescription(description) {
      this.localDescription = new SessionDescription(description || { type: 'offer', sdp: SDP });
      // Code gathering local capabilities waits for gathering to end.
      setTimeout(() => {
        this.iceGatheringState = 'complete';
        this.emit('icegatheringstatechange');
        this.emit('icecandidate', { candidate: null });
      }, 0);
    }
    async setRemoteDescription(description) { this.remoteDescription = new SessionDescription(description); }
    async addIceCandidate() {}
    createDataChannel(label) { return new DataChannel(label); }
    addTransceiver(trackOrKind) {
      const transceiver = new Transceiver(typeof trackOrKind === 'string' ? null : trackOrKind);
      this.transceivers.push(transceiver);
      return transceiver;
    }
    addTrack(track) { return this.addTransceiver(track).sender; }
    removeTrack() {}
    getTransceivers() { return this.transceivers.slice(); }
    getSenders() { return this.transceivers.map((t) => t.sender); }
    getReceivers() { return this.transceivers.map((t) => t.receiver); }
    getConfiguration() { return this.config; }
    setConfiguration(config) { this.config = config; }
    async getStats() { return new Map(); }
    restartIce() {}
    close() {
      this.signalingState = 'closed';
      this.connectionState = 'closed';
      this.iceConnectionState = 'closed';
    }
  }

  const standIns = {
    RTCPeerConnection: PeerConnection,
    RTCSessionDescription: SessionDescription,
    RTCIceCandidate: IceCandidate,
    RTCDataChannel: DataChannel,
    RTCRtpSender: Sender,
    RTCRtpReceiver: Receiver,
    RTCRtpTransceiver: Transceiver,
  };
  for (const [name, value] of Object.entries(standIns)) {
    if (!window[name]) window[name] = value;
  }
})();
