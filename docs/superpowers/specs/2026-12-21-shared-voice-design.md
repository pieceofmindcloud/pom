# Shared voice: Whisper listens for every assistant, TTS speaks for every one

Status: proposed. Supersedes decision 2 and the `pom-plugin-whisper.cpp`
section of `2026-12-07-voice-assistant-design.md`: the ear moves back to the
Whisper plugin, and it no longer belongs to one assistant.

## Goal

Any plugin can own a voice assistant, and several at once: the Jarvis, each
Hermes Agent profile, a later plugin. Each owner claims one or more targets
(an assistant, an agent). The operator gives every target its wake word and
its voice in one place, the Whisper plugin. Saying a wake word on any screen
sends what follows to that target's plugin. Any plugin makes the panel say a
text aloud by sending it to the TTS plugin. No assistant plugin is required:
with only Whisper, TTS and Hermes installed, "Atlas, ..." reaches the Hermes
profile `atlas` and its answer is spoken.

## Decisions

1. **The microphone stays the browser's** (decision 1 of the 2026-12-07 spec):
   one listening tab per browser (`voice.leader`, host SDK 12), nothing
   listens while no panel tab is open.
2. **Whisper is the ear.** It owns the only wake word listener of a tab, in a
   shell slot of its own, and the registry of targets. It sends each command
   to the target's plugin. It does not think and does not speak.
3. **TTS is the mouth.** It owns the speech queue of the leading tab, in a
   shell slot of its own, fed by `tts.say` from any plugin. It does not
   listen.
4. **Owners only think.** An owner receives `voice.command` and answers by
   sending `tts.say`; it needs no screen and no microphone (Hermes answers
   from its native backend).
5. **The POM core stays as it is.** Every piece below uses what exists:
   `plugin.message` (`POST /api/plugin-host/message`, delivered to the
   target's backend and screens), MCP tool calls between plugins, the shell
   slots, `voice.leader`, `audio.transcribe` and `speech.speak`.
6. **Ear and mouth meet in the browser** on a `BroadcastChannel` named
   `pom-voice` (same origin, so both plugins' slots hear it), protocol
   `pom-voice/v1` below. The ear needs it to mute the microphone while the
   mouth speaks, to drop the echo of what was said, and to open the follow-up
   window for the target that just spoke.

## Contracts

### Targets (owner -> Whisper)

`plugin.message` to `whisper`, type `voice.targets`:

```json
{"targets": [{"id": "atlas", "label": "Atlas", "suggested_wake_words": ["Atlas"],
              "delivery": "tool", "tool": "voice_command"}]}
```

It replaces every target the sender (`from`, set by the node) had. `id` is
the owner's own name for the target (`[A-Za-z0-9._-]{1,64}`). `delivery`:
`message` (default, the owner's process is resident) or `tool` (an on-demand
owner: a message to a closed plugin is 409 `not_running`, a tool call opens
it). Whisper keeps the registry in `<plugin dir>/voice-targets.json`; a target
an owner stops listing is kept disabled, with its wake word, until the
operator removes it, so a restart of the owner loses nothing.

### Assignments (the operator, in Whisper)

Whisper's Voice screen lists every target by plugin: enabled, wake words (a
suggestion pre-filled, enrollment variants as today), voice (the network's
voices, `speech.voices()`), follow-up seconds. A wake word belongs to one
target: the screen refuses a duplicate. Kept in `voice.json` beside the
existing listener settings (model, language, sensitivity, silence).

### Command (Whisper -> owner)

On a wake word, Whisper records the command after it (or the rest of the same
window), transcribes it and sends, through its backend (`rpc.voice.dispatch`;
a screen cannot call `/api/plugin-host`):

```json
{"target": "atlas", "wake_word": "Atlas", "text": "como está o deploy?",
 "language": "pt", "voice": "kokoro:pm_alex", "conversation": "c-…", "at": 1766300000}
```

as `plugin.message` type `voice.command`, or as the tool call
`<owner>.<tool>` with the same object as arguments. `conversation` is stable
per target while follow-ups continue and new after a pause, so the owner can
keep one session per conversation.

### Speech (anyone -> TTS)

`plugin.message` to `tts`, type `tts.say`:

```json
{"text": "O deploy terminou.", "voice": "kokoro:pm_alex", "speed": 1.0,
 "target": "atlas", "conversation": "c-…", "interrupt": false}
```

Also an MCP tool `tts.say` with the same arguments, so the Chat and agents
speak. The leading tab's TTS slot queues it (`interrupt` empties the queue
first), cuts long text into sentences and plays each through
`speech.speak`. `tts.stop` empties the queue. Text without a voice uses the
TTS plugin's default voice. An owner echoes the `voice` and `conversation` of
the command it answers.

### `pom-voice/v1` (browser)

Messages on the `pom-voice` channel and in the same window:

- `speaking {owner, target, conversation, text}` when a part starts and
  `spoken {owner, target, conversation}` when the queue empties (TTS);
- `listening {target?}`, `heard {target, text}`, `idle` (Whisper), for
  indicators;
- `stop` (either side): the person pressed Esc or said a stop phrase.

While `speaking`, Whisper mutes its wake word detection except a barge-in over
a threshold and drops a transcript that repeats what was spoken in the last
15 s. After `spoken`, Whisper listens without the wake word for that
target's follow-up seconds and sends what it hears to the same target and
conversation.

### Live conversation (an open line between Whisper and one owner)

