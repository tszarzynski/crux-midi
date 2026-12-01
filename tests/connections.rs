//! `Connections` in a minimal app: what it reports to the app, and sending.

use core::time::Duration;

use crux_core::{Command, Request, macros::effect, render::RenderOperation};
use crux_midi::{
    Connections, MidiEvent, Notice, Paced,
    effects::{
        ConnectMidi, Connection, DisconnectMidi, ForgetDevice, MidiDevice, MidiDevices, MidiError,
        MidiMessage, OpenBluetoothSettings, ScanBluetooth, ScanEvent, StopBluetoothScan,
        TransmitMidi, Transport, WatchDevices,
    },
    wire::{Wire, WireData, to_ump},
};
use crux_time::operation::{ClearTimer, NotifyAfter};

#[effect]
#[derive(Debug)]
enum Effect {
    Render(RenderOperation),
    WatchDevices(WatchDevices),
    ConnectMidi(ConnectMidi),
    DisconnectMidi(DisconnectMidi),
    ForgetDevice(ForgetDevice),
    ScanBluetooth(ScanBluetooth),
    StopBluetoothScan(StopBluetoothScan),
    OpenBluetoothSettings(OpenBluetoothSettings),
    TransmitMidi(TransmitMidi),
    NotifyAfter(NotifyAfter),
    ClearTimer(ClearTimer),
}

/// The app's events: here, only what `Connections` sends itself.
#[derive(Debug)]
#[expect(dead_code, reason = "the tests drive `Connections` directly")]
enum Event {
    Midi(MidiEvent),
    Paced(Paced),
}

impl From<MidiEvent> for Event {
    fn from(event: MidiEvent) -> Self {
        Self::Midi(event)
    }
}

impl From<Paced> for Event {
    fn from(paced: Paced) -> Self {
        Self::Paced(paced)
    }
}

/// Listed and connected.
fn connected(midi: &mut Connections) {
    let _request = listed(midi);
    let _ = midi.update::<Effect, Event>(MidiEvent::Link {
        device_id: "1".into(),
        attempt: 1,
        item: Connection::Connected,
    });
}

/// What a command transmits, and whether it then waits out a gap.
fn transmitted(mut command: Command<Effect, Event>) -> (Vec<WireData>, bool) {
    let mut data = Vec::new();
    let mut waits = false;
    for effect in command.effects() {
        match effect {
            Effect::TransmitMidi(request) => data.push(request.operation.data),
            Effect::NotifyAfter(_) => waits = true,
            _ => {}
        }
    }
    (data, waits)
}

fn keyed(value: u8) -> MidiMessage {
    MidiMessage {
        bytes: vec![0xB0, 7, value],
        key: Some(vec![7]),
    }
}

fn keyboard() -> MidiDevice {
    MidiDevice {
        id: "1".into(),
        name: "GO:KEYS MIDI".into(),
        transport: Transport::Bluetooth,
    }
}

/// Lists the keyboard and returns the connect request it triggers.
fn listed(midi: &mut Connections) -> Request<ConnectMidi> {
    let _ = midi.start::<Effect, Event>(false);
    let mut update =
        midi.update::<Effect, Event>(MidiEvent::Devices(MidiDevices(vec![keyboard()])));
    assert!(update.changed);
    let Some(Effect::ConnectMidi(request)) = update.command.effects().next() else {
        panic!("a listed device is connected");
    };
    request
}

#[test]
fn reports_a_connection_and_its_bytes() {
    let mut midi = Connections::default();
    let _request = listed(&mut midi);
    assert_eq!(midi.connected().count(), 0);

    // What the connect command turns the shell's items into.
    let attempt_event = |item| MidiEvent::Link {
        device_id: "1".into(),
        attempt: 1,
        item,
    };

    let update = midi.update::<Effect, Event>(attempt_event(Connection::Connected));
    assert_eq!(update.notices, [Notice::Connected("1".into())]);
    assert_eq!(midi.connected().collect::<Vec<_>>(), ["1"]);

    let update = midi.update::<Effect, Event>(attempt_event(Connection::Bytes(vec![0x90, 60, 1])));
    assert!(!update.changed, "bytes are the app's to judge");
    assert_eq!(
        update.notices,
        [Notice::Bytes {
            device_id: "1".into(),
            bytes: vec![0x90, 60, 1]
        }]
    );

    let update = midi.update::<Effect, Event>(attempt_event(Connection::Lost));
    assert_eq!(update.notices, [Notice::Released("1".into())]);
}

#[test]
fn toggling_off_releases_the_device() {
    let mut midi = Connections::default();
    let _request = listed(&mut midi);
    let mut update = midi.toggle::<Effect, Event>("1");
    assert_eq!(update.notices, [Notice::Released("1".into())]);
    assert!(matches!(
        update.command.effects().next(),
        Some(Effect::DisconnectMidi(_))
    ));
}

