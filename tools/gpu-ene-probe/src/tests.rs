use super::*;

fn run(sim: SimEne, opts: &ProbeOptions) -> (ProbeReport, Vec<Txn>, SimEne) {
    let mut bus = ReadOnlyGuard::new(Trace::new(sim));
    let r = probe(&mut bus, opts);
    let trace = bus.into_inner();
    let log = trace.log.clone();
    (r, log, trace.inner)
}

fn rd(reg: Option<u8>, v: u8) -> Txn {
    Txn::Read {
        reg,
        len: 1,
        result: Ok(vec![v]),
    }
}

fn sel(reg: u16) -> Txn {
    Txn::Write {
        reg: Some(0x00),
        data: reg.to_be_bytes().to_vec(),
        result: Ok(()),
    }
}

fn ene_reads(sim: &SimEne, start: u16, len: u16, out: &mut Vec<Txn>) {
    for a in start..start + len {
        out.push(sel(a));
        out.push(rd(Some(0x81), sim.mem[a as usize]));
    }
}

fn sample_sim() -> SimEne {
    let mut sim = SimEne::new("AUMA0-E6K5-1107");
    sim.set(0x1C00, &[0, 0, 0, 4, 0, 0, 0, 0]);
    sim.set(0x1C1B, &[0x82, 0x88]);
    sim.set(0x8020, &[0, 1, 2, 0]);
    sim.set(0x8100, &[0xFF, 0x00, 0x80]); // R=FF B=00 G=80
    sim
}

#[test]
fn full_probe_exact_sequence() {
    let (r, log, sim) = run(sample_sim(), &ProbeOptions::default());
    assert!(r.passed(), "{}", render_report(&r));

    let mut want = vec![rd(None, 0)];
    for (i, c) in (0xA0u8..=0xAF).enumerate() {
        want.push(rd(Some(c), i as u8));
    }
    for (start, len) in [
        (0x1030, 16),
        (0x1000, 16),
        (0x1C00, 64),
        (0x8020, 4),
        (0x8100, 30),
        (0x8160, 30),
    ] {
        ene_reads(&sim, start, len, &mut want);
    }
    assert_eq!(log, want);
    assert_eq!(log.len(), FULL_PROBE_TRANSACTIONS);
    assert_eq!(sim.other_writes, 0);

    let s = r.state.unwrap();
    assert_eq!((s.direct, s.mode, s.speed), (0, 1, 2));
    assert_eq!(decode_colors(&s.direct_colors)[0], (0xFF, 0x80, 0x00));
    assert_eq!(r.config.unwrap()[3], 4);
    assert_eq!(r.version.as_deref(), Some("AUMA0-E6K5-1107"));
}

#[test]
fn only_writes_are_selects_of_readable_addresses() {
    let (_, log, _) = run(sample_sim(), &ProbeOptions::default());
    for t in log.iter().filter(|t| t.is_write()) {
        let Txn::Write { reg, data, .. } = t else {
            unreachable!()
        };
        assert_eq!(*reg, Some(0x00));
        assert_eq!(data.len(), 2);
        let a = u16::from_be_bytes([data[0], data[1]]);
        assert!(is_readable(a));
        assert!(
            !(0x80A0..=0x80FF).contains(&a),
            "touched commit/address region 0x{a:04X}"
        );
    }
}

#[test]
fn signature_only_issues_no_writes() {
    let (r, log, _) = run(
        sample_sim(),
        &ProbeOptions {
            signature_only: true,
        },
    );
    assert_eq!(log.len(), 17);
    assert!(!log.iter().any(Txn::is_write));
    assert!(r.passed() && r.stopped_by_request);
    assert!(r.config.is_none() && r.version.is_none());
    assert!(render_report(&r).contains("no writes issued"));
}

#[test]
fn presence_fallback_then_continue() {
    let mut sim = sample_sim();
    sim.bare_read_fails = true;
    let (r, log, _) = run(sim, &ProbeOptions::default());
    assert!(r.passed());
    assert!(!log[0].is_ok());
    assert_eq!(log[1], rd(Some(0x00), 0));
    assert_eq!(log.len(), FULL_PROBE_TRANSACTIONS + 1);
}

#[test]
fn absent_device_stops_after_two_reads() {
    let mut sim = sample_sim();
    sim.present = false;
    let (r, log, _) = run(sim, &ProbeOptions::default());
    assert_eq!(log.len(), 2);
    assert!(!r.passed());
    assert!(!r.gates[0].pass);
}

