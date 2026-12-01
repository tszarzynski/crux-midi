# crux-midi

MIDI devices for [Crux](https://github.com/redbadger/crux) apps: the shell does the I/O, and the core decides what to connect.

- `wire`: whole messages from MIDI 1.0 bytes, and Universal MIDI Packets for shells whose OS speaks them (Apple's CoreMIDI): `to_ump`, and a `Reassembler` for what arrives.
- `effects`: the operations a shell performs. It lists MIDI devices (`WatchDevices`), connects to them (`ConnectMidi`, a stream of `Connected`, `Bytes`, then `Failed` or `Lost`), disconnects and forgets them, scans for Bluetooth LE MIDI (`ScanBluetooth`, or `OpenBluetoothSettings` where the system pairs), and transmits one message at a time (`TransmitMidi`), in the shell's wire.
- `Connections`: the part of your model that decides what to connect. It connects every listed device (or only those `auto_connect_only` accepts), except those the user disconnected or that failed to connect, and reconnects after a dropped link. Why the last connection or scan failed is kept as a `MidiError` (`status()`) for your app to word; its `Display` gives plain English if that's enough. Attempt numbers make it ignore late news from connections and scans it gave up on, and it stops scanning once something connects. It also sends: `send(device, messages)` queues each link's messages, a newer one with the same `key` replacing one still waiting, and with `pace(gap)` sends one per gap, for devices that drop messages sent faster (it asks for crux_time's `NotifyAfter`; hand its `Paced` back to `paced`). With `set_wire(Wire::Ump)` it encodes for a UMP shell and reassembles the words it delivers.

Your app keeps a `Connections` in its model, wraps `MidiEvent` in one of its own events, and acts on the `Notice`s it gets back (`Connected`, `Bytes`, `Released`):

```rust,ignore
Event::Midi(event) => {
    let Update { command, changed, notices } = model.midi.update(event);
    for notice in notices { /* feed bytes, release notes, send a program change … */ }
    if changed { command.and(render()) } else { command }
}
```

`no_std` with `alloc` (`default-features = false`).

## Using it

It isn't on crates.io yet: it needs Crux's `no_std` work (redbadger/crux#627), pinned from git. Depend on it from git, with the same `crux_core` pin:

```toml
crux_midi = { package = "crux-midi", git = "https://github.com/tszarzynski/crux-midi", tag = "v0.1.1", default-features = false }
```

## Checks

```sh
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
cargo build --no-default-features --features crux_core/critical-section --target thumbv7em-none-eabihf   # stays no_std
```

## Licence

MIT OR Apache-2.0.
