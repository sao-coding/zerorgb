//! End-to-end tests for `plugins/skydimo-serial` against a virtual USB-serial port: identify
//! parsing, declining foreign devices (the port is released), frame bytes, model layouts and the
//! LED positions of the reference unit (SK0134, 71 LEDs).

// Edge coordinates are exactly 0.0 / 1.0 by construction.
#![allow(clippy::float_cmp)]

use mlua::{Function, Lua, Table, Value};
use std::path::{Path, PathBuf};
use zerorgb_core::transport::{SerialBackend, SerialSettings, TransportHandle, TransportInfo};
use zerorgb_core::{
    DeviceDriver, DeviceType, DriverFactory, Error, LightingFrame, OpenedEndpoint, Rgb, ZoneKind,
};
use zerorgb_plugin_host::PluginFactory;
use zerorgb_transport::{VirtualSerialBackend, VirtualSerialHandle};

fn plugin_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins/skydimo-serial")
}

fn factory() -> PluginFactory {
    PluginFactory::from_dir(&plugin_dir()).expect("plugin loads")
}

fn with_protocol<R>(f: impl FnOnce(&Lua, Table) -> mlua::Result<R>) -> R {
    factory()
        .with_script_vm("return require(\"protocol\")", |lua, v| {
            let Value::Table(t) = v else {
                panic!("protocol module must return a table")
            };
            f(lua, t)
        })
        .unwrap_or_else(|e| panic!("{e}"))
}

struct Rig {
    backend: VirtualSerialBackend,
    port: VirtualSerialHandle,
}

fn rig(vid: u16, pid: u16, reply: Option<&[u8]>) -> Rig {
    let backend = VirtualSerialBackend::new();
    let port = backend.add_port("COM10", vid, pid);
    if let Some(r) = reply {
        port.respond_to(b"Moni-A", r);
    }
    Rig { backend, port }
}

fn skydimo(reply: &[u8]) -> Rig {
    rig(0x1A86, 0x7523, Some(reply))
}

fn create(rig: &Rig) -> zerorgb_core::Result<Box<dyn DeviceDriver>> {
    let f = factory();
    let all: Vec<TransportInfo> = rig
        .backend
        .enumerate()
        .unwrap()
        .into_iter()
        .map(TransportInfo::Serial)
        .collect();
    let primary = all.iter().find(|i| f.matches(i)).expect("port matches");
    let plan = f.plan(primary, &all).expect("plan");
    let opened = plan
        .endpoints
        .iter()
        .map(|p| {
            let TransportInfo::Serial(info) = &p.info else {
                panic!("serial only");
            };
            OpenedEndpoint {
                role: p.role.clone(),
                info: p.info.clone(),
                handle: TransportHandle::Serial(rig.backend.open(info, p.serial).unwrap()),
            }
        })
        .collect();
    f.create(opened, &Default::default())
}

fn identity(lua_reply: &str) -> Option<(String, Option<String>)> {
    with_protocol(|lua, p| {
        let f: Function = p.get("parse_identity")?;
        let (model, serial): (Option<String>, Option<String>) =
            f.call(lua.create_string(lua_reply)?)?;
        Ok(model.map(|m| (m, serial)))
    })
}