#[test]
fn signature_mismatch_stops_all_io() {
    let mut sim = sample_sim();
    sim.signature[5] = 0x42;
    let (r, log, _) = run(sim, &ProbeOptions::default());
    assert_eq!(log.len(), 1 + 6);
    assert!(!log.iter().any(Txn::is_write));
    assert_eq!(r.gates.last().unwrap().gate, GateName::Signature);
    assert!(!r.gates.last().unwrap().pass);
}

#[test]
fn micron_is_excluded() {
    let mut sim = sample_sim();
    sim.set(0x1030, b"Micron\0");
    let (r, log, _) = run(sim, &ProbeOptions::default());
    assert_eq!(log.len(), 1 + 16 + 32);
    assert!(!r.passed());
    assert_eq!(r.gates.last().unwrap().gate, GateName::VendorExclusion);
}

#[test]
fn unknown_version_stops_before_config() {
    let (r, log, _) = run(SimEne::new("AUMA0-E6K5-9999"), &ProbeOptions::default());
    assert_eq!(log.len(), 1 + 16 + 32 + 32);
    assert!(r.config.is_none() && r.state.is_none());
    assert!(!r.gates.last().unwrap().pass);
}

#[test]
fn motherboard_version_is_rejected() {
    let (r, log, _) = run(SimEne::new("AUMA0-E6K5-0104"), &ProbeOptions::default());
    assert_eq!(log.len(), 1 + 16 + 32 + 32);
    assert!(r.gates.last().unwrap().detail.contains("motherboard"));
}

#[test]
fn version_byte_15_is_forced_to_nul() {
    let mut raw = *b"AUMA0-E6K5-1107X";
    assert_eq!(ene_string(&raw), "AUMA0-E6K5-1107");
    raw[3] = 0;
    assert_eq!(ene_string(&raw), "AUM");
}

#[test]
fn channel_offset_for_0008() {
    let mut sim = SimEne::new("AUMA0-E6K5-0008");
    sim.set(0x1C13, &[0x88]);
    let (r, _, _) = run(sim, &ProbeOptions::default());
    assert_eq!(r.known.unwrap().channel_offset, 0x13);
    assert!(render_report(&r).contains("0x88 backplate"));
}

#[test]
fn io_error_mid_config_stops_immediately() {
    for fail_at in [3, 20, 60, 100, 200, FULL_PROBE_TRANSACTIONS] {
        let mut sim = sample_sim();
        sim.fail_at = Some(fail_at);
        let (r, log, _) = run(sim, &ProbeOptions::default());
        assert_eq!(log.len(), fail_at, "fail_at={fail_at}");
        assert!(!log.last().unwrap().is_ok());
        assert!(!r.passed());
    }
}

#[test]
fn guard_refuses_non_select_writes() {
    let mut g = ReadOnlyGuard::new(Trace::new(sample_sim()));
    assert!(matches!(
        g.write_byte_data(0x01, 0x01),
        Err(Error::Refused(_))
    ));
    assert!(matches!(
        g.write_block_data(0x03, &[1, 2, 3]),
        Err(Error::Refused(_))
    ));
    for a in [
        0x80A0u16, 0x80F8, 0x80F9, 0x8024, 0x811E, 0x817E, 0x1C40, 0x0000,
    ] {
        assert!(
            matches!(ene_select(&mut g, a), Err(Error::Refused(_))),
            "0x{a:04X}"
        );
    }
    let mut b = [0u8; 2];
    assert!(g.i2c_read(Some(0x81), &mut b).is_err());
    assert!(g.i2c_read(Some(0x05), &mut b[..1]).is_err());
    assert!(
        g.inner().log.is_empty(),
        "refused operations must not reach the bus"
    );
}

#[test]
fn pci_gate() {
    let ok = PciIds::from_raw(0x2C05_10DE, 0x8A37_1043, 0xA1);
    assert_eq!(gate(Some(&ok)).unwrap().address, 0x67);
    for bad in [
        PciIds::from_raw(0x2C05_10DE, 0x8A38_1043, 0xA1),
        PciIds::from_raw(0x2C05_10DE, 0x8A37_1044, 0xA1),
        PciIds::from_raw(0x2C06_10DE, 0x8A37_1043, 0xA1),
        PciIds::from_raw(0x2C05_1002, 0x8A37_1043, 0xA1),
    ] {
        assert!(gate(Some(&bad)).is_none());
    }
    assert!(gate(None).is_none());
}