#[test]
fn unpaced_messages_go_at_once() {
    let mut midi = Connections::default();
    connected(&mut midi);
    let messages = [MidiMessage::from(vec![0xC0, 4]), keyed(100)];
    let (data, waits) = transmitted(midi.send("1", messages));
    assert_eq!(
        data,
        [
            WireData::Midi1(vec![0xC0, 4]),
            WireData::Midi1(vec![0xB0, 7, 100])
        ]
    );
    assert!(!waits);
    // Not to a device that isn't connected.
    let (data, _) = transmitted(midi.send("2", [keyed(1)]));
    assert_eq!(data, []);
}

#[test]
fn paced_messages_go_one_a_gap_the_newest_for_a_key_kept() {
    let mut midi = Connections::default();
    midi.pace(Duration::from_millis(10));
    connected(&mut midi);
    let first = MidiMessage::from(vec![0xC0, 4]);
    let (data, waits) = transmitted(midi.send("1", [first, keyed(1)]));
    assert_eq!(data, [WireData::Midi1(vec![0xC0, 4])]);
    assert!(waits, "then waits out the gap");
    // Newer values while it waits: only the last goes.
    let (data, _) = transmitted(midi.send("1", [keyed(2), keyed(3)]));
    assert!(data.is_empty(), "still waiting");
    let (data, waits) = transmitted(midi.paced(Paced("1".into())));
    assert_eq!(data, [WireData::Midi1(vec![0xB0, 7, 3])]);
    assert!(waits);
    let (data, waits) = transmitted(midi.paced(Paced("1".into())));
    assert!(data.is_empty() && !waits, "nothing left");
}

#[test]
fn a_lost_link_drops_what_waits() {
    let mut midi = Connections::default();
    midi.pace(Duration::from_millis(10));
    connected(&mut midi);
    let _ = transmitted(midi.send("1", [keyed(1), MidiMessage::from(vec![0xC0, 4])]));
    let _ = midi.update::<Effect, Event>(MidiEvent::Link {
        device_id: "1".into(),
        attempt: 1,
        item: Connection::Lost,
    });
    let (data, _) = transmitted(midi.paced(Paced("1".into())));
    assert_eq!(data, []);
}

#[test]
fn a_ump_shell_sends_and_receives_packets() {
    let mut midi = Connections::default();
    midi.set_wire(Wire::Ump);
    connected(&mut midi);
    let sysex = vec![0xF0, 0x41, 0x10, 0x00, 0x00, 0x00, 0x3C, 0x12, 0xF7];
    let (data, _) = transmitted(midi.send("1", [MidiMessage::from(sysex.clone())]));
    assert_eq!(data, [WireData::Ump(to_ump(&sysex))]);
    // Its packets back, in two deliveries: one SysEx.
    let words = to_ump(&sysex);
    let link = |item| MidiEvent::Link {
        device_id: "1".into(),
        attempt: 1,
        item,
    };
    let update = midi.update::<Effect, Event>(link(Connection::Words(words[..2].to_vec())));
    assert!(update.notices.is_empty(), "not whole yet");
    let update = midi.update::<Effect, Event>(link(Connection::Words(words[2..].to_vec())));
    assert_eq!(
        update.notices,
        [Notice::Bytes {
            device_id: "1".into(),
            bytes: sysex
        }]
    );
}

#[test]
fn auto_connects_only_the_devices_the_app_wants() {
    let mut midi = Connections::default();
    midi.auto_connect_only(|device| device.name.starts_with("GO:KEYS"));
    let _ = midi.start::<Effect, Event>(false);
    let other = MidiDevice {
        id: "2".into(),
        name: "P-6 MIDI OUT".into(),
        transport: Transport::Usb,
    };
    let mut update =
        midi.update::<Effect, Event>(MidiEvent::Devices(MidiDevices(vec![other, keyboard()])));
    let connects: Vec<String> = update
        .command
        .effects()
        .filter_map(|effect| match effect {
            Effect::ConnectMidi(request) => Some(request.operation.device_id),
            _ => None,
        })
        .collect();
    assert_eq!(connects, ["1"], "only the keyboard");
    assert_eq!(midi.devices().len(), 2, "the other is still listed");

    // Toggled, it connects all the same.
    let mut update = midi.toggle::<Effect, Event>("2");
    assert!(matches!(
        update.command.effects().next(),
        Some(Effect::ConnectMidi(_))
    ));
}

#[test]
fn keeps_why_a_connection_or_scan_failed_for_the_app_to_word() {
    let mut midi = Connections::default();
    let _request = listed(&mut midi);
    let update = midi.update::<Effect, Event>(MidiEvent::Link {
        device_id: "1".into(),
        attempt: 1,
        item: Connection::Failed(MidiError::NotResponding),
    });
    assert_eq!(update.notices, [Notice::Released("1".into())]);
    assert_eq!(midi.status(), Some(&MidiError::NotResponding));

    midi.dismiss_status();
    assert_eq!(midi.status(), None);

    // A scan the app runs itself.
    let mut midi = Connections::default();
    let _ = midi.start::<Effect, Event>(true);
    let _ = midi.start_scan::<Effect, Event>();
    let _ = midi.update::<Effect, Event>(MidiEvent::Scan {
        attempt: 1,
        item: ScanEvent::Failed(MidiError::BluetoothOff),
    });
    assert_eq!(midi.status(), Some(&MidiError::BluetoothOff));
}
