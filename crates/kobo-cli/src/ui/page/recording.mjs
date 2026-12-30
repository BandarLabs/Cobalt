// The CLI takes WAV on every platform. Decode the browser's native recording
// locally, then pass the resulting file through the ordinary score form.
async function wavFile(chunks) {
  const context = new OfflineAudioContext(1, 1, 24000);
  const audio = await context.decodeAudioData(await new Blob(chunks).arrayBuffer());
  const size = audio.length * 2;
  const buffer = new ArrayBuffer(44 + size);
  const view = new DataView(buffer);
  const word = (offset, value) => view.setUint32(offset, value, true);
  const half = (offset, value) => view.setUint16(offset, value, true);
  const text = (offset, value) => new Uint8Array(buffer, offset, value.length).set(new TextEncoder().encode(value));
  text(0, "RIFF");
  word(4, 36 + size);
  text(8, "WAVEfmt ");
  word(16, 16);
  half(20, 1); // PCM
  half(22, 1); // mono
  word(24, audio.sampleRate);
  word(28, audio.sampleRate * 2);
  half(32, 2);
  half(34, 16);
  text(36, "data");
  word(40, size);
  const channels = Array.from({ length: audio.numberOfChannels }, (_, i) => audio.getChannelData(i));
  for (let i = 0; i < audio.length; i++) {
    let value = 0;
    for (const channel of channels) value += channel[i];
    view.setInt16(44 + i * 2, Math.max(-1, Math.min(1, value / channels.length)) * 32767, true);
  }
  return new File([buffer], "Recording.wav", { type: "audio/wav" });
}

export function microphone({ h, button, desk, translated, formatMessage }, inputs, submit) {
  if (!navigator.mediaDevices?.getUserMedia || !globalThis.MediaRecorder ||
      !globalThis.OfflineAudioContext || !globalThis.DataTransfer) {
    return h("p", { class: "quiet" }, translated("Microphone recording is unavailable here. Choose an audio or MIDI file below."));
  }
  const message = h("span", { class: "quiet", role: "status" });
  const record = button(translated("Record microphone"), start);
  const clear = button(translated("Clear recording"), () => {
    inputs.file.value = "";
    inputs.file.dispatchEvent(new Event("input", { bubbles: true }));
  }, { hidden: true });
  const stop = button(translated("Stop recording"), () => finish(true), { hidden: true });
  const discard = button(translated("Discard recording"), () => finish(false), { hidden: true });
  let current;
  const release = session => {
    clearInterval(session.clock);
    clearTimeout(session.limit);
    for (const track of session.stream?.getTracks() || []) track.stop();
  };
  function finish(keep) {
    const session = current;
    if (!session) return;
    if (keep && session.recorder?.state === "recording") {
      stop.hidden = true;
      message.textContent = translated("Preparing recording…");
      session.recorder.stop();
      release(session);
      return;
    }
    current = null;
    if (session.recorder?.state === "recording") session.recorder.stop();
    release(session);
    record.hidden = inputs.file.disabled = submit.disabled = false;
    clear.disabled = false;
    stop.hidden = discard.hidden = true;
    message.textContent = "";
  }
  desk.closeRecording = () => finish(false);
  async function start() {
    if (current) return;
    const session = {};
    current = session;
    record.hidden = inputs.file.disabled = submit.disabled = true;
    clear.disabled = true;
    discard.hidden = false;
    message.textContent = translated("Waiting for microphone access…");
    try {
      const stream = await navigator.mediaDevices.getUserMedia({ audio: { channelCount: 1 } });
      session.stream = stream;
      if (current !== session) return release(session);
      const chunks = [];
      const recorder = new MediaRecorder(stream);
      session.recorder = recorder;
      recorder.ondataavailable = event => chunks.push(event.data);
      recorder.onerror = () => {
        if (session !== current) return;
        finish(false);
        message.textContent = translated("Recording stopped unexpectedly. Choose an audio file or try again.");
      };
      recorder.onstop = async () => {
        release(session);
        if (session !== current) return;
        try {
          const file = await wavFile(chunks);
          if (current !== session) return;
          const selection = new DataTransfer();
          selection.items.add(file);
          inputs.file.files = selection.files;
          inputs.file.dispatchEvent(new Event("input", { bubbles: true }));
          finish(false);
          clear.hidden = false;
          message.textContent = translated("Recording ready. Choose Make score to process it on this computer.");
        } catch {
          if (session !== current) return;
          finish(false);
          message.textContent = translated("Couldn’t read this recording. Try a longer take or choose a WAV file.");
        }
      };
      recorder.start();
      stop.hidden = false;
      const began = Date.now();
      const tick = () => { message.textContent = formatMessage("Recording · {0} s", Math.floor((Date.now() - began) / 1000)); };
      tick();
      session.clock = setInterval(tick, 1000);
      // Bound decoded PCM memory even if the browser is left open.
      session.limit = setTimeout(() => finish(true), 300_000);
    } catch {
      if (current !== session) return;
      finish(false);
      message.textContent = translated("Microphone unavailable. Check browser permissions or choose an audio file below.");
    }
  }
  inputs.file.addEventListener("input", () => {
    message.textContent = "";
    clear.hidden = true;
    if (!inputs.title.value) inputs.title.value = inputs.file.files[0]?.name.replace(/\.[^.]+$/, "") || "";
  });
  return h("div", null,
    h("div", { class: "actions" }, record, stop, discard, clear, message),
    h("p", { class: "quiet" }, translated("Record up to five minutes. Keep this tab visible while recording. For system audio, choose a saved file.")));
}
