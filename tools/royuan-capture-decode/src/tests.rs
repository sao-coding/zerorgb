use super::*;

// ---- synthetic capture builders ----------------------------------------------------

fn block(kind: u32, body: &[u8]) -> Vec<u8> {
    let pad = (4 - body.len() % 4) % 4;
    let total = (12 + body.len() + pad) as u32;
    let mut v = Vec::new();
    v.extend_from_slice(&kind.to_le_bytes());
    v.extend_from_slice(&total.to_le_bytes());
    v.extend_from_slice(body);
    v.extend(std::iter::repeat_n(0, pad));
    v.extend_from_slice(&total.to_le_bytes());
    v
}

fn pcapng(packets: &[Vec<u8>]) -> Vec<u8> {
    let mut shb = Vec::new();
    shb.extend_from_slice(&0x1A2B3C4Du32.to_le_bytes());
    shb.extend_from_slice(&1u16.to_le_bytes());
    shb.extend_from_slice(&0u16.to_le_bytes());
    shb.extend_from_slice(&(-1i64).to_le_bytes());
    let mut out = block(0x0A0D0D0A, &shb);
    let mut idb = Vec::new();
    idb.extend_from_slice(&249u16.to_le_bytes()); // USBPcap
    idb.extend_from_slice(&0u16.to_le_bytes());
    idb.extend_from_slice(&0xFFFFu32.to_le_bytes());
    out.extend(block(1, &idb));
    for p in packets {
        let mut epb = Vec::new();
        epb.extend_from_slice(&0u32.to_le_bytes());
        epb.extend_from_slice(&0u32.to_le_bytes());
        epb.extend_from_slice(&0u32.to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(&(p.len() as u32).to_le_bytes());
        epb.extend_from_slice(p);
        out.extend(block(6, &epb));
    }
    out
}

/// USBPcap control packet. `to_host` = completion (PDO -> FDO).
fn usbpcap(bus: u16, dev: u16, to_host: bool, stage: u8, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend_from_slice(&28u16.to_le_bytes());
    v.extend_from_slice(&1u64.to_le_bytes()); // irp id
    v.extend_from_slice(&0u32.to_le_bytes()); // status
    v.extend_from_slice(&0x0008u16.to_le_bytes()); // function
    v.push(u8::from(to_host));
    v.extend_from_slice(&bus.to_le_bytes());
    v.extend_from_slice(&dev.to_le_bytes());
    v.push(0x00); // endpoint 0
    v.push(2); // control
    v.extend_from_slice(&(data.len() as u32).to_le_bytes());
    v.push(stage);
    v.extend_from_slice(data);
    v
}

fn setup(value: u16, index: u16, len: u16) -> Vec<u8> {
    let mut v = vec![0x21, 0x09];
    v.extend_from_slice(&value.to_le_bytes());
    v.extend_from_slice(&index.to_le_bytes());
    v.extend_from_slice(&len.to_le_bytes());
    v
}

fn device_descriptor(vid: u16, pid: u16) -> Vec<u8> {
    let mut d = vec![0x12, 0x01, 0x00, 0x02, 0, 0, 0, 64];
    d.extend_from_slice(&vid.to_le_bytes());
    d.extend_from_slice(&pid.to_le_bytes());
    d.extend_from_slice(&[0, 1, 1, 2, 0, 1]);
    d
}

fn legacy_payload(mode: u8, rgb: [u8; 3]) -> Vec<u8> {
    let mut p = vec![0u8; 64];
    p[0] = 0x07;
    p[1] = mode;
    p[2] = 4;
    p[3] = 4;
    p[4] = 0x07;
    p[5..8].copy_from_slice(&rgb);
    p[8] = checksum(Algo::NextPowerOfTwo, &p[..8]);
    p
}

fn userpic_frame(layer: u8, frame: u8, fill: u8) -> Vec<u8> {
    let mut p = vec![0u8; 64];
    p[0] = 0x0C;
    p[1] = layer;
    p[2] = 0xFF;
    p[3] = frame;
    p[4] = 56;
    for b in &mut p[8..] {
        *b = fill;
    }
    p[7] = checksum(Algo::OnesComplement, &p[..7]);
    p
}

/// Setup stage + separate data stage of a SET_REPORT(feature, id 0).
fn set_report(bus: u16, dev: u16, iface: u16, payload: &[u8]) -> Vec<Vec<u8>> {
    vec![
        usbpcap(
            bus,
            dev,
            false,
            0,
            &setup(0x0300, iface, payload.len() as u16),
        ),
        usbpcap(bus, dev, false, 1, payload),
        usbpcap(bus, dev, true, 2, &[]),
    ]
}

fn write_temp(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("royuan-capture-decode-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join(name);
    std::fs::write(&p, bytes).unwrap();
    p
}

fn capture(rgb: [u8; 3], pic_fill: u8) -> Vec<u8> {
    let mut pk: Vec<Vec<u8>> = vec![
        usbpcap(1, 7, true, 1, &device_descriptor(0x3151, 0x4010)),
        usbpcap(1, 9, true, 1, &device_descriptor(0x046D, 0xC52B)),
    ];
    pk.extend(set_report(1, 7, 2, &legacy_payload(0x01, rgb)));
    pk.extend(set_report(1, 7, 1, &legacy_payload(0x02, [1, 2, 3]))); // interface 1: ignored
    pk.extend(set_report(1, 9, 2, &legacy_payload(0x03, [9, 9, 9]))); // other vendor: ignored
    for f in 0..7 {
        pk.extend(set_report(1, 7, 2, &userpic_frame(0, f, pic_fill)));
    }
    // Setup and data in one packet.
    let payload = legacy_payload(0x04, [4, 5, 6]);
    let mut one = setup(0x0300, 2, 64);
    one.extend_from_slice(&payload);
    pk.push(usbpcap(1, 7, false, 0, &one));
    pcapng(&pk)
}

// ---- tests -------------------------------------------------------------------------

#[test]
fn checksum_vectors() {
    // NextPowerOfTwo: sum 402 -> 512 -> 109; OnesComplement: 0xFF - (402 & 0xFF) = 0xFF - 0x92.
    let b = [7u8, 1, 0, 4, 7, 255, 128, 0];
    assert_eq!(checksum(Algo::NextPowerOfTwo, &b), 0x6D);
    assert_eq!(checksum(Algo::OnesComplement, &b), 0x6D);
    // They differ in general: sum 14 -> p 16 -> 1; 0xFF - 14 = 0xF1.
    let b = [7u8, 0, 0, 0, 7, 0, 0, 0];
    assert_eq!(checksum(Algo::NextPowerOfTwo, &b), 0x01);
    assert_eq!(checksum(Algo::OnesComplement, &b), 0xF1);
    assert_eq!(checksum(Algo::NextPowerOfTwo, &[]), 0x00);
}

#[test]
fn decodes_filtered_frames_and_checksums() {
    let path = write_temp("a.pcapng", &capture([0x10, 0x20, 0x00], 0x11));
    let cap = read_capture(&path).unwrap();
    assert_eq!(cap.devices.get(&(1, 7)), Some(&(0x3151, 0x4010)));
    let fr = frames(&cap, &Filter::default());
    // legacy, 7 userpic frames, in-packet variant; interface 1 and the other vendor are dropped.
    assert_eq!(fr.len(), 9);
    assert_eq!(fr[0].vid_pid, Some((0x3151, 0x4010)));
    assert_eq!(
        (fr[0].report_type, fr[0].report_id, fr[0].payload.len()),
        (3, 0, 64)
    );
    assert_eq!(fr[0].command(), Some(0x07));
    assert_eq!(&fr[0].payload[..8], &[7, 1, 4, 4, 7, 0x10, 0x20, 0]);

    let c = checksum_report(&fr[0].payload, false);
    assert!(c.contains(&(Algo::NextPowerOfTwo, 8, true)));
    assert!(c.contains(&(Algo::OnesComplement, 8, false)));
    let c = checksum_report(&fr[1].payload, false);
    assert!(c.contains(&(Algo::OnesComplement, 7, true)));

    // Setup + data in one packet is understood too.
    assert_eq!(fr[8].payload[..4], [7, 4, 4, 4]);

    let text = render_decode(&fr);
    assert!(
        text.contains("cmd 0x07  header(1..8) 01 04 04 07 10 20 00"),
        "{text}"
    );
    assert!(text.contains("checksum OK: NextPowerOfTwo@8"), "{text}");
    assert!(text.contains("OnesComplement@7"), "{text}");
    assert!(
        text.contains("GROUP cmd 0x0c: frames #1..#7 (7 frames)"),
        "{text}"
    );
    assert!(
        text.contains("reassembled data (bytes 8.. of each frame) = 392 bytes"),
        "{text}"
    );
    assert!(
        text.contains("9 frame(s), 1 multi-frame group(s)"),
        "{text}"
    );
}

#[test]
fn vendor_filter_can_be_lifted() {
    let path = write_temp("c.pcapng", &capture([1, 2, 3], 0));
    let cap = read_capture(&path).unwrap();
    let f = Filter {
        any_vendor: true,
        ..Filter::default()
    };
    assert_eq!(frames(&cap, &f).len(), 10);
}

#[test]
fn groups_need_counting_frame_indexes() {
    let mk = |frame| Frame {
        packet: 0,
        bus: 1,
        device: 1,
        vid_pid: None,
        report_type: 3,
        report_id: 0,
        payload: userpic_frame(0, frame, 1),
    };
    let fr = vec![mk(0), mk(1), mk(0), mk(1), mk(2), mk(5)];
    let g = group_frames(&fr);
    assert_eq!(
        g.iter().map(|g| g.frames.clone()).collect::<Vec<_>>(),
        vec![vec![0, 1], vec![2, 3, 4], vec![5]]
    );
}

#[test]
fn diff_reports_changed_offsets() {
    let a = write_temp("d1.pcapng", &capture([0x10, 0x20, 0x30], 0x00));
    let b = write_temp("d2.pcapng", &capture([0x10, 0x21, 0x30], 0x00));
    let f = Filter::default();
    let (fa, fb) = (
        frames(&read_capture(&a).unwrap(), &f),
        frames(&read_capture(&b).unwrap(), &f),
    );
    let text = render_diff(&fa, &fb);
    // Green byte (payload offset 6) and the NextPowerOfTwo checksum (offset 8) differ.
    assert!(text.contains("#0 cmd 0x07: 2 byte(s) differ"), "{text}");
    assert!(text.contains("payload offset 6 (0x06): 20 -> 21"), "{text}");
    assert!(text.contains("payload offset 8 (0x08):"), "{text}");
    assert!(!text.contains("group 0"), "{text}");

    // A changed userpic slot shows up at frame level and in the reassembled group.
    let c = write_temp("d3.pcapng", &capture([0x10, 0x20, 0x30], 0x07));
    let fc = frames(&read_capture(&c).unwrap(), &f);
    let text = render_diff(&fa, &fc);
    assert!(
        text.contains("group 0 (cmd 0x0c), reassembled data: 392 byte(s) differ"),
        "{text}"
    );
    assert!(
        text.contains("data offset 0 (0x00; HYPOTHESIS slot 0 channel 0): 00 -> 07"),
        "{text}"
    );

    let same = render_diff(&fa, &fa);
    assert!(same.contains("no payload differences"), "{same}");
}

#[test]
fn rejects_non_pcap_input() {
    let p = write_temp("junk.pcapng", b"this is not a capture file at all");
    assert!(read_capture(&p).is_err());
}
