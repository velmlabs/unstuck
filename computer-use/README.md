# Computer use

The engine that lets an agent use a desktop the way a person does, asking before anything others will see. `core/` builds `plan6`, which plans, decides and keeps the safety rules; `plan6 --config <file> host` speaks the protocol in [docs/unstuck-desktop.md](docs/unstuck-desktop.md). `desktop/driver/` builds `plan6-desktop`, which reads and controls Linux (X11), macOS and Windows; ship both programs in the same folder. Start with [examples/README.md](examples/README.md). This is a Cargo workspace of its own: `cargo test --locked` (on Linux, install `libxkbcommon-dev` first).

Licensed under [Apache-2.0](../LICENSE-APACHE). Copied from Plan6 at `ddf386d1860d6e9e7edd806d721452450a4f76d3`.