#[test]
fn identify_reply_parsing() {
    assert_eq!(identity("SK0134\r\n"), Some(("SK0134".into(), None)));
    assert_eq!(identity("SK0134\n"), Some(("SK0134".into(), None)));
    assert_eq!(identity("SK0134"), Some(("SK0134".into(), None)));
    // Model is the first six characters, upper-cased.
    assert_eq!(identity("ska124\r\n"), None, "prefix is case sensitive");
    assert_eq!(identity("SKa124\r\n"), Some(("SKA124".into(), None)));
    // Optional serial id: the bytes after the comma, hex-encoded.
    assert_eq!(
        identity("SK0134,\u{1}\u{ab}Z\r\n").map(|(m, s)| (m, s.unwrap())),
        Some(("SK0134".into(), "01c2ab5a".into())) // U+00AB is two UTF-8 bytes (c2 ab)
    );
    assert_eq!(identity("SK0134,\r\n"), Some(("SK0134".into(), None)));
    // Text after the line ending is ignored.
    assert_eq!(identity("SK0134\r\nOK\r\n"), Some(("SK0134".into(), None)));
    // Not a Skydimo.
    for bad in [
        "",
        "\r\n",
        "OK\r\n",
        "SK",
        "SK01",
        "HELLO WORLD",
        "XSK0134\r\n",
        "SK01 4\r\n",
    ] {
        assert_eq!(identity(bad), None, "{bad:?}");
    }
}

#[test]
fn frame_encoding() {
    with_protocol(|lua, p| {
        let encode: Function = p.get("encode_frame")?;
        let colors = lua.create_buffer([1u8, 2, 3, 4, 5, 6])?;
        let frame: mlua::Buffer = encode.call((2, colors))?;
        assert_eq!(
            frame.to_vec(),
            [0x41, 0x64, 0x61, 0x00, 0, 2, 1, 2, 3, 4, 5, 6]
        );
        // Black frame, and a LED count that needs the high byte.
        let black: mlua::Buffer = encode.call((300, Value::Nil))?;
        let b = black.to_vec();
        assert_eq!(&b[..6], &[0x41, 0x64, 0x61, 0x00, 0x01, 0x2C]);
        assert_eq!(b.len(), 6 + 900);
        assert!(b[6..].iter().all(|v| *v == 0));
        Ok(())
    });
}

#[test]
fn model_table_totals() {
    with_protocol(|_, p| {
        let layout: Function = p.get("layout")?;
        let check = |model: &str, kind: &str, zones: &[u32]| {
            let l: Table = layout.call(model).unwrap();
            assert_eq!(l.get::<String>("layout").unwrap(), kind, "{model}");
            let z: Vec<u32> = l
                .get::<Table>("zones")
                .unwrap()
                .sequence_values()
                .collect::<mlua::Result<_>>()
                .unwrap();
            assert_eq!(z, zones, "{model}");
            assert_eq!(l.get::<u32>("total").unwrap(), zones.iter().sum::<u32>());
            assert!(l.get::<bool>("known").unwrap());
        };
        check("SK0134", "perimeter3", &[15, 41, 15]);
        check("SK0149", "perimeter3", &[19, 69, 19]);
        check("SKA134", "perimeter3", &[21, 51, 21]);
        check("SKB132", "perimeter4", &[25, 44, 25, 44]);
        check("SK0L34", "perimeter4", &[15, 41, 15, 41]);
        check("SK0F01", "sides2", &[29, 29]);
        check("SK0N02", "strip1", &[1024]);
        check("SK0801", "strip1", &[2]);
        let unknown: Table = layout.call("SKZZ99")?;
        assert!(!unknown.get::<bool>("known")?);
        assert_eq!(unknown.get::<u32>("total")?, 60);
        Ok(())
    });
}

