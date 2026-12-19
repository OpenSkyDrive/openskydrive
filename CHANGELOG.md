# Changelog

All notable changes to OpenSkyDrive are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Each pull request adds its line under **Unreleased**. A release renames that section to
the version and date.

## [Unreleased]

### Added
- **Live Video (WebRTC):** a menu bar switch, off by default (`--live-video` at start). On,
  GPT-Live sessions run over WebRTC: the microphone goes as Opus, the screen as H.264
  video two frames a second, and the voice comes back as Opus, while a sideband WebSocket
  attached to the same session carries every event and command, pictures included. The
  voice model then sees the screen: it answers questions about it and follows videos
  itself, and still hands everything that needs the mouse or keyboard to the backend,
  which keeps its sharp screenshots. It costs $0.07 a minute instead of $0.05, and each
  new session bills 15 seconds while it starts. Off, everything works as before. (#102)
- **Watching with spoken updates:** `watch SECONDS` (1 to 20) takes a picture every 2
  seconds and returns them all with the result, oldest first, for a video or anything that
  moves; it stops early when the person speaks, pauses or interrupts. With GPT-Live the
  backend watches in steps of 6 seconds and starts each step with `say TEXT`, which the
  voice model says aloud at once, so the person hears what happens while it watches. (#102)
- **GPT-Live engine, now the default:** `gpt-live-1.2` holds the conversation and hands work
  on the screen to a Responses model (`--backend-model`, `gpt-6.3-astra`), which drives the
  same `act` tool and gets a picture with each result (`osd-engine/src/gpt_live.rs`). The
  realtime engine stays available with `--model gpt-realtime-2.1`. Pausing closes a GPT-Live
  session, billed by the minute, and `--idle-minutes` (5) pauses after a quiet spell. The
  menu's cost counts GPT-Live minutes and backend tokens. (#102)
- **Language and voice in the menu bar:** Language switches between English and Italian
  at once, for both what is heard and what is said; Voice picks one of the ten realtime
  voices for the current language (`marin` in English and `alloy` in Italian at first).
  Both are remembered, and `--language` and `--voice` set them at start. (#102)
- **Cost so far:** the menu shows what the API use has cost since the app started,
  estimated from the tokens each answer reports and OpenAI's list prices. (#102)
- **Named grids:** `grid board X1,Y1 X2,Y2 8x8 [flipped]` names a chess board or tile
  game once; its cells are then positions (`drag board:e2 board:e4`) and
  `wait until changed board` watches it, so a game needs no lookup per move.
- **Waiting for the screen:** `wait until still`, `wait until changed` (all of it, or one
  part) and `wait for "TEXT"` let a chain of steps go on as soon as a page has loaded or a
  text shows, instead of a fixed `sleep` and a new call. A change or a text that does not
  come in time stops the rest of the chain.

### Changed
- **Live settings in the menu bar** (with GPT-Live): Video Frame Rate (2, 4 or 6 pictures
  a second, 4 by default, applied at once), Reactivity (`speech_eagerness`: low, medium or
  high, medium by default) and Standby After Silence (off, 10, 30 or 60 s, 30 by default,
  over WebRTC only: the session waits on standby at $0.02 a minute and wakes when the
  person speaks). The last two start a new session, since the service takes them only at
  the start. The video bitrate rises to 2.5 Mbit/s for the higher frame rates. (#102)
- **A new cursor:** a compact dark blue pointer with rounded corners, a slightly hollow
  back edge and a blue glow, in place of the two-facet wing; the tip stays slightly
  pointed, at the same hot spot, and every motion and mood is unchanged. (#102)
- **Reasoning effort in the menu:** Backend Model offers GPT-6.3 Astra and GPT-6 Luna with
  a slider below for the reasoning effort (low to max). Both apply at once, through
  `session.update`, without a new session; `--backend-model` takes `MODEL:EFFORT`. (#102)
- **GPT-6.3 Astra instead of GPT-6 Luna for the GPT-Live backend.** It costs about 80
  times as much per token ($8 in, $40 out per million); the menu's cost now also counts
  cache writes, which Astra bills at $10 per million. Finding things by description
  (`--locator-model`) stays on GPT-6 Luna, which is cheap and exact enough for it. (#102)
- **Backend Model in the menu bar** (with GPT-Live): GPT-6.3 Astra or GPT-6 Luna. The
  choice is remembered, and a new session starts with it at the next quiet moment, the
  recent conversation carried over. `--backend-model` still sets it at start.
- **Escape twice pauses:** it stops what the assistant is doing as before, and also stops
  listening and looking until it is pressed twice again; the cursor hides meanwhile. The
  menu's Stop line became Pause Listening / Resume Listening. (#102)
- **Words in Italian count as speech:** while the assistant is busy, a transcript with
  accented letters is no longer taken for noise. (#102)
- **A livelier cursor:** at rest the wing hovers, breathes and drifts a little. A long
  flight pulls back before it takes off, stretches along its path, flies a touch past
  the target and settles on it, leaving a glowing trail. A click presses the wing flat
  and lets it spring back, with a second ring following the first. With "Reduce motion"
  turned on in macOS, all of this is left out (#83).
- **Cursor moods that follow the voice:** one mood's signs now fade into the next. While
  listening the ring and the wing swell with the person's voice, and while speaking the
  waves swell with the assistant's. The thinking orbit has a comet tail, and an arc around
  the wing can show how many steps of a task are done (#84).
- **A clearer wing and a cursor tour:** a dark rim round the wing keeps it readable on
  white pages. `cursor-demo --tour` plays every motion and mood with its name, and
  `--frames DIR` records the tour as frames of the overlay alone (nothing from the screen
  behind it), ready to turn into a GIF. `--idle SECONDS` holds the cursor at rest for
  measuring its cost (#85).

### Fixed
- **Audio:** a speaker that reports a rate of 0 no longer loses queued speech, the
  playback queue can no longer grow past its limit, and the audio clocks use exact integer
  math with no overflow (#53, #54, #66, #68, #76, thanks @GDemay).
- **Wake word:** `en_US` and `en-US` count as one language, so the system language is not
  tried twice. A push-to-talk wake can no longer pass on audio from before the last sleep,
  and a held talk key no longer carries over a sleep (#55, #56, #67, thanks @GDemay).
- **Pointer and input:** distances or offsets that are not a number, negative or huge can
  no longer break pointer movement, and `sleep` stops as soon as its batch is cancelled
  (#58, #78, #80, thanks @GDemay).
- **Commands:** colours like `#+1+2+3`, and `find` lines with empty, too many or
  coordinate-only targets, are refused when the line is read (#59, #77, thanks @GDemay).
- **Sessions:** a batch from an interrupted turn no longer marks a reply as expected, an
  empty model name or a malformed key is refused before any request, and a very long
  session limit can no longer overflow (#57, #61, #65, #70, thanks @GDemay).
- **Paths and sizes:** an empty or relative home folder can no longer put the log folder
  or the app lookup in a relative place, and a huge picture width, a display that reports
  no size or a zoom on a picture with no valid size no longer misbehave (#52, #74, #75,
  #79, thanks @GDemay).
**The wake word says why it cannot hear:** with Dictation turned off, macOS refuses every recognition. The session now ends with a message saying to turn Dictation on (or, with `--talk-key`, carries on with the talk key only) instead of retrying silently, and a recogniser that keeps failing is retried less and less often, with the reason in the session log (#82).

### Security
- **API keys stay out of the session log** when the service reports an error in the middle
  of a session (#51, thanks @GDemay).
- **Protected apps,** such as password managers, are recognised whatever the letter case of
  their bundle identifier (#64, thanks @GDemay).

### Internal
- **A task record for long tasks:** the app, not the model's memory, keeps each task's
  goal, plan steps, latest notes, repeat rule, limits (30 minutes active, 300 calls, 3
  failures in a row) and state, and gives a card of at most 600 characters that always
  shows the step being worked on. Text from the model is cleaned of control and
  invisible characters. Not used yet; the plan, step and finish functions come next
  (#87).
- **Scenario tests for the live session:** the conductor runs on scripted model events
  and checks what reaches the worker and the model, what is let go and how the session
  ends, with no screen, microphone, network or keyboard. 26 scenarios cover every stop
  path, turns, pauses, renewal and the exit modes; they run with the other tests in CI.
  The conductor now returns how the session ended instead of exiting the process itself
  (#86).
- **Fewer copies on hot paths:** interface text, wake spelling, fresh words, audio deltas,
  same-rate resampling and line endings no longer copy or allocate needlessly (#62, #63,
  #69, #71, #72, #73, thanks @GDemay).
- **`bundle.sh`** respects `CARGO_TARGET_DIR` and refuses unknown build profiles (#60,
  thanks @GDemay).

## [0.1.0] - 2026-12-19

The first release: a voice assistant that shares your Mac. It sees the screen, talks with
you, and works the mouse and keyboard to do what you ask.

### Thanks
- **@joeVenner**, for building OpenSkyDrive and bringing it to this first release.
- **@GDemay**, for fifteen fixes in the first days of the project (#25 to #29, #37 to #46),
  which made the input, the connection, the audio, the wake word, the installer and the
  logs sturdier. Thank you for finding them, and for the careful tests with each one.

### Added
- **Live voice session** (`start`): talks with you, sees the screen, and works the
  mouse and keyboard to do what you ask. It draws on a see-through overlay, and you can
  interrupt it by speaking or by pressing Escape twice (#1).
- **Precise aiming:** `find` asks a vision model for exact positions (#2), and
  `click on`, `move on` and `drag on` aim at a description in the same call (#6).
- **Screen recordings that show the drawings:** `--record` (#2).
- **The agent cursor:** the wing mark flies to where it acts, with a mood for listening,
  thinking, looking and speaking. Turn it off with `--no-cursor` or from the menu
  (#7).
- **Rows of keys in one line:** `press down left x10`, for games and repeated keys
  (#8).
- **First-run setup:** dialogs ask for the API key and permissions; one-line installer;
  release download (#10).
- **`window`:** maximise, minimise, close, or move the front window to the left or right
  half (#12).
- **Click-miss note:** the model is told when a click left the screen unchanged (#13).
- **Update notice:** the menu shows when a newer version exists. Turn it off with
  `--no-update-check` (#15).
- **Wake word:** `--wake-word` keeps the assistant asleep until it hears "hey sky" (or
  `--wake-phrase`). Speech is recognised on this Mac, nothing is sent while it sleeps,
  and the words said just before the name go with the request. It goes back to sleep
  after 20 quiet seconds or "go to sleep" (#23, built on #17, #18, #20, #21).
- **Push-to-talk:** with `--wake-word --talk-key`, holding the right Option key wakes the
  assistant without saying its name (#24).

### Changed
- **The result picture waits for a still screen** instead of a fixed delay (#11).
- **Aiming rules** tell the model not to guess positions (#3).

### Fixed
- **Protected windows:** pointer input that would land on a protected app's window is
  refused (#14).
- **Audio device changes:** audio restarts when the microphone or speaker changes, for
  example when AirPods connect (#16).
- **Stuck inputs:** keys, modifiers and mouse buttons whose release failed are retried
  instead of left down (#25, thanks @GDemay).
- **Stalled connections:** a connection that stops sending or closing now times out
  instead of freezing the session (#26, thanks @GDemay).
- **Lookup answers:** only the model's answer text is read, and stray braces no longer
  break it (#27, thanks @GDemay).
- **"Go to sleep" across a pause:** the phrase is now heard after a key wake even when
  said in two parts (#28, thanks @GDemay).
- **Install and release scripts:** the installer no longer skips the permission reset after an
  update, release signatures carry the secure timestamp notarisation needs, and the release
  workflow's checkout is pinned to a commit (#30).
- **A cancelled click or drag** no longer presses the mouse button down (#38, thanks @GDemay).
- **No unwanted reply after an error:** a reply owed to the person is cleared once an error
  sends it, so a later cancel does not start another one (#39, thanks @GDemay).
- **Safer updates:** the installer copies the new app in full before replacing the old one,
  and puts the old one back if the swap fails (#40, thanks @GDemay).
- **No crash on odd screen sizes:** the screen-change check guards its size arithmetic
  against overflow (#41, thanks @GDemay).
- **Window commands cannot hang on a frozen app:** they use the same Accessibility timeout
  as `inspect` (#42, thanks @GDemay).
- **Wake word restarts:** callbacks from the recognition being replaced are ignored, so
  they cannot pass for the new one (#43, thanks @GDemay).
- **Microphone check before audio is connected:** a missing or invalid microphone rate is
  caught before the voice output is wired up (#44, thanks @GDemay).
- **Emoji in typed text:** a broken surrogate before an emoji no longer loses the emoji
  (#45, thanks @GDemay).
- **Restricted API keys:** a key that may not list models is no longer called wrong at
  setup; only an answer naming the key as invalid refuses it (#32).
- **Commands that meant something else:** `press down 3` is refused instead of pressing
  down and then the 3 key (the count needs its x: `press down x3`), and `click on 640,400`
  is refused instead of sending the picture away to look for the text "640,400" (#33).
- **Aiming by description:** a click after a `find` in the same call is refused instead of
  landing on a guess (drawings may still follow it); a pause of more than half a second
  after a lookup drops the positions it found; refusals turn lookups off only when they
  come in a row; and a picture is not sent once the person has spoken (#34).
- **Opened from Finder, the app no longer vanishes when the session fails:** a dialog says
  why (no connection, a key without Realtime access, the display changed), and Reopen in
  the permissions dialog keeps the start options (#35).
- **The session log survives a clock change:** cleaning up old logs never removes the one
  just opened, even when the clock went back (#46, thanks @GDemay).

### Security
- **No typed text in `run` failure logs:** the text of a failed command is no longer
  logged (#29, thanks @GDemay).
- **Fewer private details in the session log:** descriptions in `find` and `click on`
  lines, the lookup results, failure reasons and unknown commands are logged by length,
  and a refused key is no longer quoted from the lookup service (#34).
- **`run` checks for a protected app before every key of a row,** as `start` does, so a
  password manager that comes to the front partway through gets none of the remaining
  keys (#36).

### Internal
- **Groundwork for the wake word, not switched on yet:** a sound-alike phrase matcher
  (#17), a cache of the words heard around the phrase (#18), on-device speech
  recognition (#20), and the asleep and awake states (#21).
- **Readme demo:** GIFs and a demo video (#5, #9).
- **Automatic labels:** pull requests are labelled by the area they change and by the kind
  of change in their title, from forks too (#22, #49).
- **The wake-word thread** no longer keeps its listener alive for good, and stops once it
  is gone (#37, thanks @GDemay).

[Unreleased]: https://github.com/OpenSkyDrive/openskydrive/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/OpenSkyDrive/openskydrive/releases/tag/v0.1.0