Whisper is the microphone's only owner, so a conversation that keeps going
(the Jarvis's micro-turn call, a back-and-forth with an agent) is a mode of
Whisper, not a second microphone:

- After a command, the owner may hold the line: `voice.hold {target,
  conversation, live, seconds}` (`plugin.message` to `whisper`, or `hold` on
  `pom-voice` from a screen in the same tab). Whisper keeps listening without
  the wake word for that target until `voice.release`, the `seconds` without
  speech run out, the person says a stop phrase, or says another target's
  wake word (the line moves there).
- While the line is open Whisper tells the owner everything that happens on
  it: `voice.line.open {target, conversation}`, then each `voice.utterance
  {text}` (the sentence after a pause), and `voice.line.closed {reason:
  released | silence | stop | other_target}`. These go as `plugin.message`
  types (so a backend owner such as Hermes hears them) and on `pom-voice` as
  `line.open`, `utterance` and `line.closed`.
- With `live: true` Whisper also streams, on `pom-voice` only (a screen of the
  owner in the same tab), every tick: `partial {conversation, words, stable}`
  (the words the rolling window agrees on, `StreamAgreement`), `level {rms}`
  for an animation, and `speech {active}` when the person starts or stops
  talking. That is what the Jarvis's micro-turn reads instead of microphone
  frames: its turn model and `llm.turn` stay as they are, only the source of
  the words changes.
- The mouth's `speaking`/`spoken` keep the line's echo guard and barge-in: a
  person talking over the reply stops it (`stop` to TTS) and the words go to
  the owner.

## Owners

### Hermes Agent (`pom-plugin-hermes`)

- Targets: one per profile (`default` included), `delivery: "tool"`,
  `suggested_wake_words` from the profile's own `wake_word.phrase` when set.
  Sent at start and after `create_agent`/`delete_agent`.
- `voice_command` (MCP tool, not listed for models: hidden from the Chat's
  tool list): `send_message` to the profile with an instruction for a short
  spoken answer, keeping a Hermes chat per `conversation`; answers at once.
  The run's watcher, at `run.finished`, sends `tts.say` with the answer; at
  `run.failed`, a short spoken error; at `run.needs_approval`, it says what
  the agent asks and the next follow-up "aprovar"/"negar" (and English) of
  that conversation answers it through `answer_approval`.

### Jarvis (`pom-plugin-jarvis`)

When the Whisper plugin offers the registry (its `rpc.status` says
`voice_hub: 1`), the Jarvis stops opening the microphone and registers one
target (`delivery: "message"`) with its wake words. Its screens receive
`voice.command` and run `Assistant.handle` (routines, the Chat, the Harness)
and it speaks through `tts.say` with its voice. Without the hub it keeps its
own listener, as today. The micro-turn call stays the Jarvis's: it holds a
live line (`voice.hold` with `live: true`) and reads Whisper's `partial`,
`speech` and `utterance` instead of the microphone, then speaks through
`tts.say` (or its own speech while the TTS slot is absent). The orb follows
Whisper's `level`.

## The flow

1. The leading tab's Whisper slot hears "Atlas, como está o deploy?".
2. It transcribes, finds `Atlas` -> `hermes/atlas` and dispatches
   `hermes.voice_command`.
3. Hermes starts if closed, runs the profile `atlas`, answers at once.
4. The run finishes; Hermes sends `tts.say` to `tts`.
5. The leading tab's TTS slot speaks; Whisper hears `speaking`/`spoken` and
   opens Atlas's follow-up window.

## Phases

1. Whisper ear: slot, registry, Voice screen, dispatch and the open line,
   live partials included (porting the Jarvis listener's echo and
   hallucination guards and its `StreamAgreement`). TTS mouth: slot, queue,
   `tts.say` message and tool. Tests with a fake owner. Done on 2026-12-21
   (pom-plugin-whisper.cpp `bff4c92`, pom-plugin-tts `baaf4d2`), except the
   `say` MCP tool: an owner speaks with the `tts.say` message.
2. Hermes as an owner, approvals by voice included. Done on 2026-12-21
   (pom-plugin-hermes `550afa7`): `voice_command` is listed like any tool,
   since POM has no hidden tools; a spoken run raises no POM approval notice,
   the approval is answered by voice.
3. Jarvis on the hub when present, its own listener as the fallback.
4. Hermes's own voice mode (its Webapp, voice notes from messaging platforms)
   on the network's speech: `stt.openai` and `tts.openai` pointed at the
   node's `/v1/audio/*` by `pom_provider.py` when the profile chose none; the
   node's `/v1/audio/speech` learns `response_format: "pcm"`.

Phase 3 done on 2026-12-21 (pom-plugin-jarvis `6aac0f0`, pom-plugin-whisper.cpp
`f6f140b`): the Jarvis reads the ear's `ear` state on `pom-voice` to know it is
listened for; its duplex call keeps its own listener and `claim`s the
microphone from the ear instead of reading the ear's partials, and its own
speech stays (posting `speaking`/`spoken`). Phase 4 done the same day: the node
answers `pcm` and a compressed format as WAV, takes `whisper-1` as any ready
audio model, and `pom_provider.py` points the main profile's `stt`/`tts` at the
node while it chose no provider there.

## Open questions

- A target answering nothing: Whisper says a stock "no answer" after a
  timeout per target, or stays silent?
- Indicators: Whisper's toolbar slot shows which target is listening; is the
  Jarvis orb still wanted when the Jarvis is not installed?

## Out of scope

Listening without a panel tab (a phone, a server microphone), and wake word
detection on device (openWakeWord, sherpa): Whisper transcribes windows as
today.