#[test]
fn select_wire_order_is_high_byte_first() {
    let mut t = Trace::new(SimEne::new("x"));
    ene_select(&mut t, 0x8020).unwrap();
    assert_eq!(
        t.log[0],
        Txn::Write {
            reg: Some(0x00),
            data: vec![0x80, 0x20],
            result: Ok(())
        }
    );
}

// ---- PCI selection, listing, match table ----------------------------------------------------

mod selection {
    use super::*;
    use crate::gpus::{
        fmt_ids, parse_pci_arg, render_listing, render_summary, select, table_entry, GpuInfo,
        GpuSource,
    };
    use crate::table::{parse_table, plugin_known_versions, targets};
    use std::cell::RefCell;

    struct Fake {
        gpus: Vec<GpuInfo>,
        opened: RefCell<Vec<(usize, u8, u8)>>,
        enumerated: RefCell<usize>,
    }

    impl Fake {
        fn new(ids: &[[u16; 4]]) -> Self {
            let gpus = ids
                .iter()
                .enumerate()
                .map(|(index, i)| GpuInfo {
                    index,
                    pci: Ok(PciIds {
                        vendor: i[0],
                        device: i[1],
                        subsys_vendor: i[2],
                        subsys_device: i[3],
                        revision: 0xA1,
                    }),
                })
                .collect();
            Self {
                gpus,
                opened: RefCell::default(),
                enumerated: RefCell::default(),
            }
        }
    }

