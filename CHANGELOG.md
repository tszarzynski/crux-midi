# Changelog

## 0.2.0

The shell only moves packets: framing, merging and pacing are the crate's.

- `wire`: `split` MIDI 1.0 bytes into whole messages; `to_ump` and `Reassembler` for shells whose OS speaks Universal MIDI Packets (`Wire::Ump`, Apple's CoreMIDI); `Wire::Midi1` for the rest.
- `Connection::Words`: a UMP shell delivers raw words, and `Connections` reassembles them (a SysEx across packets) into the same `Notice::Bytes`.
- `Connections::send(device, messages)`: queued per link, a newer `MidiMessage` with the same `key` replacing one still waiting (in its place, or last after a message without a key), and paced with `Connections::pace(gap)` using crux_time's `notify_after`; the app hands `Paced` back to `Connections::paced`. Unpaced, everything goes at once. A lost link drops what waits.
- `TransmitMidi { device_id, data }` replaces `SendMidi`: one message in the shell's wire, sent now as it is. `effects::transmit` sends one directly. Breaking for shells and for `send`'s callers.
- Depends on crux_time, from the same pinned crux.

## 0.1.1

- `Connections::toggle` and `forget` take `impl Into<String>`, as the effects do.

## 0.1.0

- First version, extracted from chord-detector: MIDI effects, `Connections`, and `SendMidi` for output.
- `Connections::auto_connect_only`: connect only the devices the app wants by themselves (from go-voices).
- `Connections::status` is the `MidiError` itself, for the app to word, rather than a message.
