# Build prompt for Claude Code

Copy the kickoff folder into a new repo first:

```sh
cp -R kickoff ~/code/carplay-pi3 && cd ~/code/carplay-pi3
git init && git add . && git commit -m "Kickoff: spec, stack decision, starter workspace"
claude
```

Then paste everything below the line into Claude Code.

---

You're working on a Rust CarPlay head unit for a Raspberry Pi 3 that drives a Carlinkit CPC200-CCPA USB dongle. Before you change anything, read SPEC.md, CLAUDE.md, docs/STACK_DECISION.md and docs/PROTOCOL.md. They are the source of truth for goals, rules and protocol facts.

The starter workspace already builds and its tests pass. Confirm that first with `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`, and tell me if either fails before going further.

Your job is milestone M1 only, "talk to the dongle", as SPEC.md describes it. Keep the existing crate layout. Do not start M2 or later.

1. Read the protocol references named in docs/PROTOCOL.md (pycarplay's protocol.py and link.py, and FastCarPlay's source for the boot sequence). Write down in PROTOCOL.md exactly which files the host sends with SendFile at startup, their paths and contents, and where each fact came from. Note anything the sources disagree on.
2. In carlink-proto, add encode or parse for every message M1 needs that isn't there yet: SendFile, Heartbeat, Plugged, Unplugged, CarPlay, SoftwareVersion, and a generic `Message` enum that parses any frame and keeps unknown types as raw bytes. Add a test for each. Keep the crate free of I/O.
3. In carlink-usb, open the dongle, claim its interface, find the bulk IN and OUT endpoints from the descriptors (don't hardcode endpoint numbers), and run a reader thread, a writer thread fed by a channel, and a 2 second heartbeat. Expose a small `Dongle` handle with `send(Message)` and a receiver of parsed messages. Handle the dongle disappearing without panicking.
4. Run the boot sequence: SendFile config, then Open with the width, height and fps from config, then heartbeat.
5. In tools/carlink-dump, log every received message at info level with its type and length, and add `--video <path>` to append the H.264 payload of each VideoData to a file. Add `--capture <path>` to save raw frames so we can make fixtures.
6. Add a replay test that feeds a small hand made byte stream (header split across reads, two messages in one read, an unknown type) through the frame parser.

Rules that matter most here. Don't invent protocol fields; if a source doesn't say, keep raw bytes and record it as unknown in PROTOCOL.md. Don't copy GPL code from FastCarPlay; read it for facts and write our own. Don't add tokio. Don't add dependencies beyond what CLAUDE.md allows without telling me why.

I can't plug a dongle into your sandbox, so you won't be able to test against hardware. Make the code testable without it, and tell me the exact commands to run on the Pi to check M1 (build, deploy, run carlink-dump with the phone plugged in, and what output means success).

When M1 is done, stop. Give me a short summary: what you built, what you couldn't verify, any protocol questions still open, and the commands for my bench test.
