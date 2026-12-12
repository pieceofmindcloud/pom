# Voice assistant: always-on wake word, the assistant overlay and speech output

Status: design, 2026-12-07. Nothing here is built yet.

## Goal

While any panel tab is open on a network that serves a speech to text model,
the panel listens for a wake word, whatever screen is on. When it hears it, an
animated overlay shows that it is listening (the waves follow the voice),
then that it is thinking while the command goes to the Chat, and finally speaks
the answer aloud. Any plugin may also make the assistant speak by sending it an
event.

## Decisions

1. **The microphone is the browser's, in the POM shell.** No sound device on
   the servers, nothing in a container. Nothing listens while no panel tab is
   open. `getUserMedia` needs a secure context: HTTPS, or `localhost`.
2. **Three plugins, talking by events:**
   - `whisper` (`pom-plugin-whisper.cpp`, exists): speech to text only;
   - `jarvis` (`pom-plugin-jarvis`, new): the assistant - wake word, overlay,
     dialogue, settings;
   - `tts` (`pom-plugin-tts`, new): text to speech, two engines behind
     one contract, **Kokoro** and **Piper**.
3. **POM core stays generic.** It gains a shell slot any plugin may claim, a
   few host SDK calls and a speech service kind with its OpenAI-compatible
   route. No assistant logic lives in the core.

## Pieces

### POM core (`pom-jair`)

- **Shell slot `shell.overlay`** (`components/PluginSlot.tsx`): mounted once in
  `App.tsx`, outside `<Routes>`, for every active plugin that claims it, on
  every screen and in full screen mode (not inside dock windows, so one tab
  never mounts it twice). A broken module shows nothing, like every slot.
  The claimant must be `resident`: its assets are served by its process.
- **Host SDK version 12** (`lib/pluginHost.ts`):
  - `chat.ask(text, {model?})` -> `Promise<{text, model}>`: runs a turn in the
    Chat session (it shows in the history like `chat.send`) and resolves with
    the reply once the stream ends. It has to work with the Chat screen closed:
    `ChatSessionProvider` already lives in the shell; `lib/chatInbox.ts` must
    run the turn without the screen mounted (to verify, then fix).
  - `speech.voices()` and `speech.speak(text, {voice, speed?})` -> `Blob`
    (WAV): the network's speech service through this node's chat key, like
    `audio.transcribe` (`lib/chatAudio.ts`).
  - `voice.leader()`: whether this tab is the one that listens (below).
- **One listening tab per browser.** Two tabs with the same microphone would
  each hear the wake word. A `BroadcastChannel` election in `lib/voiceLeader.ts`
  keeps one leader (the most recently focused tab takes over); the others mount
  the overlay but keep the microphone closed.
- **Speech service kind `speech`** (`crates/node/src/speech.rs`, mirroring
  `audio.rs`): the plugin publishes `host.services` `{kind: "speech", engines,
  voices}`; the node routes `POST /v1/audio/speech` (OpenAI form: `model`,
  `input`, `voice`, `response_format`, `speed`) and `POST /api/ui/chat/speak`
  to the nearest machine whose service is ready, the remote hop through a
  signed internal route like the audio one. `GET /v1/audio/voices` lists the
  network's voices. No deployments in the first version: a machine with the
  plugin serves the voices it has downloaded.
- Docs: `docs/subsystems/speech.md` (new), `plugins-ui.md` (the slot and SDK
  12), `http-api.md`, `web-ui.md`.

### `pom-plugin-whisper.cpp`

Speech to text only. The Voice section of its screen and `src/voice.rs` move
to Jarvis. Under the compatibility policy the section stays one release with a
notice pointing to Jarvis, then goes; `voice.json` is read once by Jarvis to
migrate the wake words, variants and target.

### `pom-plugin-jarvis` (new)

Started from the `creating-pom-plugins` skill. `lifecycle: resident`.

- **The overlay** (claims `shell.overlay`): the wake word loop that today is
  `ui/src/voice/listener.ts` in the Whisper plugin, moved here, running while
  this tab leads and an audio model is ready (`audio.models()`). States:
  - `idle`: nothing drawn but a small, discreet microphone mark in a corner
    (the person always knows the panel listens; a click pauses it);
  - `listening`: the overlay rises at the bottom centre: layered translucent
    waves (iris, aqua, lime) drawn on a canvas, their amplitude following the
    microphone's loudness (`AnalyserNode`), the live words under it once
    transcribed;
  - `thinking`: the waves fold into a slowly turning glow while the command
    goes to the Chat (`chat.ask`) or to a plugin;
  - `speaking`: the waves follow the loudness of the voice being played (an
    `AnalyserNode` on the playback), the reply's text under it;
  - back to `idle` a moment after, or at once on Esc, a click outside, or the
    word "stop"/"parar".
  Reduced motion: a still glow per state, no waves. The microphone is closed
  while speaking (or its frames ignored), so the assistant never hears itself.