#[test]
fn reference_unit_probe_and_positions() {
    let rig = skydimo(b"SK0134\r\n");
    let drv = create(&rig).expect("driver");
    let info = drv.info();
    assert_eq!(info.name, "Skydimo SK0134");
    assert_eq!(info.device_type, Some(DeviceType::LedStrip));
    assert_eq!(info.max_fps, 30);
    assert_eq!(info.zones.len(), 1);
    let z = &info.zones[0];
    assert_eq!((z.led_count, z.kind), (71, ZoneKind::Linear));
    let pos = z.positions.as_ref().expect("positions");
    assert_eq!(pos.len(), 71);
    assert!(pos.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
    // First LED: bottom right. LED 15: top right. LED 56: top left. Last: bottom left.
    assert!(pos[0][0] == 1.0 && pos[0][1] > 0.95, "{:?}", pos[0]);
    assert!(pos[14][0] == 1.0 && pos[14][1] < 0.05, "{:?}", pos[14]);
    assert!(pos[15][1] == 0.0 && pos[15][0] > 0.95, "{:?}", pos[15]);
    assert!(pos[55][1] == 0.0 && pos[55][0] < 0.05, "{:?}", pos[55]);
    assert!(pos[56][0] == 0.0 && pos[56][1] < 0.1, "{:?}", pos[56]);
    assert!(pos[70][0] == 0.0 && pos[70][1] > 0.9, "{:?}", pos[70]);
    // Right side climbs, top runs right to left, left side descends.
    assert!(pos[0][1] > pos[14][1] && pos[15][0] > pos[55][0] && pos[56][1] < pos[70][1]);
    // Opened with the manifest's line settings.
    assert_eq!(
        rig.port.opened_with(),
        Some(SerialSettings {
            baud_rate: 115_200,
            timeout_ms: 100
        })
    );
    // The identify exchange is the only traffic in probe.
    assert_eq!(rig.port.writes(), vec![b"Moni-A".to_vec()]);
}

#[test]
fn perimeter4_and_sides_positions() {
    let rig = skydimo(b"SK0L34\r\n");
    let drv = create(&rig).unwrap();
    let z = &drv.info().zones[0];
    assert_eq!(z.led_count, 112);
    let pos = z.positions.as_ref().unwrap();
    // Z4 is the bottom edge, left to right: y = 1, x increasing, ending near the bottom right.
    assert!(pos[71..].iter().all(|p| p[1] == 1.0));
    assert!(pos[71][0] < 0.05 && pos[111][0] > 0.95);

    let rig = skydimo(b"SK0201\r\n");
    let drv = create(&rig).unwrap();
    let z = &drv.info().zones[0];
    assert_eq!(z.led_count, 40);
    let pos = z.positions.as_ref().unwrap();
    // Z1 left side bottom to top, Z2 right side top to bottom.
    assert!(pos[..20].iter().all(|p| p[0] == 0.0) && pos[0][1] > pos[19][1]);
    assert!(pos[20..].iter().all(|p| p[0] == 1.0) && pos[20][1] < pos[39][1]);
}

#[test]
fn strip_and_unknown_models_have_no_positions() {
    let rig = skydimo(b"SK0K01\r\n");
    let drv = create(&rig).unwrap();
    assert_eq!(drv.info().zones[0].led_count, 120);
    assert!(drv.info().zones[0].positions.is_none());

    let rig = skydimo(b"SKQQ77,\x01\x02\r\n");
    let drv = create(&rig).unwrap();
    assert_eq!(drv.info().name, "Skydimo SKQQ77");
    assert_eq!(drv.info().zones[0].led_count, 60);
    assert!(drv.info().zones[0].positions.is_none());

    // A very long strip is limited by the serial link, not by the 30 fps cap.
    let rig = skydimo(b"SK0N02\r\n");
    let drv = create(&rig).unwrap();
    assert_eq!(drv.info().zones[0].led_count, 1024);
    assert!(drv.info().max_fps < 5);
}

#[test]
fn foreign_ports_are_declined_and_released() {
    for reply in [
        Some(&b"HELLO\r\n"[..]),
        Some(&b"\x00\x01\x02"[..]),
        Some(&b"SK\r\n"[..]),
        None,
    ] {
        let rig = rig(0x1A86, 0x7523, reply);
        let err = create(&rig).err().expect("declined");
        assert!(matches!(err, Error::Unsupported(_)), "{reply:?}: {err}");
        assert!(!rig.port.is_open(), "port must be released: {reply:?}");
        // The host may ask again later.
        assert!(rig
            .backend
            .open(
                &rig.backend.enumerate().unwrap()[0],
                SerialSettings::default()
            )
            .is_ok());
    }
}

#[test]
fn only_the_ch340_ids_match() {
    let f = factory();
    let r = rig(0x1A86, 0x7523, None);
    let infos = r.backend.enumerate().unwrap();
    assert!(f.matches(&TransportInfo::Serial(infos[0].clone())));
    let other = rig(0x0403, 0x6001, None); // FTDI
    let infos = other.backend.enumerate().unwrap();
    assert!(!f.matches(&TransportInfo::Serial(infos[0].clone())));
    // The plan carries the manifest's line settings.
    let all = vec![TransportInfo::Serial(
        r.backend.enumerate().unwrap().remove(0),
    )];
    let plan = f.plan(&all[0], &all).unwrap();
    assert_eq!(plan.endpoints[0].serial.baud_rate, 115_200);
}

#[test]
fn render_writes_one_frame_and_shutdown_goes_black() {
    let rig = skydimo(b"SK0134\r\n");
    let mut drv = create(&rig).unwrap();
    let mut frame = LightingFrame::default();
    let colors: Vec<Rgb> = (0..71)
        .map(|i| Rgb::new(i as u8, 255 - i as u8, 7))
        .collect();
    frame.zones.insert("leds".into(), colors.clone());
    drv.render(&frame).unwrap();
    let writes = rig.port.writes();
    let last = writes.last().unwrap();
    assert_eq!(last.len(), 6 + 71 * 3);
    assert_eq!(&last[..6], &[0x41, 0x64, 0x61, 0x00, 0x00, 71]);
    for (i, c) in colors.iter().enumerate() {
        assert_eq!(&last[6 + i * 3..9 + i * 3], &[c.r, c.g, c.b], "LED {i}");
    }
    drv.shutdown();
    let writes = rig.port.writes();
    let last = writes.last().unwrap();
    assert_eq!(&last[..6], &[0x41, 0x64, 0x61, 0x00, 0x00, 71]);
    assert_eq!(last.len(), 6 + 71 * 3);
    assert!(last[6..].iter().all(|v| *v == 0));
}

#[test]
fn unplugged_port_reports_disconnect() {
    let rig = skydimo(b"SK0134\r\n");
    let mut drv = create(&rig).unwrap();
    rig.port.unplug();
    let mut frame = LightingFrame::default();
    frame.zones.insert("leds".into(), vec![Rgb::WHITE; 71]);
    assert!(matches!(drv.render(&frame), Err(Error::Disconnected)));
}

#[test]
fn keepalive_decision() {
    with_protocol(|_, p| {
        let due: Function = p.get("keepalive_due")?;
        let ms: f64 = p.get("KEEPALIVE_MS")?;
        assert!(
            !due.call::<bool>((1000.0, Value::Nil))?,
            "nothing rendered yet"
        );
        assert!(!due.call::<bool>((1000.0, 1000.0 - ms + 1.0))?);
        assert!(due.call::<bool>((1000.0, 1000.0 - ms))?);
        Ok(())
    });
}

#[test]
fn tick_rewrites_a_static_frame_so_the_strip_stays_lit() {
    let rig = skydimo(b"SK0134\r\n");
    let mut drv = create(&rig).unwrap();
    let before = rig.port.writes().len();
    // Nothing rendered yet: nothing to repeat.
    drv.tick().unwrap();
    assert_eq!(rig.port.writes().len(), before);
    let mut frame = LightingFrame::default();
    frame
        .zones
        .insert("leds".into(), vec![Rgb::new(255, 0, 0); 71]);
    drv.render(&frame).unwrap();
    // Right after a frame there is no repeat.
    drv.tick().unwrap();
    assert_eq!(rig.port.writes().len(), before + 1);
    std::thread::sleep(std::time::Duration::from_millis(600));
    drv.tick().unwrap();
    let writes = rig.port.writes();
    assert_eq!(writes.len(), before + 2, "the frame is sent again");
    assert_eq!(writes[before], writes[before + 1]);
    assert_eq!(&writes[before + 1][6..9], &[255, 0, 0]);
}