    impl GpuSource for Fake {
        fn gpus(&self) -> Result<Vec<GpuInfo>> {
            *self.enumerated.borrow_mut() += 1;
            Ok(self.gpus.clone())
        }
        fn open(&self, index: usize, port: u8, address: u8) -> Result<DynBus<'_>> {
            self.opened.borrow_mut().push((index, port, address));
            let mut sim = SimEne::new("AUMA0-E6K5-1107");
            sim.set(0x1C03, &[4]);
            Ok(DynBus(Box::new(sim)))
        }
    }

    const TUF_5070: [u16; 4] = [0x10DE, 0x2F04, 0x1043, 0x89F2];
    const VERIFIED: [u16; 4] = [0x10DE, 0x2C05, 0x1043, 0x8A37];
    const OTHER: [u16; 4] = [0x10DE, 0x2684, 0x1462, 0x5108];

    #[test]
    fn pci_arg_parsing() {
        assert_eq!(parse_pci_arg("10de:2f04:1043:89f2"), Ok(TUF_5070));
        assert_eq!(parse_pci_arg("10DE:2F04:1043:89F2"), Ok(TUF_5070));
        assert_eq!(parse_pci_arg(" 0x10de:0x2f04:1043:0X89f2 "), Ok(TUF_5070));
        assert_eq!(parse_pci_arg("a:b:c:d"), Ok([0xA, 0xB, 0xC, 0xD]));
        for bad in [
            "",
            "10de:2f04:1043",
            "10de:2f04:1043:89f2:1",
            "10de:2f04:1043:zz",
            "10de:2f04:1043:10000",
            "10de::1:2",
        ] {
            assert!(parse_pci_arg(bad).is_err(), "{bad}");
        }
        assert_eq!(fmt_ids(TUF_5070), "10de:2f04:1043:89f2");
    }

    #[test]
    fn match_block_preserves_escapes_and_verification_across_blank_lines() {
        let name = "ASUS \"OC\" \\ # GPU\0\n\x7f™";
        let block = crate::gpus::match_block(TUF_5070, name, 1, 0x67, " (4 LEDs)")
            .replace("[[match]]", "\n  \n[[match]]")
            .replace("\ntransport", " # model\ntransport");
        let unverified = block.split_once("[[match]]").unwrap().1;
        let cards = parse_table(&format!("{block}[[match]]{unverified}")).unwrap();
        assert_eq!(cards[0].name, name);
        assert!(cards[0].verified);
        assert!(!cards[1].verified);
    }

    #[test]
    fn match_table_embeds_verified_and_openrgb_cards() {
        let t = targets();
        assert!(t.len() >= 150, "{}", t.len());
        let v = table_entry(VERIFIED).expect("verified card");
        assert!(v.verified);
        assert_eq!((v.port, v.address), (1, 0x67));
        let tuf = table_entry(TUF_5070).expect("TUF 5070");
        assert!(!tuf.verified);
        assert_eq!(tuf.name, "ASUS TUF GeForce RTX 5070 Gaming OC");
        assert!(table_entry(OTHER).is_none());
        assert!(t
            .iter()
            .all(|c| c.vendor == 0x10DE && c.port == 1 && c.address == 0x67));
        // the plugin manifest has exactly as many [[match]] blocks as the embedded table
        assert!(parse_table("[[match]]\nvid = 1\n").is_err());
    }

    #[test]
    fn known_versions_equal_the_plugins_table() {
        let mut ours: Vec<String> = KNOWN_GPU_VERSIONS
            .iter()
            .map(|k| k.version.to_string())
            .collect();
        let mut theirs = plugin_known_versions();
        ours.sort();
        theirs.sort();
        assert_eq!(
            ours, theirs,
            "KNOWN_GPU_VERSIONS and asus-ene-gpu/main.luau KNOWN_VERSIONS differ"
        );
    }

    #[test]
    fn listing_shows_ids_and_table_membership_without_i2c() {
        let src = Fake::new(&[OTHER, TUF_5070, VERIFIED]);
        let gpus = src.gpus().unwrap();
        let text = render_listing(&gpus);
        assert!(text.contains("GPU #0: 10de:2684:1462:5108"), "{text}");
        assert!(text.contains("GPU #1: 10de:2f04:1043:89f2"), "{text}");
        assert!(
            text.contains("gpu-ene-probe --pci 10de:2f04:1043:89f2"),
            "{text}"
        );
        assert!(text.contains("verified on hardware"), "{text}");
        assert!(text.contains("from OpenRGB, unverified"), "{text}");
        assert_eq!(text.matches("in plugin match table: no").count(), 1);
        assert!(
            src.opened.borrow().is_empty(),
            "listing must not open any I2C device"
        );
        let broken = [GpuInfo {
            index: 3,
            pci: Err("NVAPI_ERROR".into()),
        }];
        assert!(render_listing(&broken).contains("ids unavailable"));
    }

    #[test]
    fn selection_refuses_absent_or_unlisted_ids() {
        let src = Fake::new(&[OTHER, TUF_5070]);
        let gpus = src.gpus().unwrap();
        let ok = select(&gpus, TUF_5070).unwrap();
        assert_eq!(ok.len(), 1);
        assert_eq!(ok[0].0.index, 1);
        // in the table but not installed
        let e = select(&gpus, VERIFIED).unwrap_err();
        assert!(
            e.contains("no GPU with ids 10de:2c05:1043:8a37 is present"),
            "{e}"
        );
        // installed but not in the table
        let e = select(&gpus, OTHER).unwrap_err();
        assert!(e.contains("not in the asus-ene-gpu match table"), "{e}");
        // a near miss (subsystem device off by one) is not a match
        assert!(select(&gpus, [0x10DE, 0x2F04, 0x1043, 0x89F3]).is_err());
        assert!(src.opened.borrow().is_empty());
    }

    #[test]
    fn probe_through_a_boxed_source_and_summary_block() {
        let src = Fake::new(&[TUF_5070]);
        let gpus = src.gpus().unwrap();
        let (g, card) = select(&gpus, TUF_5070).unwrap().remove(0);
        let bus = src.open(g.index, card.port, card.address).unwrap();
        assert_eq!(*src.opened.borrow(), vec![(0, 1, 0x67)]);
        let mut bus = ReadOnlyGuard::new(Trace::new(bus));
        let r = probe(&mut bus, &ProbeOptions::default());
        assert!(r.passed(), "{}", render_report(&r));
        let s = render_summary(&r, TUF_5070, Some(card));
        assert!(s.contains("\"AUMA0-E6K5-1107\""), "{s}");
        assert!(s.contains("yes (plugin will drive it)"), "{s}");
        assert!(s.contains(": 4"), "{s}");
        assert!(
            s.contains("pid = 0x2F04") && s.contains("subsys_pid = 0x89F2"),
            "{s}"
        );
        assert!(
            s.contains("[[match]]") && s.contains("address = 0x67"),
            "{s}"
        );
        // an unknown version gets no block
        let r = simulate("AUMA0-E6K5-9999", &ProbeOptions::default());
        let s = render_summary(&r, TUF_5070, Some(card));
        assert!(s.contains("NO (plugin declines this card)"), "{s}");
        assert!(!s.contains("[[match]]"), "{s}");
    }

    #[test]
    fn dry_run_simulation_still_passes_with_zero_unexpected_writes() {
        let r = simulate("AUMA0-E6K5-0107", &ProbeOptions::default());
        assert!(r.passed(), "{}", render_report(&r));
        let r = simulate(
            "AUMA0-E6K5-0107",
            &ProbeOptions {
                signature_only: true,
            },
        );
        assert!(r.passed() && r.stopped_by_request);
    }
}