- **Where a command goes**: the Chat (`chat.ask`, the default), the Harness
  (`pom-plugin-harness`, through its event or MCP tool, so a voice command can
  start agent work), any other plugin's event, or a plugin tool - the targets
  the Whisper plugin already has, with the Harness as a named choice. The
  repository is `pom-plugin-jarvis`; the TTS one is `pom-plugin-tts`.
- **Events** (plugin messages, `host_api` `POST /message`):
  - sends `jarvis.command {text, wake_word, language, at}` to the plugins that
    subscribe;
  - receives `jarvis.say {text, voice?, from}` from any plugin of the machine
    and speaks it on the leading tab: the backend queues it, the node forwards
    it to the panel as a plugin event (`PluginBridge`, every 3 s) and the
    overlay plays it.
- **Settings screen** (one menu entry): wake words and the personal
  enrollment, language, the speech to text model, the target, the voice and
  speed (from `speech.voices()`), "speak the replies" on or off, and a test
  button per voice.
- With no speech service on the network it speaks with the browser's
  `speechSynthesis`, so the assistant works before `pom-plugin-tts` is installed.

### `pom-plugin-tts` (new)

Started from the `creating-pom-plugins` and `pom-inference-engine` skills.
`lifecycle: on_demand` with the service kept while a voice is in use.

- **One contract, two engines**, each a supervised child process behind a
  loopback bridge with a token, like `whisper-server` in the Whisper plugin:
  - `kokoro`: Kokoro-82M (Apache-2.0) on ONNX Runtime, the GPU when there is
    one; voices are style vectors of the one model;
  - `piper`: Piper on ONNX Runtime, one small model per voice (pt-BR voices
    available). The maintained Piper line is GPL-3: it ships as a separate
    program the plugin starts, never linked into the plugin library; the same
    for `espeak-ng`, which both engines use to turn text into phonemes.
- `speech.*` operations: `speech.voices` (engine, id, language, gender,
  downloaded or not), `speech.download` (a voice from its pinned source, size
  and SHA-256), `speech.upstream` (the bridge's port and token).
- Bridge: `POST /pom/speak {text, voice, speed, format}` answers WAV (Opus
  later); long text is cut at sentence ends and streamed sentence by sentence,
  so the first words play before the whole reply is synthesized.
- Screen: the voices per engine with download, delete and a test sentence.

As built (phase 3): both engines run in **one** program, `pom-tts-engine`,
on sherpa-onnx (Apache-2.0, CPU, espeak-ng data from the voice packages),
so there is one child and one bridge. Packages come pinned from sherpa-onnx's
`tts-models` release; Kokoro's speaker ids follow the model's `speaker_names`
(pt-BR: pf_dora 42, pm_alex 43, pm_santa 44, read with espeak `pt-br`). A
round trip through Whisper transcribed the pt-BR samples of both engines
correctly; Kokoro without `lang` was unintelligible. There are no `speech.*`
downloads through the node: the plugin's screen downloads (`rpc.download`).
No sentence streaming in the bridge: the assistant asks part by part. The
node side is `docs/subsystems/speech.md`.

## The flow

```
browser (leading tab)                 node                     plugins
---------------------                 ----                     -------
microphone -> wake window -> audio.transcribe ---------------> whisper
  "Jarvis" heard: overlay `listening`
command until silence -> audio.transcribe -------------------> whisper
overlay `thinking` -> chat.ask --------> /v1/chat/completions  (LLM pipeline)
reply text -> speech.speak -----------> /api/ui/chat/speak --> tts (kokoro|piper)
overlay `speaking`, plays the WAV
                                       jarvis.command -------> subscribers
any plugin ----------------------------> jarvis.say ---------> jarvis -> panel event -> overlay speaks
```

## Phases

1. **Core**: the `shell.overlay` slot, SDK 12 (`chat.ask`, `voice.leader`),
   the leader election, `chatInbox` with the Chat closed. Tests per piece.
2. **Jarvis**: the plugin, the overlay with the four states and the browser
   voice, the settings screen, the migration from `voice.json`, the events.
3. **TTS**: the core's speech kind and routes, `pom-plugin-tts` with Kokoro, then
   Piper; Jarvis switches to it when the network has one.
4. **Whisper**: the notice, then the removal of its Voice section.

## Open questions

- Interrupting the assistant while it speaks (barge-in) needs echo
  cancellation good enough to hear the wake word over its own voice; the first
  version stops on Esc or a click only.
- The wake word costs one Whisper transcription per second of speech while
  idle. A small on-device wake word model (openWakeWord in the browser through
  ONNX Runtime Web) would remove that load; not in the first version.
- Kokoro's pt-BR has few voices; the voice list says which engine each comes
  from so the operator can compare.

## Out of scope

- A microphone on the servers (decision 1).
- Text to speech inside the Whisper plugin, or speech to text inside the TTS
  plugin: one engine family per plugin.
- Audio deployments for the voices (which machine serves which voice): the
  first version serves what each machine downloaded.
- Voice cloning and custom voice training.
